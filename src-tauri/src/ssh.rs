//! SSH connections: verifies the server key, signs in, opens terminals and SFTP.
use crate::{
    ask::{AskFn, AskKind, ask},
    term::{Flow, TermCmd},
    trust::{Trust, TrustStore},
    tunnel::Backward,
    x11,
};
use anyhow::{Context, Result, anyhow, bail};
use russh::{
    Channel, ChannelMsg, ChannelOpenFailure,
    client::{self, Handle, KeyboardInteractiveAuthResponse},
    keys::{
        HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate,
        agent::{
            AgentIdentity,
            client::{AgentClient, AgentStream},
        },
        load_secret_key,
    },
};
use russh_sftp::client::SftpSession;
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;

#[derive(Clone)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub key_path: String,
}

pub struct Verifier {
    who: String,
    trust: Arc<TrustStore>,
    ask: AskFn,
    back: Arc<Backward>,
}

impl client::Handler for Verifier {
    type Error = anyhow::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            bail!(t!("The server uses an SSH host certificate, which is not supported yet."))
        };
        let print = format!("{} {}", key.algorithm(), key.fingerprint(HashAlg::Sha256));
        let state = self.trust.check(&self.who, &print)?;
        let host = self.who.trim_start_matches("ssh ");
        let ok = match state {
            Trust::Known => return Ok(true),
            Trust::New => ask(&self.ask, AskKind::Confirm, t!("First connection to {0}", host), t!("Server key:\n{0}\n\nTrust this server and remember it?", print), false).await,
            Trust::Changed => ask(&self.ask, AskKind::Danger, t!("The key of {0} has changed", host),
                t!("The server may have been reinstalled, but someone could also be intercepting the connection to steal your password. Continue only if you know the server changed.\n\nNew key:\n{0}", print), false).await,
        }.is_some();
        if ok {
            self.trust.trust(&self.who, &print)?
        }
        Ok(ok)
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        ch: Channel<client::Msg>,
        _: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<()> {
        let to = self.back.remote.lock().unwrap().get(&port).cloned();
        tokio::spawn(async move {
            let Some((host, port)) = to else {
                return reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
            };
            match tokio::net::TcpStream::connect((host, port)).await {
                Ok(mut s) => {
                    reply.accept().await;
                    let _ = tokio::io::copy_bidirectional(&mut s, &mut ch.into_stream()).await;
                }
                Err(_) => reply.reject(ChannelOpenFailure::ConnectFailed).await,
            }
        });
        Ok(())
    }

    async fn server_channel_open_x11(
        &mut self,
        ch: Channel<client::Msg>,
        _: &str,
        _: u32,
        reply: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<()> {
        if !*self.back.x11.lock().unwrap() {
            reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        }
        tokio::spawn(async move {
            match x11::connect().await {
                Ok(mut s) => {
                    reply.accept().await;
                    let _ = tokio::io::copy_bidirectional(&mut s, &mut ch.into_stream()).await;
                }
                Err(_) => reply.reject(ChannelOpenFailure::ConnectFailed).await,
            }
        });
        Ok(())
    }
}

pub struct Connected {
    pub back: Arc<Backward>,
    pub handle: Handle<Verifier>,
    /** The password the user just chose to save. */
    pub save: Option<String>,
    pub password: Option<String>,
}

pub async fn dial(host: &str, port: u16) -> Result<tokio::net::TcpStream> {
    let s = tokio::time::timeout(Duration::from_secs(15), tokio::net::TcpStream::connect((host, port)))
        .await
        .map_err(|_| anyhow!(t!("Timed out reaching {0}:{1}. Check the address, port and VPN.", host, port)))?
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::ConnectionRefused => {
                anyhow!(t!("{0} refused the connection on port {1}. Check the port and the service.", host, port))
            }
            _ => anyhow!(t!("Could not connect to {0}:{1}: {2}", host, port, e)),
        })?;
    let _ = s.set_nodelay(true);
    // Routers forget connections that stay quiet, for example the one for FTP commands during a long transfer
    let alive = socket2::TcpKeepalive::new().with_time(Duration::from_secs(30)).with_interval(Duration::from_secs(10));
    let _ = socket2::SockRef::from(&s).set_tcp_keepalive(&alive);
    Ok(s)
}

