//! Kết nối SSH: xác minh khóa server, đăng nhập, mở terminal và SFTP.
use std::{sync::Arc, time::Duration};
use anyhow::{Result, anyhow, bail};
use russh::{ChannelMsg, client::{self, Handle, KeyboardInteractiveAuthResponse}, keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate, load_secret_key}};
use russh_sftp::client::SftpSession;
use tokio::sync::mpsc;
use crate::{ask::{AskFn, AskKind, ask}, term::{Flow, TermCmd}, trust::{Trust, TrustStore}};

#[derive(Clone)]
pub struct Target { pub host: String, pub port: u16, pub user: String, pub key_path: String }

pub struct Verifier { who: String, trust: Arc<TrustStore>, ask: AskFn }

impl client::Handler for Verifier {
    type Error = anyhow::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else { bail!("Server dùng chứng chỉ SSH, app chưa hỗ trợ.") };
        let print = format!("{} {}", key.algorithm(), key.fingerprint(HashAlg::Sha256));
        let state = self.trust.check(&self.who, &print)?;
        let host = self.who.trim_start_matches("ssh ");
        let ok = match state {
            Trust::Known => return Ok(true),
            Trust::New => ask(&self.ask, AskKind::Confirm, format!("Lần đầu kết nối {host}"), format!("Khóa của server:\n{print}\n\nTin server này và ghi nhớ?"), false).await,
            Trust::Changed => ask(&self.ask, AskKind::Danger, format!("Khóa của {host} đã khác lần trước"),
                format!("Server có thể vừa được cài lại, nhưng cũng có thể có kẻ đứng giữa để lấy mật khẩu. Chỉ tiếp tục nếu bạn biết chắc server mới đổi.\n\nKhóa mới:\n{print}"), false).await,
        }.is_some();
        if ok { self.trust.trust(&self.who, &print)? }
        Ok(ok)
    }
}

pub struct Connected { pub handle: Handle<Verifier>, /** Mật khẩu người dùng vừa chọn lưu. */ pub save: Option<String>, pub password: Option<String> }

pub async fn connect(t: &Target, saved: Option<String>, can_save: bool, trust: Arc<TrustStore>, asker: AskFn) -> Result<Connected> {
    let tcp = tokio::time::timeout(Duration::from_secs(15), tokio::net::TcpStream::connect((t.host.as_str(), t.port))).await
        .map_err(|_| anyhow!("Hết thời gian chờ. Kiểm tra IP, port và VPN."))?
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::ConnectionRefused => anyhow!("Server từ chối kết nối. Kiểm tra port và dịch vụ SSH."),
            _ => anyhow!("Không kết nối được: {e}"),
        })?;
    let mut config = client::Config::default();
    config.keepalive_interval = Some(Duration::from_secs(30));
    config.keepalive_max = 3;
    config.nodelay = true;
    let v = Verifier { who: format!("ssh {}:{}", t.host, t.port), trust, ask: asker.clone() };
    let mut h = client::connect_stream(Arc::new(config), tcp, v).await.map_err(|e| match e.downcast_ref::<russh::Error>() {
        Some(russh::Error::UnknownKey) => anyhow!("Đã dừng vì khóa của server chưa được tin."),
        _ => anyhow!("Bắt tay SSH thất bại: {e}"),
    })?;

    let mut pass = saved;
    let mut save = None;
    if !t.key_path.is_empty() {
        let key = loop {
            match load_secret_key(&t.key_path, pass.as_deref()) {
                Ok(k) => break k,
                Err(russh::keys::Error::IO(e)) => bail!("Không đọc được file private key: {e}"),
                Err(e) => {
                    let title = if pass.is_none() { "Passphrase của private key" } else { "Không mở được private key, nhập lại passphrase" };
                    let r = ask(&asker, AskKind::Password, title, format!("{}\n{e}", t.key_path), can_save).await.ok_or_else(|| anyhow!("Đã hủy."))?;
                    save = r.save.then(|| r.text.clone());
                    pass = Some(r.text);
                }
            }
        };
        let hash = h.best_supported_rsa_hash().await?.flatten();
        if h.authenticate_publickey(&t.user, PrivateKeyWithHashAlg::new(Arc::new(key), hash)).await?.success() {
            return Ok(Connected { handle: h, save, password: pass });
        }
        // Server có thể cần thêm OTP sau khi nhận key
        if interactive(&mut h, &t.user, None, &asker).await? { return Ok(Connected { handle: h, save, password: pass }) }
        bail!("Server không nhận private key này cho user {}.", t.user);
    }

    for attempt in 0..3 {
        if pass.is_none() {
            let title = if attempt == 0 { "Nhập mật khẩu" } else { "Sai user hoặc mật khẩu, nhập lại" };
            let r = ask(&asker, AskKind::Password, title, format!("{}@{}", t.user, t.host), can_save).await.ok_or_else(|| anyhow!("Đã hủy."))?;
            save = r.save.then(|| r.text.clone());
            pass = Some(r.text);
        }
        let p = pass.take().unwrap_or_default();
        // Server ngắt kết nối sau quá nhiều lần sai: cũng là đăng nhập bị từ chối
        let ok = match h.authenticate_password(&t.user, &p).await {
            Ok(client::AuthResult::Success) => true,
            Ok(client::AuthResult::Failure { remaining_methods, .. }) => {
                remaining_methods.contains(&russh::MethodKind::KeyboardInteractive) && match interactive(&mut h, &t.user, Some(&p), &asker).await {
                    Ok(ok) => ok,
                    Err(_) if h.is_closed() => break,
                    Err(e) => return Err(e),
                }
            }
            Err(_) if attempt > 0 || h.is_closed() => break,
            Err(e) => return Err(e.into()),
        };
        if ok {
            return Ok(Connected { handle: h, save, password: Some(p) });
        }
        save = None;
    }
    bail!("Đăng nhập bị từ chối: sai user hoặc mật khẩu.")
}

