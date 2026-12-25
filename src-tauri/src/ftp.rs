//! FTP and FTPS. A connection does one thing at a time, so it is reopened after a failed transfer.
use crate::{
    ask::AskFn,
    files::{Entry, Progress, join, pump},
    ssh::{Verifier, socket_via},
    trust::TrustStore,
};
use anyhow::{Context, Result, anyhow, bail};
use russh::client::Handle;
use std::{
    str::FromStr,
    sync::{Arc, Mutex},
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
    net::{TcpListener, TcpStream},
    time::{Instant, sleep, timeout},
};

#[derive(Clone)]
pub struct Login {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub tls: bool,
    /// The last jump host. Everything goes through its one SSH connection.
    pub via: Option<Arc<Handle<Verifier>>>,
}

pub struct Ftp {
    login: Login,
    trust: Arc<TrustStore>,
    ask: AskFn,
    conn: Option<AsyncRustlsFtpStream>,
    data: Data,
    way: Way,
    /// `way` has worked once. Until then a failed listing tries the next one.
    settled: bool,
    /// When the connection was last known to work.
    used: Option<Instant>,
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
/// Networks with several internet lines may send every connection out with another address, and FTP servers refuse
/// data connections that do not come from the address that signed in. Every try has a new chance to take the same line.
const TRIES: usize = 16;
/// A server that really has no working data port must not be asked forever.
const PATIENCE: Duration = Duration::from_secs(20);

/// The server refused or cut the data connection. Trying again may help.
#[derive(Debug)]
pub struct Crossed(pub String);
impl std::fmt::Display for Crossed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Crossed {}

fn cut(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::*;
    matches!(e.kind(), ConnectionReset | ConnectionAborted | BrokenPipe | UnexpectedEof | NotConnected)
}
/// Whether this looks like a data connection that came from the wrong address.
fn crossed(e: &FtpError) -> bool {
    match e {
        // 425 cannot open the data connection, 426 it was closed
        FtpError::UnexpectedResponse(r) => matches!(r.status.code(), 425 | 426),
        FtpError::ConnectionError(e) => cut(e),
        // A listing that broke off, or TLS on a connection that the server closed
        FtpError::BadResponse | FtpError::SecureError(_) => true,
        _ => false,
    }
}
/// A second handle to the data connection, and how long it took to connect. It must not live longer than the start of a
/// transfer: the connection only closes when all handles are gone.
type Data = Arc<Mutex<Option<(socket2::Socket, Duration)>>>;

/// Ends when the server closed the data connection without using it. Some servers do that without a word and then keep
/// waiting for a connection from the right address.
async fn dropped(data: &Data) {
    loop {
        sleep(Duration::from_millis(30)).await;
        let took = {
            let mut d = data.lock().unwrap();
            let Some((s, took)) = &*d else { continue };
            match s.peek(&mut [std::mem::MaybeUninit::uninit()]) {
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                Ok(1..) => {
                    // It is in use
                    *d = None;
                    continue;
                }
                _ => *took,
            }
        };
        // An empty file or folder looks the same, but then the server also answers
        return sleep(Duration::from_millis(400) + took * 4).await;
    }
}
/// A data connection that is opened again, to the same port, each time the server closes it unused. This saves signing
/// in again, which would fill up the connections that the server allows.
async fn stubborn(host: String, port: u16) -> Result<TcpStream> {
    let mut far = crate::ssh::dial(&host, port).await?;
    let gate = TcpListener::bind(("127.0.0.1", 0)).await?;
    let near = TcpStream::connect(gate.local_addr()?).await?;
    let me = near.local_addr()?;
    let mut inner = loop {
        // Another program could connect first
        let (s, from) = gate.accept().await?;
        if from == me {
            break s;
        }
    };
    tokio::spawn(async move {
        for _ in 0..TRIES * 2 {
            let (mut one, mut two) = ([0], [0]);
            tokio::select! {
                r = far.peek(&mut one) => if matches!(r, Ok(1..)) { break },
                // Also when the transfer was given up
                _ = inner.peek(&mut two) => break,
            }
            sleep(Duration::from_millis(20)).await;
            // An empty file ends the same way, but then the port is closed and this fails at once
            match timeout(Duration::from_secs(4), TcpStream::connect((host.as_str(), port))).await {
                Ok(Ok(s)) => far = s,
                _ => return,
            }
        }
        let _ = tokio::io::copy_bidirectional_with_sizes(&mut inner, &mut far, 256 * 1024, 256 * 1024).await;
    });
    Ok(near)
}

/// Runs a command that opens a data connection.
async fn start<T>(data: &Data, f: impl Future<Output = Result<T, FtpError>>) -> Result<T, FtpError> {
    *data.lock().unwrap() = None;
    let r = tokio::select! {
        r = f => r,
        _ = dropped(data) => {
            Err(FtpError::ConnectionError(std::io::ErrorKind::ConnectionReset.into()))
        }
    };
    *data.lock().unwrap() = None;
    r
}

/// Counts the tries for one data connection.
struct Luck(usize, Instant);
impl Luck {
    fn new() -> Self {
        Self(0, Instant::now())
    }
    /// Waits a moment before the next try. False if it is time to give up.
    async fn again(&mut self) -> bool {
        self.0 += 1;
        if self.0 >= TRIES || self.1.elapsed() > PATIENCE {
            return false;
        }
        sleep(Duration::from_millis(50 * self.0 as u64)).await;
        true
    }
    /// The commands may be on the line that data hardly ever takes: sign in again now and then.
    fn renew(&self) -> bool {
        self.0 % 6 == 0
    }
}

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

/// Marks a transfer that the server cut off.
fn broken(e: anyhow::Error) -> anyhow::Error {
    match e.downcast_ref::<std::io::Error>() {
        Some(io) if cut(io) => Crossed(t!("The server closed the data connection: {0}", io)).into(),
        _ => e,
    }
}

impl Ftp {
    pub async fn open(login: Login, trust: Arc<TrustStore>, ask: AskFn) -> Result<Self> {
        let mut f = Self {
            login,
            trust,
            ask,
            conn: None,
            data: Data::default(),
            way: WAYS[0],
            settled: false,
            used: None,
            implicit: false,
        };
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
        let tcp = socket_via(l.via.as_deref(), &l.host, l.port).await?;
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
        // Servers behind NAT announce their private address; the data port is always on the host we already reached
        let data = self.data.clone();
        let mut c = c.passive_stream_builder(move |to| {
            let (l, data) = (l.clone(), data.clone());
            Box::pin(async move {
                let new = tokio::spawn(async move {
                    if l.via.is_none() {
                        stubborn(l.host, to.port()).await
                    } else {
                        socket_via(l.via.as_deref(), &l.host, to.port()).await
                    }
                });
                let begin = Instant::now();
                match timeout(WAIT, new).await {
                    Ok(Ok(Ok(s))) => {
                        let copy = socket2::SockRef::from(&s).try_clone().ok();
                        *data.lock().unwrap() = copy.map(|c| (c, begin.elapsed()));
                        Ok(s)
                    }
                    Ok(Ok(r)) => r.map_err(|e| FtpError::ConnectionError(std::io::Error::other(format!("{e:#}")))),
                    _ => Err(FtpError::ConnectionError(std::io::ErrorKind::TimedOut.into())),
                }
            })
        });
        c.set_passive_nat_workaround(true);
        Ok(c)
    }

