//! Chạy với server thật. Bỏ qua nếu không đặt DQT_SSH / DQT_RDP (user:matkhau@host:port); DQT_KEY là private key.
use std::{path::Path, sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}}, time::Duration};
use devqn_term::{ask::{AskFn, AskKind, Reply}, files::{self, Progress}, rdp, ssh::{self, Target}, term::{Flow, TermCmd}, trust::TrustStore};
use tokio_util::sync::CancellationToken;

fn parse(var: &str) -> Option<(String, String, String, u16)> {
    let v = std::env::var(var).ok()?;
    let (cred, addr) = v.rsplit_once('@')?;
    let (u, p) = cred.split_once(':')?;
    let (h, port) = addr.split_once(':')?;
    Some((u.into(), p.into(), h.into(), port.parse().ok()?))
}
fn asker(pass: Option<String>, trust: bool, n: Arc<AtomicUsize>) -> AskFn {
    Arc::new(move |k, _, _, _| { n.fetch_add(1, Ordering::SeqCst); match k {
        AskKind::Confirm => trust.then(|| Reply { text: String::new(), save: false }),
        AskKind::Password => pass.clone().map(|text| Reply { text, save: false }), _ => None } })
}
fn key(t: &(String, String, String, u16)) -> Target { Target { host: t.2.clone(), port: t.3, user: t.0.clone(), key_path: std::env::var("DQT_KEY").unwrap() } }