/// Like `dial`, but through another SSH session if there is one. For libraries that insist on a real socket.
pub async fn socket_via(via: Option<&Handle<Verifier>>, host: &str, port: u16) -> Result<tokio::net::TcpStream> {
    let Some(h) = via else { return dial(host, port).await };
    let channel = h
        .channel_open_direct_tcpip(host, port.into(), "127.0.0.1", 0)
        .await
        .with_context(|| t!("The jump host could not reach {0}:{1}", host, port))?;
    let gate = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let near = tokio::net::TcpStream::connect(gate.local_addr()?).await?;
    let _ = near.set_nodelay(true);
    let me = near.local_addr()?;
    tokio::spawn(async move {
        // Another program could connect first
        while let Ok((mut s, from)) = gate.accept().await {
            if from == me {
                let _ = s.set_nodelay(true);
                let (mut from_far, to_far) = channel.split();
                {
                    let mut far = tokio::io::join(from_far.make_reader(), to_far.make_writer());
                    let _ = tokio::io::copy_bidirectional_with_sizes(&mut s, &mut far, 256 * 1024, 256 * 1024).await;
                }
                // Without this, a transfer that was given up would fill the SSH connection and stop everything in it
                let _ = to_far.close().await;
                return;
            }
        }
    });
    Ok(near)
}

/// A TCP connection, or a channel through another SSH session.
pub trait Stream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> Stream for T {}

pub async fn dial_via(via: Option<&Handle<Verifier>>, host: &str, port: u16) -> Result<Box<dyn Stream>> {
    Ok(match via {
        None => Box::new(dial(host, port).await?),
        Some(h) => Box::new(
            h.channel_open_direct_tcpip(host, port.into(), "127.0.0.1", 0)
                .await
                .with_context(|| t!("The jump host could not reach {0}:{1}", host, port))?
                .into_stream(),
        ),
    })
}