/// Đăng nhập kiểu hỏi đáp (OTP). Câu hỏi mật khẩu đầu tiên tự trả lời bằng `password`.
async fn interactive(h: &mut Handle<Verifier>, user: &str, password: Option<&str>, asker: &AskFn) -> Result<bool> {
    let (mut password, mut used) = (password, false);
    let mut r = h.authenticate_keyboard_interactive_start(user, None).await?;
    for _ in 0..10 {
        match r {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
            KeyboardInteractiveAuthResponse::InfoRequest { instructions, prompts, .. } => {
                let mut out = vec![];
                for p in prompts {
                    let is_pass = p.prompt.to_lowercase().contains("password");
                    if is_pass && let Some(x) = password.take() { out.push(x.to_string()); used = true; continue }
                    // Server hỏi lại đúng câu vừa trả lời: mật khẩu sai
                    if is_pass && used { return Ok(false) }
                    let kind = if p.echo { AskKind::Text } else { AskKind::Password };
                    out.push(ask(asker, kind, p.prompt.trim(), instructions.as_str(), false).await.ok_or_else(|| anyhow!("Đã hủy."))?.text);
                }
                r = h.authenticate_keyboard_interactive_respond(out).await?;
            }
        }
    }
    Ok(false)
}

/// Chạy shell tới khi phiên kết thúc.
pub async fn shell(h: &Handle<Verifier>, cols: u16, rows: u16, mut rx: mpsc::UnboundedReceiver<TermCmd>, flow: Flow) -> Result<()> {
    let ch = h.channel_open_session().await?;
    ch.request_pty(false, "xterm-256color", cols.into(), rows.into(), 0, 0, &[]).await?;
    ch.request_shell(false).await?;
    let (mut read, write) = ch.split();
    // Hai chiều chạy riêng: màn hình nghẽn thì vẫn gõ Ctrl+C được
    let input = async {
        while let Some(c) = rx.recv().await {
            match c {
                TermCmd::Data(d) => write.data_bytes(d).await?,
                TermCmd::Resize(c, r) => write.window_change(c.into(), r.into(), 0, 0).await?,
                TermCmd::Close => break,
            }
        }
        Ok::<_, russh::Error>(())
    };
    let output = async {
        while let Some(m) = read.wait().await {
            match m {
                ChannelMsg::Data { data } => flow.send(&data).await,
                ChannelMsg::ExtendedData { data, .. } => flow.send(&data).await,
                ChannelMsg::Close => break,
                _ => {}
            }
        }
    };
    tokio::select! { r = input => { r?; } _ = output => {} }
    Ok(())
}

pub async fn sftp(h: &Handle<Verifier>) -> Result<SftpSession> {
    let ch = h.channel_open_session().await?;
    ch.request_subsystem(true, "sftp").await?;
    Ok(SftpSession::new(ch.into_stream()).await?)
}
