//! FTP and FTPS. A connection does one thing at a time, so it is reopened after a failed transfer.
use crate::{
    ask::AskFn,
    files::{Entry, Progress, join, pump},
    trust::TrustStore,
};
use anyhow::{Context, Result, anyhow, bail};
use std::{
    str::FromStr,
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};
use suppaftp::{
    FtpError, Mode, Status,
    list::{File, ListParser},
    tokio::{AsyncRustlsConnector, AsyncRustlsFtpStream},
    types::FileType,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    time::timeout,
};

#[derive(Clone)]
pub struct Login {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub tls: bool,
}

pub struct Ftp {
    login: Login,
    trust: Arc<TrustStore>,
    ask: AskFn,
    conn: Option<AsyncRustlsFtpStream>,
    way: Way,
    /// `way` has worked once. Until then a failed listing tries the next one.
    settled: bool,
    /// The server speaks TLS from the first byte instead of greeting, as on port 990.
    implicit: bool,
}

/// How to ask for a listing, and who opens the data connection.
type Way = (Mode, bool);
/// In the order they are tried. The flag means MLSD, which has exact sizes and times; old servers only know LIST.
const WAYS: [Way; 5] = [
    (Mode::Passive, true),
    (Mode::Passive, false),
    (Mode::ExtendedPassive, false),
    (Mode::Active, true),
    (Mode::Active, false),
];
const WAIT: Duration = Duration::from_secs(12);

/// A path with a line break could inject another FTP command.
fn safe(p: &str) -> Result<&str> {
    if p.contains(['\r', '\n', '\0']) {
        bail!(t!("The file name contains invalid characters"))
    }
    Ok(p)
}

/// The server did not accept the user name or password. Holds its answer.
#[derive(Debug)]
pub struct Refused(String);
impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&t!("FTP sign-in refused by the server: {0}", self.0))
    }
}
impl std::error::Error for Refused {}

/// The words of the server, without the technical wrapping.
fn said(e: &FtpError) -> String {
    match e {
        FtpError::UnexpectedResponse(r) => String::from_utf8_lossy(&r.body).trim().to_string(),
        e => e.to_string(),
    }
}
fn wants_tls(text: &str) -> bool {
    let t = text.to_lowercase();
    ["tls", "ssl", "encrypt", "secure", "auth first", "cleartext"].iter().any(|w| t.contains(w))
}

impl Ftp {
    pub async fn open(login: Login, trust: Arc<TrustStore>, ask: AskFn) -> Result<Self> {
        let mut f = Self { login, trust, ask, conn: None, way: WAYS[0], settled: false, implicit: false };
        f.implicit = f.login.port == 990;
        f.connect().await?;
        // Signing in proves little: most FTP problems only show when data is sent, so find out now what works
        let home = f.real(".").await?;
        f.list(&home).await?;
        Ok(f)
    }

    async fn connect(&mut self) -> Result<()> {
        let mut c = self.greet().await?;
        if let Err(e) = c.login(&self.login.user, &self.login.password).await {
            let why = said(&e);
            // Many servers accept passwords only over TLS and say so in the refusal
            if self.login.tls || !wants_tls(&why) {
                return Err(Refused(why).into());
            }
            self.login.tls = true;
            c = self.greet().await?;
            c.login(&self.login.user, &self.login.password).await.map_err(|e| Refused(said(&e)))?;
        }
        c.transfer_type(FileType::Binary).await?;
        c.set_mode(self.way.0);
        self.conn = Some(c);
        Ok(())
    }

