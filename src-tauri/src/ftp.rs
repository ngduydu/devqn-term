//! FTP and FTPS. A connection does one thing at a time, so it is reopened after a failed transfer.
use crate::{
    ask::AskFn,
    files::{Entry, Progress, join},
    trust::TrustStore,
};
use anyhow::{Context, Result, anyhow, bail};
use std::{str::FromStr, sync::Arc, time::UNIX_EPOCH};
use suppaftp::{
    list::{File, ListParser},
    tokio::{AsyncRustlsConnector, AsyncRustlsFtpStream},
    types::FileType,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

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
    mlsd: bool,
}

/// A path with a line break could inject another FTP command.
fn safe(p: &str) -> Result<&str> {
    if p.contains(['\r', '\n', '\0']) {
        bail!(t!("The file name contains invalid characters"))
    }
    Ok(p)
}

impl Ftp {
    pub async fn open(login: Login, trust: Arc<TrustStore>, ask: AskFn) -> Result<Self> {
        let mut f = Self { login, trust, ask, conn: None, mlsd: true };
        f.connect().await?;
        Ok(f)
    }

    async fn connect(&mut self) -> Result<()> {
        let l = self.login.clone();
        let tcp = crate::ssh::dial(&l.host, l.port).await?;
        let mut c = AsyncRustlsFtpStream::connect_with_stream(tcp)
            .await
            .map_err(|e| anyhow!(t!("The FTP server did not answer: {0}", e)))?;
        if l.tls {
            let (trust, ask, who) = (self.trust.clone(), self.ask.clone(), format!("ftp {}:{}", l.host, l.port));
            let cb: ironrdp_tls::CertificateValidationCallback =
                Arc::new(move |cert, _, why| crate::rdp::verify(&trust, &ask, &who, cert, why));
            let cfg = ironrdp_tls::rustls_client_config(ironrdp_tls::CertificateValidation::Strict, &l.host, Some(cb))?;
            let host = l.host.clone();
            // The TLS handshake may stop to ask the user, so it runs on its own thread
            c = tokio::task::spawn_blocking(move || {
                tokio::runtime::Handle::current().block_on(
                    c.into_secure(AsyncRustlsConnector::from(tokio_rustls::TlsConnector::from(Arc::new(cfg))), &host),
                )
            })
            .await?
            .map_err(|e| anyhow!(t!("Could not start TLS: {0}", e)))?;
        }
        c.login(&l.user, &l.password)
            .await
            .map_err(|_| anyhow!(t!("FTP sign-in refused: wrong user name or password.")))?;
        c.transfer_type(FileType::Binary).await?;
        self.conn = Some(c);
        Ok(())
    }

    async fn live(&mut self) -> Result<&mut AsyncRustlsFtpStream> {
        let ok = match &mut self.conn {
            Some(c) => c.noop().await.is_ok(),
            None => false,
        };
        if !ok {
            self.conn = None;
            self.connect().await?
        }
        self.conn.as_mut().context(t!("not connected"))
    }

    pub async fn real(&mut self, path: &str) -> Result<String> {
        let c = self.live().await?;
        if path != "." {
            c.cwd(safe(path)?).await.map_err(|e| anyhow!(t!("Cannot open {0}: {1}", path, e)))?
        }
        Ok(c.pwd().await?)
    }

    pub async fn list(&mut self, dir: &str) -> Result<Vec<Entry>> {
        safe(dir)?;
        let mlsd = self.mlsd;
        let c = self.live().await?;
        c.cwd(dir).await.map_err(|e| anyhow!(t!("Cannot open {0}: {1}", dir, e)))?;
        let lines = if mlsd {
            match c.mlsd(None).await {
                Ok(l) => l,
                Err(_) => {
                    self.mlsd = false;
                    self.live().await?.cwd(dir).await?;
                    self.live().await?.list(None).await?
                }
            }
        } else {
            c.list(None).await?
        };
        let parsed = lines
            .iter()
            .filter_map(|l| if self.mlsd { ListParser::parse_mlsd(l).ok() } else { File::from_str(l).ok() });
        let mut v: Vec<Entry> = parsed
            .filter(|f| !matches!(f.name(), "." | "..") && !f.name().contains('/'))
            .map(|f| Entry {
                name: f.name().into(),
                path: join(dir, f.name()),
                dir: f.is_directory(),
                link: f.is_symlink(),
                size: f.size() as u64,
                mode: None,
                modified: f.modified().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            })
            .collect();
        v.sort_by_key(|e| (!e.dir, e.name.to_lowercase()));
        Ok(v)
    }

    pub async fn get(
        &mut self,
        path: &str,
        out: &mut (dyn AsyncWrite + Unpin + Send),
        name: &str,
        p: &mut Progress<'_>,
    ) -> Result<()> {
        safe(path)?;
        let c = self.live().await?;
        let total = c.size(path).await.unwrap_or(0) as u64;
        // Take the connection out: if the transfer fails it is dropped, and the next call reconnects
        let mut c = self.conn.take().context(t!("not connected"))?;
        let mut s = c.retr_as_stream(path).await.map_err(|e| anyhow!(t!("Cannot read {0}: {1}", path, e)))?;
        let (mut b, mut done) = (vec![0; 128 * 1024], 0);
        loop {
            let n = s.read(&mut b).await?;
            if n == 0 {
                break;
            }
            out.write_all(&b[..n]).await?;
            done += n as u64;
            p.step(name, done, total.max(done))?;
        }
        s.finish().await.map_err(|e| anyhow!(t!("The server reported a failed transfer: {0}", e)))?;
        self.conn = Some(c);
        Ok(())
    }

    pub async fn put(
        &mut self,
        path: &str,
        input: &mut (dyn AsyncRead + Unpin + Send),
        total: u64,
        name: &str,
        p: &mut Progress<'_>,
    ) -> Result<()> {
        safe(path)?;
        self.live().await?;
        let mut c = self.conn.take().context(t!("not connected"))?;
        let mut s = c.put_with_stream(path).await.map_err(|e| anyhow!(t!("Cannot write {0}: {1}", path, e)))?;
        let (mut b, mut done) = (vec![0; 128 * 1024], 0);
        loop {
            let n = input.read(&mut b).await?;
            if n == 0 {
                break;
            }
            s.write_all(&b[..n]).await?;
            done += n as u64;
            p.step(name, done, total.max(done))?;
        }
        s.finish().await.map_err(|e| anyhow!(t!("The server reported a failed transfer: {0}", e)))?;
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
