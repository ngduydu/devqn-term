//! RDP thuần Rust (IronRDP): giải mã màn hình rồi gửi từng vùng thay đổi cho giao diện vẽ.
use std::{sync::{Arc, Mutex}, time::Duration};
use anyhow::Result;
use ironrdp::input::{Database, MouseButton, MousePosition, Operation, Scancode, WheelRotations};
use ironrdp_client::{config::{ClipboardType, ConfigBuilder, Destination}, output_channel::output_channel, rdp::{RdpClient, RdpInputEvent, RdpInputSender, RdpOutputEvent}};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use crate::{ask::{AskFn, AskKind}, trust::{Trust, TrustStore}};

pub struct Options { pub host: String, pub port: u16, pub user: String, pub password: String, pub width: u16, pub height: u16, /** Phần trăm phóng to của màn hình. */ pub scale: u32 }

#[derive(Debug)]
pub enum Event { Connected, Cursor(&'static str), Closed(String) }

#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Input {
    Move { x: u16, y: u16 },
    Button { b: u8, down: bool, x: u16, y: u16 },
    Wheel { d: i16, #[serde(default)] h: bool },
    Key { code: u16, down: bool },
    /// Mất tiêu điểm: nhả hết phím để không bị kẹt Ctrl, Alt.
    Release,
}

/// Số khung hình được gửi đi mà giao diện chưa vẽ xong.
const FRAMES: usize = 4;

#[derive(Clone)]
pub struct Session { tx: RdpInputSender, keys: Arc<Mutex<Database>>, credit: Arc<Semaphore> }

impl Session {
    pub fn input(&self, list: Vec<Input>) {
        let mut db = self.keys.lock().unwrap();
        for i in list {
            // Chỉ đổi trạng thái phím khi chắc chắn gửi được
            let Ok(slot) = self.tx.try_reserve() else { return };
            let ev = match i {
                Input::Move { x, y } => db.apply([Operation::MouseMove(MousePosition { x, y })]),
                Input::Button { b, down, x, y } => {
                    let Some(b) = MouseButton::from_web_button(b) else { continue };
                    db.apply([Operation::MouseMove(MousePosition { x, y }), if down { Operation::MouseButtonPressed(b) } else { Operation::MouseButtonReleased(b) }])
                }
                Input::Wheel { d, h } => db.apply([Operation::WheelRotations(WheelRotations { is_vertical: !h, rotation_units: d })]),
                Input::Key { code, down } => { let k = Scancode::from_u16(code); db.apply([if down { Operation::KeyPressed(k) } else { Operation::KeyReleased(k) }]) }
                Input::Release => db.release_all(),
            };
            if !ev.is_empty() { slot.send(RdpInputEvent::FastPath(ev)) }
        }
    }
    pub fn resize(&self, width: u16, height: u16, scale: u32) {
        let _ = self.tx.try_send(RdpInputEvent::Resize { width: size(width), height: size(height), scale_factor: scale.clamp(100, 500), physical_size: None });
    }
    pub fn ack(&self) { if self.credit.available_permits() < FRAMES { self.credit.add_permits(1) } }
    pub fn close(&self) { self.credit.close(); let _ = self.tx.try_send(RdpInputEvent::Close); }
}

/// Server yêu cầu chiều rộng chẵn, trong khoảng 200 tới 8192.
fn size(v: u16) -> u16 { v.clamp(200, 8192) & !1 }

/// Mặc định của crate chấp nhận mọi chứng chỉ. Ở đây luôn kiểm, chứng chỉ tự ký thì hỏi người dùng và ghi nhớ.
fn verify(trust: &TrustStore, ask: &AskFn, who: &str, cert: &[u8], why: &str) -> bool {
    let print = Sha256::digest(cert).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
    let host = who.trim_start_matches("rdp ");
    let r = match trust.check(who, &print) {
        Ok(Trust::Known) => return true,
        Ok(Trust::New) => ask(AskKind::Confirm, &format!("Chứng chỉ của {host} chưa được xác minh"), &format!("Máy Windows thường dùng chứng chỉ tự ký nên cảnh báo này hay gặp ở lần đầu.\n\nSHA-256:\n{print}\n\nTin máy này và ghi nhớ?"), false),
        Ok(Trust::Changed) => ask(AskKind::Danger, &format!("Chứng chỉ của {host} đã khác lần trước"), &format!("Windows có tự đổi chứng chỉ định kỳ, nhưng cũng có thể có kẻ đứng giữa. Chỉ tiếp tục nếu bạn chắc chắn.\n\nSHA-256 mới:\n{print}\n\n{why}"), false),
        Err(_) => return false,
    };
    r.is_some() && trust.trust(who, &print).is_ok()
}

/// Khung gửi cho giao diện: x, y, rộng, cao, rộng màn hình, cao màn hình (u16 LE), sau đó là điểm ảnh RGBA.
fn pack(px: Vec<u32>, r: [u16; 6]) -> Vec<u8> {
    let mut v = Vec::with_capacity(12 + px.len() * 4);
    for n in r { v.extend(n.to_le_bytes()) }
    for p in px { v.extend(((p << 8) | 0xFF).to_be_bytes()) }
    v
}

type Frames = Arc<dyn Fn(Vec<u8>) + Send + Sync>;
type Events = Arc<dyn Fn(Event) + Send + Sync>;
/// Gắn clipboard của hệ điều hành; trên Windows và macOS phải tạo ở luồng chính.
pub type Attach = Box<dyn FnOnce(RdpClient) -> RdpClient + Send>;

pub fn start(o: Options, trust: Arc<TrustStore>, ask: AskFn, frames: Frames, events: Events, attach: Option<Attach>) -> Result<Session> {
    let (domain, user) = match o.user.split_once('\\') { Some((d, u)) => (Some(d), u), None => (None, o.user.as_str()) };
    let who = format!("rdp {}:{}", o.host, o.port);
    let mut b = ConfigBuilder::new()
        .with_destination(Destination::from_parts(&o.host, o.port))
        .with_username(user).with_password(&o.password)
        .with_client_name("DevQN Term").with_client_build(1).with_client_dir("C:\\Windows\\System32\\mstscax.dll")
        .with_platform(ironrdp::pdu::rdp::capability_sets::MajorPlatformType::WINDOWS)
        .with_desktop_width(size(o.width)).with_desktop_height(size(o.height)).with_color_depth(32).with_desktop_scale_factor(o.scale.clamp(100, 500))
        .with_autologon(true).with_tls(true).with_credssp(true)
        .with_tcp_connect_attempt_timeout(Duration::from_secs(15))
        .with_clipboard(if attach.is_some() || cfg!(target_os = "linux") { ClipboardType::Enable } else { ClipboardType::Disable })
        .with_certificate_validation(ironrdp_tls::CertificateValidation::Strict)
        .with_certificate_validation_callback(Arc::new(move |cert, _, why| verify(&trust, &ask, &who, cert, why)));
    if let Some(d) = domain { b = b.with_domain(d) }
    let (tx, mut rx) = output_channel(64);
    let mut client = RdpClient::new(b.build()?, tx).with_desktop_updates();
    if let Some(a) = attach { client = a(client) }
    let s = Session { tx: client.input_sender(), keys: Arc::new(Mutex::new(Database::new())), credit: Arc::new(Semaphore::new(FRAMES)) };
    let credit = s.credit.clone();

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
            let mut why = String::from("Phiên đã kết thúc.");
            while let Some(e) = rx.recv().await {
                match e {
                    RdpOutputEvent::Connected => events(Event::Connected),
                    RdpOutputEvent::DesktopUpdate(u) => {
                        let (px, w, h, r) = u.into_parts();
                        let Ok(p) = credit.acquire().await else { break };
                        p.forget();
                        frames(pack(px, [r.left, r.top, r.right - r.left + 1, r.bottom - r.top + 1, w.get(), h.get()]));
                    }
                    RdpOutputEvent::Image { buffer, width, height } => {
                        let Ok(p) = credit.acquire().await else { break };
                        p.forget();
                        frames(pack(buffer, [0, 0, width.get(), height.get(), width.get(), height.get()]));
                    }
                    RdpOutputEvent::PointerDefault => events(Event::Cursor("default")),
                    RdpOutputEvent::PointerHidden => events(Event::Cursor("none")),
                    RdpOutputEvent::ConnectionFailure(e) => { why = explain(&e); break }
                    RdpOutputEvent::Terminated(r) => {
                        why = match r { Ok(r) => format!("Phiên đã kết thúc: {}", r.description()), Err(e) => format!("Mất kết nối: {e:#}") };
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

fn explain(e: &(dyn std::error::Error + 'static)) -> String {
    let (mut all, mut cur) = (e.to_string(), e.source());
    while let Some(s) = cur { all.push_str(": "); all.push_str(&s.to_string()); cur = s.source() }
    let l = all.to_lowercase();
    let hint = if l.contains("logon") || l.contains("credssp") || l.contains("denied") { "Đăng nhập bị từ chối: kiểm tra user, mật khẩu và domain." }
        else if l.contains("certificate") { "Đã dừng vì chứng chỉ của máy chưa được tin." }
        else if l.contains("refused") { "Máy từ chối kết nối. Kiểm tra port và Remote Desktop." }
        else if l.contains("timed out") || l.contains("timeout") || l.contains("deadline") { "Hết thời gian chờ. Kiểm tra IP, port và VPN." }
        else { "Không kết nối được." };
    format!("{hint}\n{all}")
}

#[test]
fn packs_pixels_as_rgba() {
    assert_eq!(pack(vec![0x00112233], [1, 2, 1, 1, 9, 9])[12..], [0x11, 0x22, 0x33, 0xFF]);
    assert_eq!(size(1367), 1366);
}
