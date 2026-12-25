//! RDP in pure Rust (IronRDP): decodes the screen and sends each changed area to the interface.
use crate::{
    ask::{AskFn, AskKind},
    picture::Picture,
    trust::{Trust, TrustStore},
};
use anyhow::Result;
use ironrdp::input::{Database, MouseButton, MousePosition, Operation, Scancode, WheelRotations};
use ironrdp_client::{
    config::{ClipboardType, ConfigBuilder, Destination},
    output_channel::output_channel,
    rdp::{RdpClient, RdpInputEvent, RdpInputSender, RdpOutputEvent},
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;

pub struct Options {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub width: u16,
    pub height: u16,
    /** Display scale in percent. */
    pub scale: u32,
    /** Join the console session of the server. */
    pub admin: bool,
    /** Do not play the sound of the server. */
    pub mute: bool,
}

static LOG: OnceLock<PathBuf> = OnceLock::new();
/// Days that logs are kept.
const LOG_DAYS: i32 = 7;
/// The folder that `log` writes to. Called once at start.
pub fn log_to(dir: PathBuf) {
    clean_logs(&dir, jiff::Zoned::now().date());
    let _ = LOG.set(dir);
}
/// The log of today. Every day has its own file.
pub fn log_path() -> Option<PathBuf> {
    Some(LOG.get()?.join(format!("rdp-{}.log", jiff::Zoned::now().date())))
}
/// Deletes logs that are too old, and the single file of older versions. Other files stay.
fn clean_logs(dir: &std::path::Path, today: jiff::civil::Date) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let day = name.strip_prefix("rdp-").and_then(|n| n.split('.').next()?.parse::<jiff::civil::Date>().ok());
        let old = day.is_some_and(|d| today.since(d).is_ok_and(|s| s.get_days() >= LOG_DAYS));
        if old || matches!(name.as_str(), "rdp.log" | "rdp.old.log") {
            let _ = std::fs::remove_file(f.path());
        }
    }
}
/// A small diagnostic log for bug reports. Never pass addresses, user names or passwords.
pub fn log(line: impl std::fmt::Display) {
    let Some(p) = log_path() else { return };
    match std::fs::metadata(&p) {
        Ok(m) if m.len() > 2 * 1024 * 1024 => {
            let _ = std::fs::rename(&p, p.with_extension("old.log"));
        }
        // The first line of a day
        Err(_) => {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
                clean_logs(d, jiff::Zoned::now().date())
            }
        }
        _ => {}
    }
    if let Ok(mut f) = std::fs::File::options().create(true).append(true).open(p) {
        let _ = writeln!(f, "{} {line}", jiff::Zoned::now().strftime("%F %T%.3f"));
    }
}