#[tokio::test(flavor = "multi_thread")]
async fn ssh_shell_sftp_and_host_key() {
    let Some(t) = parse("DQT_SSH") else { return };
    let d = tempfile::tempdir().unwrap();
    let trust = Arc::new(TrustStore::new(d.path()));
    let n = Arc::new(AtomicUsize::new(0));
    assert!(ssh::connect(&key(&t), None, false, trust.clone(), asker(None, false, n.clone())).await.err().unwrap().to_string().contains("chưa được tin"));
    let c = ssh::connect(&key(&t), None, false, trust.clone(), asker(None, true, n.clone())).await.unwrap();
    assert_eq!(n.load(Ordering::SeqCst), 2);
    // Lần sau không hỏi lại
    let _ = ssh::connect(&key(&t), None, false, trust.clone(), asker(None, false, n.clone())).await.unwrap();
    assert_eq!(n.load(Ordering::SeqCst), 2);

    // Nhiều dữ liệu, có báo nhận, không mất byte nào
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let got = Arc::new(Mutex::new(Vec::new()));
    let (g, slot) = (got.clone(), Arc::new(Mutex::new(None::<Flow>)));
    let s2 = slot.clone();
    let flow = Flow::new(Arc::new(move |b: Vec<u8>| { let n = b.len(); g.lock().unwrap().extend(b); if let Some(f) = &*s2.lock().unwrap() { f.ack(n) } }));
    *slot.lock().unwrap() = Some(flow.clone());
    tx.send(TermCmd::Resize(133, 41)).ok();
    tx.send(TermCmd::Data("sleep 0.3; stty size; echo tiếng-Việt; seq 1 600000 | md5sum; seq 1 600000; exit\n".into())).ok();
    tokio::time::timeout(Duration::from_secs(60), ssh::shell(&c.handle, 80, 24, rx, flow)).await.unwrap().unwrap();
    let out = String::from_utf8(got.lock().unwrap().clone()).unwrap();
    assert!(out.contains("41 133") && out.contains("tiếng-Việt"));
    assert_eq!(out.lines().filter(|l| l.trim().parse::<u32>().is_ok()).count(), 600000);

    let s = ssh::sftp(&c.handle).await.unwrap();
    let (src, remote, back) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let data: Vec<u8> = (0..20_000_000u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
    std::fs::create_dir(src.path().join("tệp")).unwrap();
    std::fs::write(src.path().join("tệp/ảnh.bin"), &data).unwrap();
    let r = remote.path().to_str().unwrap();
    let quiet = |_: &str, _: u64, _: u64| {};
    let t0 = std::time::Instant::now();
    files::upload(&s, &src.path().join("tệp"), r, &mut Progress::new(&quiet, CancellationToken::new())).await.unwrap();
    let up = t0.elapsed();
    files::download(&s, &format!("{r}/tệp"), true, &back.path().join("về"), &mut Progress::new(&quiet, CancellationToken::new())).await.unwrap();
    eprintln!("20 MB lên {up:?}, xuống {:?}", t0.elapsed() - up);
    assert!(std::fs::read(back.path().join("về/ảnh.bin")).unwrap() == data);
    // Dừng giữa chừng không để lại file dở
    let stop = CancellationToken::new();
    let s2 = stop.clone();
    let cut = move |_: &str, _: u64, _: u64| s2.cancel();
    assert!(files::download(&s, &format!("{r}/tệp/ảnh.bin"), false, &back.path().join("dở"), &mut Progress::new(&cut, stop)).await.is_err());
    assert_eq!(std::fs::read_dir(back.path()).unwrap().count(), 1);
    // Sửa file giữ nguyên quyền
    let f = format!("{r}/a.sh");
    std::fs::write(&f, "cũ dài hơn").unwrap();
    std::process::Command::new("chmod").args(["750", &f]).status().unwrap();
    assert_eq!(files::read_text(&s, &f).await.unwrap(), "cũ dài hơn");
    files::write_text(&s, &f, "mới").await.unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "mới");
    assert!(std::process::Command::new("test").args(["-x", &f]).status().unwrap().success());
    // Xóa thư mục không đi theo symlink
    std::process::Command::new("ln").args(["-s", back.path().to_str().unwrap(), &format!("{r}/tệp/lk")]).status().unwrap();
    files::remove(&s, &format!("{r}/tệp"), true).await.unwrap();
    assert!(!Path::new(&format!("{r}/tệp")).exists() && back.path().join("về/ảnh.bin").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn ssh_password() {
    let Some(t) = parse("DQT_SSH") else { return };
    let d = tempfile::tempdir().unwrap();
    let trust = Arc::new(TrustStore::new(d.path()));
    let target = Target { host: t.2, port: t.3, user: t.0, key_path: String::new() };
    let n = Arc::new(AtomicUsize::new(0));
    // Mật khẩu đã lưu bị sai thì hỏi lại
    let c = ssh::connect(&target, Some("sai".into()), true, trust.clone(), asker(Some(t.1), true, n.clone())).await.unwrap();
    assert!(c.password.is_some() && c.save.is_none());
    assert!(ssh::connect(&target, None, true, trust, asker(Some("sai".into()), true, n)).await.err().unwrap().to_string().contains("từ chối"));
}

#[test]
fn rdp_draws_types_and_resizes() {
    let Some((user, password, host, port)) = parse("DQT_RDP") else { return };
    let d = tempfile::tempdir().unwrap();
    let trust = Arc::new(TrustStore::new(d.path()));
    let screen = Arc::new(Mutex::new((0usize, 0usize, Vec::<u8>::new())));
    let (sc, log) = (screen.clone(), Arc::new(Mutex::new(vec![])));
    let l = log.clone();
    let slot = Arc::new(Mutex::new(None::<rdp::Session>));
    let s2 = slot.clone();
    let n = Arc::new(AtomicUsize::new(0));
    let s = rdp::start(rdp::Options { host, port, user, password, width: 1024, height: 768, scale: 100 }, trust, asker(None, true, n.clone()), Arc::new(move |f: Vec<u8>| {
        let v: Vec<usize> = f[..12].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]]) as usize).collect();
        let mut s = sc.lock().unwrap();
        if (s.0, s.1) != (v[4], v[5]) { *s = (v[4], v[5], vec![0; v[4] * v[5] * 4]) }
        for y in 0..v[3] { let (a, b) = (((v[1] + y) * v[4] + v[0]) * 4, 12 + y * v[2] * 4); s.2[a..a + v[2] * 4].copy_from_slice(&f[b..b + v[2] * 4]) }
        drop(s);
        if let Some(x) = &*s2.lock().unwrap() { x.ack() }
    }), Arc::new(move |e| l.lock().unwrap().push(format!("{e:?}"))), None).unwrap();
    *slot.lock().unwrap() = Some(s.clone());
    let save = |name: &str| { let s = screen.lock().unwrap(); if let Ok(d) = std::env::var("DQT_OUT") { let mut b = format!("P6 {} {} 255\n", s.0, s.1).into_bytes(); b.extend(s.2.chunks(4).flat_map(|p| [p[0], p[1], p[2]])); std::fs::write(format!("{d}/{name}.ppm"), b).unwrap() } };
    std::thread::sleep(Duration::from_secs(12));
    save("rdp1");
    s.input(vec![rdp::Input::Button { b: 0, down: true, x: 200, y: 150 }, rdp::Input::Button { b: 0, down: false, x: 200, y: 150 }]);
    // l s Enter
    for k in [0x26, 0x1F, 0x1C] { s.input(vec![rdp::Input::Key { code: k, down: true }, rdp::Input::Key { code: k, down: false }]); std::thread::sleep(Duration::from_millis(100)); }
    std::thread::sleep(Duration::from_secs(2));
    save("rdp2");
    s.resize(1301, 700, 100);
    std::thread::sleep(Duration::from_secs(10));
    save("rdp3");
    let size = { let s = screen.lock().unwrap(); (s.0, s.1) };
    s.close();
    std::thread::sleep(Duration::from_secs(2));
    let log = log.lock().unwrap();
    eprintln!("{log:?} hỏi {} lần, cỡ cuối {size:?}", n.load(Ordering::SeqCst));
    assert!(log.iter().any(|e| e == "Connected") && log.iter().any(|e| e.starts_with("Closed")));
    assert_eq!(n.load(Ordering::SeqCst), 1);
}
