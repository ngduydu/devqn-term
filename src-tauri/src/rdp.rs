//! RDP in pure Rust (IronRDP): decodes the screen and sends each changed area to the interface.
use crate::{
    ask::{AskFn, AskKind},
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
    time::Duration,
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
/// Where `log` writes. Called once at start.
pub fn log_to(path: PathBuf) {
    let _ = LOG.set(path);
}
/// A small diagnostic log for bug reports. Never pass addresses, user names or passwords.
pub fn log(line: impl std::fmt::Display) {
    let Some(p) = LOG.get() else { return };
    if std::fs::metadata(p).is_ok_and(|m| m.len() > 512 * 1024) {
        let _ = std::fs::rename(p, p.with_extension("old.log"));
    }
    let _ = p.parent().map(std::fs::create_dir_all);
    if let Ok(mut f) = std::fs::File::options().create(true).append(true).open(p) {
        let _ = writeln!(f, "{} {line}", jiff::Zoned::now().strftime("%F %T%.3f"));
    }
}

#[derive(Debug)]
pub enum Event {
    Connected,
    /// Windows control: signed in, so the desktop should be visible now. Built-in engine: there is a picture.
    Ready,
    Cursor(&'static str),
    /// The server's own mouse pointer: width, height, hot spot (u16 LE), then RGBA pixels.
    Pointer(Vec<u8>),
    /// The user asked to enter or leave full screen with the keyboard (Windows control only).
    FullScreen,
    Closed(String),
}

#[derive(Deserialize)]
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
    /// Focus lost: release every key so Ctrl or Alt never gets stuck.
    Release,
}

/// How many frames may be in flight before the interface has drawn them.
const FRAMES: usize = 4;

#[derive(Clone)]
pub struct Session {
    tx: RdpInputSender,
    keys: Arc<Mutex<Database>>,
    credit: Arc<Semaphore>,
}

impl Session {
    pub fn input(&self, list: Vec<Input>) {
        let mut db = self.keys.lock().unwrap();
        for i in list {
            // Only change the key state once the event is sure to be sent
            let Ok(slot) = self.tx.try_reserve() else { return };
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
                    db.apply([if down { Operation::KeyPressed(k) } else { Operation::KeyReleased(k) }])
                }
                Input::Release => db.release_all(),
            };
            if !ev.is_empty() {
                slot.send(RdpInputEvent::FastPath(ev))
            }
        }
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

/// A frame: x, y, width, height, screen width, screen height (u16 LE), then RGBA pixels.
fn pack(px: Vec<u32>, r: [u16; 6]) -> Vec<u8> {
    let mut v = Vec::with_capacity(12 + px.len() * 4);
    for n in r {
        v.extend(n.to_le_bytes())
    }
    for p in px {
        v.extend(((p << 8) | 0xFF).to_be_bytes())
    }
    v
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
            while let Some(e) = rx.recv().await {
                match e {
                    RdpOutputEvent::Connected => {
                        log("built-in engine: connected");
                        events(Event::Connected)
                    }
                    RdpOutputEvent::LoginComplete => log("built-in engine: signed in"),
                    RdpOutputEvent::DesktopUpdate(u) => {
                        let (px, w, h, r) = u.into_parts();
                        if !seen && px.iter().any(|p| p & 0xFF_FFFF != 0) {
                            seen = true;
                            log("built-in engine: shows Picture");
                            events(Event::Ready)
                        }
                        let Ok(p) = credit.acquire().await else { break };
                        p.forget();
                        frames(pack(px, [r.left, r.top, r.right - r.left + 1, r.bottom - r.top + 1, w.get(), h.get()]));
                    }
                    RdpOutputEvent::Image { buffer, width, height } => {
                        let Ok(p) = credit.acquire().await else { break };
                        p.forget();
                        frames(pack(buffer, [0, 0, width.get(), height.get(), width.get(), height.get()]));
                    }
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
                        log(format!("built-in engine: failed: {}", why.replace(&host, "server").replace('\n', " ")));
                        break;
                    }
                    RdpOutputEvent::Terminated(r) => {
                        why = match r {
                            Ok(r) => t!("The session has ended: {0}", r.description()),
                            Err(e) => {
                                log(format!("built-in engine: lost: {}", chain(&e).replace(&host, "server")));
                                t!("Connection lost: {0}", chain(&e))
                            }
                        };
                        break;
                    }
                    _ => {}
                }
            }
            events(Event::Closed(why));
        });
    })?;
    Ok(s)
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
fn packs_pixels_as_rgba() {
    assert_eq!(pack(vec![0x00112233], [1, 2, 1, 1, 9, 9])[12..], [0x11, 0x22, 0x33, 0xFF]);
    assert_eq!(size(1367), 1366);
}