#[derive(Debug)]
pub enum Event {
    Connected,
    /// There is a picture.
    Ready,
    Cursor(&'static str),
    /// The server's own mouse pointer: width, height, hot spot (u16 LE), then RGBA pixels.
    Pointer(Vec<u8>),
    Closed(String),
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Input {
    Move {
        x: u16,
        y: u16,
    },
    Button {
        b: u8,
        down: bool,
        x: u16,
        y: u16,
    },
    Wheel {
        d: i16,
        #[serde(default)]
        h: bool,
    },
    Key {
        code: u16,
        down: bool,
    },
    /// A character that has no key, typed by a Vietnamese keyboard for example.
    Text {
        c: char,
    },
    /// The lights of the keyboard.
    Locks {
        scroll: bool,
        num: bool,
        caps: bool,
    },
    /// Focus lost: release every key so Ctrl or Alt never gets stuck.
    Release,
}

/// How many frames may be in flight before the interface has drawn them.
const FRAMES: usize = 2;
/// A frame is shown once the server paused this long, because one frame arrives in many pieces...
const PAUSE: Duration = Duration::from_millis(4);
/// ...but never later than this, so that moving pictures keep moving.
const LIMIT: Duration = Duration::from_millis(30);
/// After a new size the server paints everything again, which takes longer.
const REPAINT: (Duration, Duration) = (Duration::from_millis(60), Duration::from_millis(400));

#[derive(Clone)]
pub struct Session {
    tx: RdpInputSender,
    keys: Arc<Mutex<Database>>,
    credit: Arc<Semaphore>,
}

impl Session {
    /// False if the connection does not take more.
    pub fn input(&self, list: Vec<Input>) -> bool {
        let mut db = self.keys.lock().unwrap();
        for i in list {
            // Only change the key state once the event is sure to be sent
            let Ok(slot) = self.tx.try_reserve() else { return false };
            let ev = match i {
                Input::Move { x, y } => db.apply([Operation::MouseMove(MousePosition { x, y })]),
                Input::Button { b, down, x, y } => {
                    let Some(b) = MouseButton::from_web_button(b) else { continue };
                    db.apply([
                        Operation::MouseMove(MousePosition { x, y }),
                        if down { Operation::MouseButtonPressed(b) } else { Operation::MouseButtonReleased(b) },
                    ])
                }
                Input::Wheel { d, h } => {
                    db.apply([Operation::WheelRotations(WheelRotations { is_vertical: !h, rotation_units: d })])
                }
                Input::Key { code, down } => {
                    let k = Scancode::from_u16(code);
                    // A repeated key goes up and down again. For Alt or the Windows key that would open menus
                    if down
                        && matches!(code, 0x1D | 0x2A | 0x36 | 0x38 | 0x3A | 0x45 | 0xE01D | 0xE038 | 0xE05B | 0xE05C)
                        && db.is_key_pressed(k)
                    {
                        continue;
                    }
                    db.apply([if down { Operation::KeyPressed(k) } else { Operation::KeyReleased(k) }])
                }
                Input::Text { c } => db.apply([Operation::UnicodeKeyPressed(c), Operation::UnicodeKeyReleased(c)]),
                Input::Locks { scroll, num, caps } => {
                    std::iter::once(ironrdp::input::synchronize_event(scroll, num, caps, false)).collect()
                }
                Input::Release => db.release_all(),
            };
            if !ev.is_empty() {
                slot.send(RdpInputEvent::FastPath(ev))
            }
        }
        true
    }
    pub fn resize(&self, width: u16, height: u16, scale: u32) {
        let _ = self.tx.try_send(RdpInputEvent::Resize {
            width: size(width),
            height: size(height),
            scale_factor: scale.clamp(100, 500),
            physical_size: None,
        });
    }
    pub fn ack(&self) {
        if self.credit.available_permits() < FRAMES {
            self.credit.add_permits(1)
        }
    }
    pub fn close(&self) {
        self.credit.close();
        let _ = self.tx.try_send(RdpInputEvent::Close);
    }
}

/// Servers require an even width between 200 and 8192.
fn size(v: u16) -> u16 {
    v.clamp(200, 8192) & !1
}

/// The crate accepts any certificate by default. We always check it, and ask once for self-signed ones.
pub fn verify(trust: &TrustStore, ask: &AskFn, who: &str, cert: &[u8], why: &str) -> bool {
    let print = Sha256::digest(cert).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
    let host = who.trim_start_matches("rdp ");
    let r = match trust.check(who, &print) {
        Ok(Trust::Known) => return true,
        Ok(Trust::New) => ask(
            AskKind::Confirm,
            &t!("The certificate of {0} is not verified", host),
            &t!(
                "Many servers use a self-signed certificate, so this is common the first time.\n\nSHA-256:\n{0}\n\nTrust this server and remember it?",
                print
            ),
            false,
        ),
        Ok(Trust::Changed) => ask(
            AskKind::Danger,
            &t!("The certificate of {0} has changed", host),
            &t!(
                "Servers renew certificates from time to time, but someone could also be intercepting the connection. Continue only if you are sure.\n\nNew SHA-256:\n{0}\n\n{1}",
                print,
                why
            ),
            false,
        ),
        Err(_) => return false,
    };
    log(format!("certificate: {}", if r.is_some() { "accepted" } else { "refused" }));
    r.is_some() && trust.trust(who, &print).is_ok()
}

type Frames = Arc<dyn Fn(Vec<u8>) + Send + Sync>;
type Events = Arc<dyn Fn(Event) + Send + Sync>;
/// Attaches the system clipboard; on Windows and macOS this must happen on the main thread.
pub type Attach = Box<dyn FnOnce(RdpClient) -> RdpClient + Send>;

pub fn start(
    o: Options,
    trust: Arc<TrustStore>,
    ask: AskFn,
    frames: Frames,
    events: Events,
    attach: Option<Attach>,
) -> Result<Session> {
    let (domain, user) = match o.user.split_once('\\') {
        Some((d, u)) => (Some(d), u),
        None => (None, o.user.as_str()),
    };
    let who = format!("rdp {}:{}", o.host, o.port);
    let mut b = ConfigBuilder::new()
        .with_destination(Destination::from_parts(&o.host, o.port))
        .with_username(user)
        .with_password(&o.password)
        .with_client_name("DevQN Term")
        .with_client_build(26100)
        .with_client_dir("C:\\Windows\\System32\\mstscax.dll")
        .with_platform(ironrdp::pdu::rdp::capability_sets::MajorPlatformType::WINDOWS)
        .with_desktop_width(size(o.width))
        .with_desktop_height(size(o.height))
        .with_color_depth(32)
        .with_desktop_scale_factor(o.scale.clamp(100, 500))
        .with_autologon(true)
        .with_administrative_session(o.admin)
        // Reactivation after a new size cannot read compressed messages; pictures are compressed on their own anyway
        .with_compression(false)
        // The modern graphics channel, which marks whole frames. Without H.264 all decoders are the same on every system
        // and text stays sharp
        .with_graphics_pipeline(true)
        .with_h264_decoder(None)
        .with_sound(!o.mute)
        .with_pointer_software_rendering(false)
        .with_tls(true)
        .with_credssp(true)
        .with_tcp_connect_attempt_timeout(Duration::from_secs(15))
        // The default is 15 minutes. The error names the step that got stuck
        .with_connection_timeout(Duration::from_secs(25))
        .with_clipboard(if attach.is_some() || cfg!(target_os = "linux") {
            ClipboardType::Enable
        } else {
            ClipboardType::Disable
        })
        .with_certificate_validation(ironrdp_tls::CertificateValidation::Strict)
        .with_certificate_validation_callback(Arc::new(move |cert, _, why| verify(&trust, &ask, &who, cert, why)));
    if let Some(d) = domain {
        b = b.with_domain(d)
    }
    let (tx, mut rx) = output_channel(64);
    let mut client = RdpClient::new(b.build()?, tx).with_desktop_updates();
    if let Some(a) = attach {
        client = a(client)
    }
    let s = Session {
        tx: client.input_sender(),
        keys: Arc::new(Mutex::new(Database::new())),
        credit: Arc::new(Semaphore::new(FRAMES)),
    };
    let (credit, host) = (s.credit.clone(), o.host.clone());

    std::thread::Builder::new().name("rdp".into()).spawn({
        let events = events.clone();
        move || match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(rt) => rt.block_on(client.run()),
            Err(e) => events(Event::Closed(e.to_string())),
        }
    })?;
    std::thread::Builder::new().name("rdp-out".into()).spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
        rt.block_on(async move {
            let mut why = t!("The session has ended.");
            let mut seen = false;
            let mut picture = Picture::default();
            // When the first and the last change came that are not shown yet, and how long to collect
            let (mut first, mut last, mut wait) = (Instant::now(), Instant::now(), (PAUSE, LIMIT));
            let mut shown = Instant::now();
            let mut stats = Stats::default();
            loop {
                let waiting = picture.changed() > 0;
                let mut turn = None;
                if waiting && first.elapsed() >= wait.1 {
                    turn = credit.try_acquire().ok()
                }
                let mut e = None;
                if turn.is_none() {
                    tokio::select! {
                        // Finish what already arrived before showing it. While the interface is busy, changes add up
                        biased;
                        got = rx.recv() => e = got,
                        got = async {
                            tokio::time::sleep_until((last + wait.0).min(first + wait.1).into()).await;
                            credit.acquire().await
                        }, if waiting => match got {
                            Ok(p) => turn = Some(p),
                            Err(_) => break,
                        }
                    }
                }
                if let Some(p) = turn {
                    p.forget();
                    let f = picture.take();
                    stats.frame(f.len(), first.elapsed());
                    frames(f);
                    (shown, wait) = (Instant::now(), (PAUSE, LIMIT));
                    continue;
                }
                let Some(e) = e else { break };
                let area = match e {
                    RdpOutputEvent::DesktopUpdate(u) => {
                        let (px, w, h, r) = u.into_parts();
                        Ok((px, r.left, r.top, r.right - r.left + 1, w, h))
                    }
                    RdpOutputEvent::Image { buffer, width, height } => Ok((buffer, 0, 0, width.get(), width, height)),
                    other => Err(other),
                };
                let e = match area {
                    Err(e) => e,
                    Ok((px, x, y, w, fw, fh)) => {
                        if !seen && px.iter().any(|p| p & 0xFF_FFFF != 0) {
                            seen = true;
                            log("rdp: picture");
                            events(Event::Ready)
                        }
                        let (fw, fh) = (fw.get() as usize, fh.get() as usize);
                        let before = picture.changed();
                        let new = picture.paint(&px, x as usize, y as usize, w as usize, (fw, fh));
                        stats.update(px.len());
                        if before == 0 && picture.changed() > 0 {
                            first = Instant::now()
                        }
                        last = Instant::now();
                        if new {
                            first = last;
                            wait = REPAINT
                        } else if wait == (PAUSE, LIMIT) && picture.changed() <= 4 && shown.elapsed() > LIMIT {
                            // Typing and the like: show it at once
                            first = last.checked_sub(LIMIT).unwrap_or(last)
                        }
                        continue;
                    }
                };
                match e {
                    RdpOutputEvent::Connected => {
                        log("rdp: connected");
                        events(Event::Connected)
                    }
                    RdpOutputEvent::LoginComplete => log("rdp: signed in"),
                    RdpOutputEvent::PointerBitmap(p) => {
                        let head = [p.width, p.height, p.hotspot_x, p.hotspot_y];
                        let mut v: Vec<u8> = head.iter().flat_map(|n| n.to_le_bytes()).collect();
                        v.extend(&p.bitmap_data);
                        events(Event::Pointer(v))
                    }
                    RdpOutputEvent::PointerDefault => events(Event::Cursor("default")),
                    RdpOutputEvent::PointerHidden => events(Event::Cursor("none")),
                    RdpOutputEvent::ConnectionFailure(e) => {
                        why = explain(&e);
                        // The text may name the server
                        log(format!("rdp: failed: {}", why.replace(&host, "server").replace('\n', " ")));
                        break;
                    }
                    RdpOutputEvent::Terminated(r) => {
                        why = match r {
                            Ok(r) => t!("The session has ended: {0}", r.description()),
                            Err(e) => {
                                log(format!("rdp: lost: {}", chain(&e).replace(&host, "server")));
                                t!("Connection lost: {0}", chain(&e))
                            }
                        };
                        break;
                    }
                    _ => {}
                }
            }
            stats.report();
            events(Event::Closed(why));
        });
    })?;
    Ok(s)
}