    async fn live(&mut self) -> Result<&mut AsyncRustlsFtpStream> {
        let ok = match &mut self.conn {
            // Asking first costs a round trip, which is felt when opening folders
            Some(_) if self.used.is_some_and(|t| t.elapsed() < Duration::from_secs(15)) => true,
            // Routers forget idle connections without a word, so do not wait long for the answer
            Some(c) => matches!(timeout(WAIT, c.noop()).await, Ok(Ok(_))),
            None => false,
        };
        if !ok {
            let again = self.conn.take().is_some();
            let mut tries = 0;
            while let Err(e) = self.connect().await {
                tries += 1;
                // Servers with a small limit need a moment to notice that the old connection is gone, and one of several
                // internet lines may be down
                let full = e.to_string().contains("421") && tries < 2;
                let line = !e.is::<Refused>() && tries < 3;
                if !again && !self.settled || !(full || line) {
                    return Err(e);
                }
                sleep(Duration::from_secs(if full { 3 } else { 1 })).await
            }
        }
        self.used = Some(Instant::now());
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
        let mut luck = Luck::new();
        loop {
            match self.lines_once(dir).await {
                Err(e) if e.is::<Crossed>() && luck.again().await => {
                    if luck.renew() {
                        self.conn = None
                    }
                }
                r => return r,
            }
        }
    }
    async fn lines_once(&mut self, dir: &str) -> Result<Vec<String>> {
        let mlsd = self.way.1;
        self.live().await?;
        let data = self.data.clone();
        let c = self.conn.as_mut().context(t!("not connected"))?;
        if let Err(e) = c.cwd(dir).await {
            let why = t!("Cannot open {0}: {1}", dir, said(&e));
            if matches!(e, FtpError::ConnectionError(_) | FtpError::BadResponse) {
                self.conn = None;
                bail!(Crossed(why))
            }
            bail!(why)
        }
        let r =
            timeout(WAIT * 5, start(&data, async { if mlsd { c.mlsd(None).await } else { c.list(None).await } })).await;
        let e = match r {
            Ok(Ok(l)) => return Ok(l),
            Ok(Err(e)) if crossed(&e) => {
                if !matches!(e, FtpError::UnexpectedResponse(_)) {
                    self.conn = None // the answer of the server may still be on its way
                }
                bail!(Crossed(t!("The server did not send the list of files: {0}", said(&e))))
            }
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
                // The server cannot call back through a jump host
                if w.0 == Mode::Active && self.login.via.is_some() {
                    continue;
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
    pub fn encrypted(&self) -> bool {
        self.login.tls || self.login.port == 990
    }
    pub async fn another(&self) -> Result<Self> {
        let mut f = Self {
            login: self.login.clone(),
            trust: self.trust.clone(),
            ask: self.ask.clone(),
            conn: None,
            data: Data::default(),
            way: self.way,
            settled: self.settled,
            used: None,
            implicit: self.implicit,
        };
        f.live().await?;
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
        let mut luck = Luck::new();
        loop {
            self.live().await?;
            // Take the connection out: if the transfer fails it is dropped, and the next call reconnects
            let mut c = self.conn.take().context(t!("not connected"))?;
            if offset > 0 {
                c.resume_transfer(offset as usize).await?;
            }
            let mut s = match start(&self.data, c.retr_as_stream(path)).await {
                Ok(s) => s,
                Err(e) => {
                    let why = t!("Cannot read {0}: {1}", path, said(&e));
                    self.retry(c, &e, why, &mut luck).await?;
                    continue;
                }
            };
            // Some servers first say that they will send, and then close the connection
            let moved = std::sync::atomic::AtomicU64::new(offset);
            let count = |n| {
                moved.store(n, std::sync::atomic::Ordering::Relaxed);
                (p.report)(n)
            };
            let seen = Progress { report: &count, stop: p.stop.clone(), limit: p.limit };
            let r = match pump(&mut s, out, offset, &seen).await {
                Ok(()) => s.finish().await.map_err(|e| {
                    let why = t!("The server reported a failed transfer: {0}", said(&e));
                    if crossed(&e) { Crossed(why).into() } else { anyhow!(why) }
                }),
                Err(e) => Err(broken(e)),
            };
            match r {
                Ok(()) => {
                    self.conn = Some(c);
                    return Ok(());
                }
                Err(e) if e.is::<Crossed>() && moved.into_inner() == offset && luck.again().await => {}
                Err(e) => return Err(e),
            }
        }
    }

    /// After a transfer that did not start: keeps the connection and returns if another try makes sense.
    async fn retry(&mut self, c: AsyncRustlsFtpStream, e: &FtpError, why: String, luck: &mut Luck) -> Result<()> {
        if !crossed(e) {
            return Err(anyhow!(why));
        }
        if !luck.again().await {
            return Err(Crossed(why).into());
        }
        if matches!(e, FtpError::UnexpectedResponse(_)) && !luck.renew() {
            self.conn = Some(c)
        }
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
        let mut luck = Luck::new();
        loop {
            self.live().await?;
            let mut c = self.conn.take().context(t!("not connected"))?;
            if offset > 0 {
                c.resume_transfer(offset as usize).await?;
            }
            let mut s = match start(&self.data, c.put_with_stream(path)).await {
                Ok(s) => s,
                Err(e) => {
                    let why = t!("Cannot write {0}: {1}", path, said(&e));
                    self.retry(c, &e, why, &mut luck).await?;
                    continue;
                }
            };
            // Once data has left, only the caller can start again
            pump(input, &mut s, offset, p).await.map_err(broken)?;
            s.finish().await.map_err(|e| {
                let why = t!("The server reported a failed transfer: {0}", said(&e));
                if crossed(&e) { Crossed(why).into() } else { anyhow!(why) }
            })?;
            self.conn = Some(c);
            return Ok(());
        }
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