    /// Connects up to the sign-in, with TLS if it is on.
    async fn greet(&mut self) -> Result<AsyncRustlsFtpStream> {
        let l = self.login.clone();
        let tcp = crate::ssh::dial(&l.host, l.port).await?;
        if !self.implicit {
            let mut first = [0; 4];
            if timeout(WAIT, tcp.peek(&mut first)).await.is_err() {
                if !l.tls {
                    bail!(t!("The FTP server did not answer: {0}", t!("no greeting")))
                }
                self.implicit = true;
            } else if &first == b"SSH-" {
                bail!(t!("This port belongs to an SSH server, not FTP. Change the type of the session to SFTP."))
            }
        }
        let implicit = self.implicit;
        let c = if implicit || l.tls {
            let (trust, ask, who) = (self.trust.clone(), self.ask.clone(), format!("ftp {}:{}", l.host, l.port));
            let cb: ironrdp_tls::CertificateValidationCallback =
                Arc::new(move |cert, _, why| crate::rdp::verify(&trust, &ask, &who, cert, why));
            let mut cfg =
                ironrdp_tls::rustls_client_config(ironrdp_tls::CertificateValidation::Strict, &l.host, Some(cb))?;
            // Servers may insist that data connections resume the TLS session of the control connection
            cfg.resumption = tokio_rustls::rustls::client::Resumption::default();
            let (host, tls) =
                (l.host.clone(), AsyncRustlsConnector::from(tokio_rustls::TlsConnector::from(Arc::new(cfg))));
            // The TLS handshake may stop to ask the user, so it runs on its own thread
            tokio::task::spawn_blocking(move || {
                tokio::runtime::Handle::current().block_on(async {
                    if implicit {
                        let mut c = AsyncRustlsFtpStream::connect_secure_implicit_with_stream(tcp, tls, &host).await?;
                        // Encrypt the data connections too
                        c.custom_command("PBSZ 0", &[Status::CommandOk]).await?;
                        c.custom_command("PROT P", &[Status::CommandOk]).await?;
                        Ok(c)
                    } else {
                        AsyncRustlsFtpStream::connect_with_stream(tcp).await?.into_secure(tls, &host).await
                    }
                })
            })
            .await?
            .map_err(|e| anyhow!(t!("Could not start TLS: {0}", said(&e))))?
        } else {
            AsyncRustlsFtpStream::connect_with_stream(tcp)
                .await
                .map_err(|e| anyhow!(t!("The FTP server did not answer: {0}", said(&e))))?
        };
        // A closed port must not hang the transfer
        let mut c = c.passive_stream_builder(|to| {
            Box::pin(async move {
                match timeout(WAIT, TcpStream::connect(to)).await {
                    Ok(r) => r.map_err(FtpError::ConnectionError),
                    Err(_) => Err(FtpError::ConnectionError(std::io::ErrorKind::TimedOut.into())),
                }
            })
        });
        // Servers behind NAT announce their private address; the data port is always on the host we already reached
        c.set_passive_nat_workaround(true);
        Ok(c)
    }