pub async fn connect(
    t: &Target,
    saved: Option<String>,
    can_save: bool,
    trust: Arc<TrustStore>,
    asker: AskFn,
    via: Option<&Handle<Verifier>>,
) -> Result<Connected> {
    let tcp = dial_via(via, &t.host, t.port).await?;
    let back = Arc::new(Backward::default());
    let mut config = client::Config::default();
    config.keepalive_interval = Some(Duration::from_secs(30));
    config.keepalive_max = 3;
    config.nodelay = true;
    let v = Verifier { who: format!("ssh {}:{}", t.host, t.port), trust, ask: asker.clone(), back: back.clone() };
    let mut h =
        client::connect_stream(Arc::new(config), tcp, v).await.map_err(|e| match e.downcast_ref::<russh::Error>() {
            Some(russh::Error::UnknownKey) => anyhow!(t!("Stopped because the server key was not trusted.")),
            _ => anyhow!(t!("SSH handshake failed: {0}", e)),
        })?;

    let mut pass = saved;
    let mut save = None;
    if !t.key_path.is_empty() {
        let key = loop {
            match load_secret_key(&t.key_path, pass.as_deref()) {
                Ok(k) => break k,
                Err(russh::keys::Error::IO(e)) => bail!(t!("Cannot read the private key file: {0}", e)),
                Err(e) => {
                    let title = if pass.is_none() {
                        t!("Private key passphrase")
                    } else {
                        t!("Could not unlock the private key, try the passphrase again")
                    };
                    let r = ask(&asker, AskKind::Password, title, format!("{}\n{e}", t.key_path), can_save)
                        .await
                        .ok_or_else(|| anyhow!(t!("Cancelled.")))?;
                    save = r.save.then(|| r.text.clone());
                    pass = Some(r.text);
                }
            }
        };
        let hash = h.best_supported_rsa_hash().await?.flatten();
        if h.authenticate_publickey(&t.user, PrivateKeyWithHashAlg::new(Arc::new(key), hash)).await?.success() {
            return Ok(Connected { back, handle: h, save, password: pass });
        }
        // The server may want a one-time code after the key
        if interactive(&mut h, &t.user, None, &asker).await? {
            return Ok(Connected { back, handle: h, save, password: pass });
        }
        bail!(t!("The server did not accept this private key for user {0}.", t.user));
    }

    if pass.is_none() && agent_sign_in(&mut h, &t.user).await {
        return Ok(Connected { back, handle: h, save, password: None });
    }

    for attempt in 0..3 {
        if pass.is_none() {
            let title =
                if attempt == 0 { t!("Enter the password") } else { t!("Wrong user name or password, try again") };
            let r = ask(&asker, AskKind::Password, title, format!("{}@{}", t.user, t.host), can_save)
                .await
                .ok_or_else(|| anyhow!(t!("Cancelled.")))?;
            save = r.save.then(|| r.text.clone());
            pass = Some(r.text);
        }
        let p = pass.take().unwrap_or_default();
        // Servers hang up after too many wrong passwords: that is a refused sign-in too
        let ok = match h.authenticate_password(&t.user, &p).await {
            Ok(client::AuthResult::Success) => true,
            Ok(client::AuthResult::Failure { remaining_methods, .. }) => {
                remaining_methods.contains(&russh::MethodKind::KeyboardInteractive)
                    && match interactive(&mut h, &t.user, Some(&p), &asker).await {
                        Ok(ok) => ok,
                        Err(_) if h.is_closed() => break,
                        Err(e) => return Err(e),
                    }
            }
            Err(_) if attempt > 0 || h.is_closed() => break,
            Err(e) => return Err(e.into()),
        };
        if ok {
            return Ok(Connected { back, handle: h, save, password: Some(p) });
        }
        save = None;
    }
    bail!(t!("Sign-in refused: wrong user name or password."))
}

/// Every SSH agent of this computer: OpenSSH and Pageant on Windows, `SSH_AUTH_SOCK` elsewhere.
async fn agents() -> Vec<AgentClient<Box<dyn AgentStream + Send + Unpin>>> {
    let mut found = Vec::new();
    #[cfg(windows)]
    {
        if let Ok(a) = AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await {
            found.push(a.dynamic());
        }
        if let Ok(a) = AgentClient::connect_pageant().await {
            found.push(a.dynamic());
        }
    }
    #[cfg(unix)]
    if let Ok(a) = AgentClient::connect_env().await {
        found.push(a.dynamic());
    }
    found
}

/// Offers the keys of the SSH agent. Only a few, because servers hang up after about six refused attempts
/// and the password still has to fit in.
async fn agent_sign_in(h: &mut Handle<Verifier>, user: &str) -> bool {
    let hash = h.best_supported_rsa_hash().await.ok().flatten().flatten();
    let mut left = 3;
    for mut agent in agents().await {
        let list = tokio::time::timeout(Duration::from_secs(3), agent.request_identities()).await;
        for id in list.ok().and_then(Result::ok).unwrap_or_default() {
            let AgentIdentity::PublicKey { key, .. } = id else { continue };
            if left == 0 || h.is_closed() {
                return false;
            }
            left -= 1;
            if h.authenticate_publickey_with(user, key, hash, &mut agent).await.is_ok_and(|r| r.success()) {
                return true;
            }
        }
    }
    false
}