/// How well pictures flow, for the log.
#[derive(Default)]
struct Stats {
    since: Option<Instant>,
    updates: usize,
    pixels: usize,
    frames: usize,
    bytes: usize,
    slowest: Duration,
}
impl Stats {
    fn update(&mut self, pixels: usize) {
        if self.since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(20) {
            self.report();
            self.since = Some(Instant::now())
        }
        self.updates += 1;
        self.pixels += pixels
    }
    fn frame(&mut self, bytes: usize, wait: Duration) {
        self.frames += 1;
        self.bytes += bytes;
        self.slowest = self.slowest.max(wait)
    }
    fn report(&mut self) {
        let Some(t) = self.since.take() else { return };
        log(format!(
            "rdp: {} s, {} updates with {} MB, shown as {} frames with {} MB, slowest {} ms",
            t.elapsed().as_secs(),
            self.updates,
            self.pixels * 4 / 1_000_000,
            self.frames,
            self.bytes / 1_000_000,
            self.slowest.as_millis()
        ));
        *self = Self::default()
    }
}

/// The error with everything below it, without the source file paths that the library adds.
fn chain(e: &(dyn std::error::Error + 'static)) -> String {
    let (mut all, mut cur) = (vec![], Some(e));
    while let Some(e) = cur {
        let text = e.to_string();
        let text = match (text.find(" @ "), text.find(']')) {
            (Some(a), Some(b)) if a < b => format!("{}{}", &text[..a], &text[b..]),
            _ => text,
        };
        if all.last() != Some(&text) {
            all.push(text)
        }
        cur = e.source()
    }
    all.join(": ")
}
fn explain(e: &(dyn std::error::Error + 'static)) -> String {
    let all = chain(e);
    let l = all.to_lowercase();
    let hint = if l.contains("logon") || l.contains("credssp") || l.contains("denied") {
        t!("Sign-in refused: check the user name, password and domain.")
    } else if l.contains("certificate") {
        t!("Stopped because the certificate was not trusted.")
    } else if l.contains("refused") {
        t!("The computer refused the connection. Check the port and Remote Desktop.")
    } else if l.contains("tcp connect") && ["timed out", "timeout", "deadline"].iter().any(|w| l.contains(w)) {
        t!("Timed out. Check the address, port and VPN.")
    } else {
        t!("Could not connect.")
    };
    format!("{hint}\n{all}")
}

#[test]
fn sizes_are_even() {
    assert_eq!(size(1367), 1366);
}

#[test]
fn old_logs_are_deleted() {
    let d = tempfile::tempdir().unwrap();
    let keep = ["rdp-2026-12-25.log", "rdp-2026-12-19.log", "rdp-notes.log", "server-1766.log"];
    let gone = ["rdp-2026-12-18.log", "rdp-2026-11-25.old.log", "rdp.log", "rdp.old.log"];
    for f in keep.iter().chain(&gone) {
        std::fs::write(d.path().join(f), "").unwrap()
    }
    clean_logs(d.path(), jiff::civil::date(2026, 12, 25));
    assert!(keep.iter().all(|f| d.path().join(f).exists()));
    assert!(!gone.iter().any(|f| d.path().join(f).exists()));
}