    async fn live(&mut self) -> Result<&mut AsyncRustlsFtpStream> {
        let ok = match &mut self.conn {
            // Routers forget idle connections without a word, so do not wait long for the answer
            Some(c) => matches!(timeout(WAIT, c.noop()).await, Ok(Ok(_))),
            None => false,
        };
        if !ok {
            let again = self.conn.take().is_some();
            if let Err(e) = self.connect().await {
                // Servers with a small limit need a moment to notice that the old connection is gone
                if !again && !self.settled || !e.to_string().contains("421") {
                    return Err(e);
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
                self.connect().await?
            }
        }
        self.conn.as_mut().context(t!("not connected"))
    }

    pub async fn real(&mut self, path: &str) -> Result<String> {
        let c = self.live().await?;
        if path != "." {
            c.cwd(safe(path)?).await.map_err(|e| anyhow!(t!("Cannot open {0}: {1}", path, said(&e))))?
        }
        Ok(c.pwd().await?)
    }

    async fn lines(&mut self, dir: &str) -> Result<Vec<String>> {
        let mlsd = self.way.1;
        let c = self.live().await?;
        c.cwd(dir).await.map_err(|e| anyhow!(t!("Cannot open {0}: {1}", dir, said(&e))))?;
        let r = timeout(WAIT * 5, async { if mlsd { c.mlsd(None).await } else { c.list(None).await } }).await;
        let e = match r {
            Ok(Ok(l)) => return Ok(l),
            // A refusal, or a data port that cannot be reached: the connection itself is still fine
            Ok(Err(e @ (FtpError::UnexpectedResponse(_) | FtpError::ConnectionError(_)))) => {
                bail!(t!("The server did not send the list of files: {0}", said(&e)))
            }
            Ok(Err(e)) => said(&e),
            Err(_) => t!("no answer"),
        };
        self.conn = None; // it may still wait for the data connection
        bail!(t!("The server did not send the list of files: {0}", e))
    }

    pub async fn list(&mut self, dir: &str) -> Result<Vec<Entry>> {
        safe(dir)?;
        let mut got = self.lines(dir).await;
        if !self.settled {
            for (i, w) in WAYS[1..].iter().enumerate() {
                if got.is_ok() {
                    break;
                }
                self.way = *w;
                if let Some(c) = &mut self.conn {
                    c.set_mode(w.0)
                }
                let next = self.lines(dir).await;
                // Report the problem of a plain LIST in passive mode, the case that nearly every server supports
                if next.is_ok() || i == 0 {
                    got = next
                }
            }
            if got.is_err() {
                (self.way, self.conn) = (WAYS[0], None)
            }
            self.settled = got.is_ok();
        }
        let (lines, mlsd) = (got?, self.way.1);
        let parsed =
            lines.iter().filter_map(|l| if mlsd { ListParser::parse_mlsd(l).ok() } else { File::from_str(l).ok() });
        Ok(parsed
            .filter(|f| !matches!(f.name(), "." | "..") && !f.name().contains('/'))
            .map(|f| Entry {
                name: f.name().into(),
                hidden: f.name().starts_with('.'),
                path: join(dir, f.name()),
                dir: f.is_directory(),
                link: f.is_symlink(),
                size: f.size() as u64,
                mode: None,
                modified: f.modified().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            })
            .collect())
    }

    /// `None` when the server does not know the file or cannot tell its size.
    pub async fn size(&mut self, path: &str) -> Result<Option<u64>> {
        safe(path)?;
        Ok(self.live().await?.size(path).await.ok().map(|n| n as u64))
    }
    pub async fn set_modified(&mut self, path: &str, secs: u64) -> Result<()> {
        safe(path)?;
        let time = jiff::Timestamp::from_second(secs as i64)?.strftime("%Y%m%d%H%M%S").to_string();
        self.live().await?.custom_command(format!("MFMT {time} {path}"), &[Status::File]).await?;
        Ok(())
    }
    /// Another connection to the same server, for a transfer next to this one.
    pub async fn another(&self) -> Result<Self> {
        let mut f = Self {
            login: self.login.clone(),
            trust: self.trust.clone(),
            ask: self.ask.clone(),
            conn: None,
            way: self.way,
            settled: self.settled,
            implicit: self.implicit,
        };
        f.connect().await?;
        Ok(f)
    }

    pub async fn get(
        &mut self,
        path: &str,
        offset: u64,
        out: &mut (dyn AsyncWrite + Unpin + Send),
        p: &Progress<'_>,
    ) -> Result<()> {
        safe(path)?;
        self.live().await?;
        // Take the connection out: if the transfer fails it is dropped, and the next call reconnects
        let mut c = self.conn.take().context(t!("not connected"))?;
        if offset > 0 {
            c.resume_transfer(offset as usize).await?;
        }
        let mut s = c.retr_as_stream(path).await.map_err(|e| anyhow!(t!("Cannot read {0}: {1}", path, said(&e))))?;
        pump(&mut s, out, offset, p).await?;
        s.finish().await.map_err(|e| anyhow!(t!("The server reported a failed transfer: {0}", said(&e))))?;
        self.conn = Some(c);
        Ok(())
    }

    pub async fn put(
        &mut self,
        path: &str,
        offset: u64,
        input: &mut (dyn AsyncRead + Unpin + Send),
        p: &Progress<'_>,
    ) -> Result<()> {
        safe(path)?;
        self.live().await?;
        let mut c = self.conn.take().context(t!("not connected"))?;
        if offset > 0 {
            c.resume_transfer(offset as usize).await?;
        }
        let mut s = c.put_with_stream(path).await.map_err(|e| anyhow!(t!("Cannot write {0}: {1}", path, said(&e))))?;
        pump(input, &mut s, offset, p).await?;
        s.finish().await.map_err(|e| anyhow!(t!("The server reported a failed transfer: {0}", said(&e))))?;
        self.conn = Some(c);
        Ok(())
    }

    pub async fn mkdir(&mut self, p: &str) -> Result<()> {
        safe(p)?;
        Ok(self.live().await?.mkdir(p).await?)
    }
    pub async fn rm(&mut self, p: &str, dir: bool) -> Result<()> {
        safe(p)?;
        let c = self.live().await?;
        if dir {
            c.rmdir(p).await?
        } else {
            c.rm(p).await?
        }
        Ok(())
    }
    pub async fn rename(&mut self, a: &str, b: &str) -> Result<()> {
        safe(a)?;
        safe(b)?;
        Ok(self.live().await?.rename(a, b).await?)
    }
    pub async fn chmod(&mut self, p: &str, mode: u32) -> Result<()> {
        safe(p)?;
        self.live()
            .await?
            .site(format!("CHMOD {mode:o} {p}"))
            .await
            .map_err(|e| anyhow!(t!("The server refused to change permissions: {0}", e)))?;
        Ok(())
    }
}