/// Keyboard-interactive sign-in (one-time codes). The first password prompt is answered with `password`.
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
                    if is_pass && let Some(x) = password.take() {
                        out.push(x.to_string());
                        used = true;
                        continue;
                    }
                    // Asked again after answering: the password was wrong
                    if is_pass && used {
                        return Ok(false);
                    }
                    let kind = if p.echo { AskKind::Text } else { AskKind::Password };
                    out.push(
                        ask(asker, kind, p.prompt.trim(), instructions.as_str(), false)
                            .await
                            .ok_or_else(|| anyhow!(t!("Cancelled.")))?
                            .text,
                    );
                }
                r = h.authenticate_keyboard_interactive_respond(out).await?;
            }
        }
    }
    Ok(false)
}

/// Starts a shell in a terminal.
///
/// This must be the first channel of the connection. OpenSSH shows its welcome text (the "message of the day" and
/// the last sign-in) only to the first channel, so opening files or reading the load earlier would swallow it.
pub async fn open_shell(
    h: &Handle<Verifier>,
    x11_cookie: Option<String>,
    startup: &str,
    cols: u16,
    rows: u16,
) -> Result<Channel<client::Msg>> {
    let ch = h.channel_open_session().await?;
    ch.request_pty(false, "xterm-256color", cols.into(), rows.into(), 0, 0, &[]).await?;
    if let Some(c) = x11_cookie {
        ch.request_x11(false, false, x11::PROTOCOL, c, 0).await?
    }
    ch.request_shell(true).await?;
    if !startup.trim().is_empty() {
        ch.data_bytes(format!("{}\n", startup.trim()).into_bytes()).await?
    }
    Ok(ch)
}

/// Runs the shell until the session ends.
pub async fn shell(ch: Channel<client::Msg>, mut rx: mpsc::UnboundedReceiver<TermCmd>, flow: Flow) -> Result<()> {
    let (mut read, write) = ch.split();
    // Both directions run independently, so Ctrl+C works even while the screen is flooded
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
    // The default of 10 seconds is too short for a slow line with a full queue of blocks
    let cfg = russh_sftp::client::Config { request_timeout_secs: 60, ..Default::default() };
    Ok(SftpSession::new_with_config(ch.into_stream(), cfg).await?)
}

/// Runs one command and returns its output, without a terminal.
pub async fn exec(h: &Handle<Verifier>, cmd: &str) -> Result<String> {
    Ok(exec_status(h, cmd, Duration::from_secs(12)).await?.0)
}

/// The output and the exit code.
pub async fn exec_status(h: &Handle<Verifier>, cmd: &str, limit: Duration) -> Result<(String, Option<u32>)> {
    tokio::time::timeout(limit, async {
        let mut ch = h.channel_open_session().await?;
        ch.exec(true, cmd).await?;
        let (mut out, mut code) = (vec![], None);
        while let Some(m) = ch.wait().await {
            match m {
                ChannelMsg::Data { data } if out.len() < 1 << 20 => out.extend_from_slice(&data),
                ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                ChannelMsg::Close => break,
                _ => {}
            }
        }
        Ok((String::from_utf8_lossy(&out).into_owned(), code))
    })
    .await
    .map_err(|_| anyhow!(t!("The server took too long to answer.")))?
}

/// Numbers for the monitoring bar. Reads /proc, so Linux only.
pub const STATS: &str = "[ -r /proc/stat ] || exit 1; cat /proc/loadavg /proc/uptime; grep -c ^processor /proc/cpuinfo; head -n1 /proc/stat; grep -E '^(MemTotal|MemAvailable|MemFree|SwapTotal|SwapFree):' /proc/meminfo; echo =disk; df -Pk / 2>/dev/null | tail -n1; echo =net; tail -n +3 /proc/net/dev; echo =who; who 2>/dev/null | wc -l";

/// The current folder of the tab's shell: the process with a terminal that shares our parent.
pub const CWD: &str = r#"for d in /proc/[0-9]*; do read -r l < "$d/stat" || continue; l=${l##*) }; set -- $l; if [ "$2" = "$PPID" ] && [ "$5" != 0 ]; then readlink "$d/cwd"; exit; fi; done 2>/dev/null"#;
