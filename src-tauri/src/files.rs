//! Browses and transfers files over SFTP and FTP. Never follows symlinks while walking folders.
use crate::ftp::Ftp;
use anyhow::{Context, Result, anyhow, bail};
use russh_sftp::{
    client::{SftpSession, fs::Metadata},
    protocol::OpenFlags,
};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    task::{Context as TaskContext, Poll},
    time::{Duration, Instant, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::Mutex,
};
use tokio_util::sync::CancellationToken;

#[derive(Serialize, Debug)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub dir: bool,
    pub link: bool,
    pub size: u64,
    pub modified: u64,
    pub mode: Option<u32>,
}

pub fn join(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

/// Names sent by a server are untrusted: turns them into valid file names on every OS that cannot escape the target folder.
pub fn safe_name(remote: &str) -> String {
    let s: String = remote.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let s = s.trim_end_matches(['.', ' ']);
    if s.is_empty() {
        return "_".into();
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let numbered = stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.ends_with(|c: char| ('1'..='9').contains(&c));
    if numbered || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) { format!("_{s}") } else { s.into() }
}

/// Reports progress at most 10 times a second.
pub struct Progress<'a> {
    pub report: &'a (dyn Fn(&str, u64, u64) + Send + Sync),
    pub stop: CancellationToken,
    last: Instant,
}
impl<'a> Progress<'a> {
    pub fn new(report: &'a (dyn Fn(&str, u64, u64) + Send + Sync), stop: CancellationToken) -> Self {
        Self { report, stop, last: Instant::now() - Duration::from_secs(1) }
    }
    fn silent() -> Self {
        Self { report: &|_, _, _| {}, stop: CancellationToken::new(), last: Instant::now() }
    }
    pub fn step(&mut self, name: &str, done: u64, total: u64) -> Result<()> {
        if self.stop.is_cancelled() {
            bail!(t!("Stopped."))
        }
        if done == total || self.last.elapsed() > Duration::from_millis(100) {
            self.last = Instant::now();
            (self.report)(name, done, total)
        }
        Ok(())
    }
}

/// A remote file system: SFTP and FTP share every operation below.
#[derive(Clone)]
pub enum Fs {
    Sftp(Arc<SftpSession>),
    Ftp(Arc<Mutex<Ftp>>),
}

impl Fs {
    pub async fn real(&self, path: &str) -> Result<String> {
        match self {
            Self::Sftp(s) => Ok(s.canonicalize(path).await?),
            Self::Ftp(f) => f.lock().await.real(path).await,
        }
    }

    pub async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        let s = match self {
            Self::Sftp(s) => s,
            Self::Ftp(f) => return f.lock().await.list(dir).await,
        };
        let mut v: Vec<Entry> = s
            .read_dir(dir)
            .await?
            .map(|e| {
                let (m, t, name) = (e.metadata(), e.file_type(), e.file_name());
                Entry {
                    path: join(dir, &name),
                    name,
                    dir: t.is_dir(),
                    link: t.is_symlink(),
                    size: m.len(),
                    mode: m.permissions.map(|p| p & 0o7777),
                    modified: m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_secs()),
                }
            })
            .filter(|e| e.name != "." && e.name != "..")
            .collect();
        v.sort_by_key(|e| (!e.dir, e.name.to_lowercase()));
        Ok(v)
    }

    pub async fn exists(&self, path: &str) -> Result<bool> {
        match self {
            Self::Sftp(s) => Ok(s.try_exists(path).await?),
            Self::Ftp(_) => {
                let (d, n) = path.rsplit_once('/').unwrap_or(("", path));
                Ok(self.list(if d.is_empty() { "/" } else { d }).await?.iter().any(|e| e.name == n))
            }
        }
    }
    pub async fn mkdir(&self, p: &str) -> Result<()> {
        match self {
            Self::Sftp(s) => Ok(s.create_dir(p).await?),
            Self::Ftp(f) => f.lock().await.mkdir(p).await,
        }
    }
    pub async fn rename(&self, a: &str, b: &str) -> Result<()> {
        match self {
            Self::Sftp(s) => Ok(s.rename(a, b).await?),
            Self::Ftp(f) => f.lock().await.rename(a, b).await,
        }
    }
    pub async fn chmod(&self, p: &str, mode: u32) -> Result<()> {
        match self {
            Self::Sftp(s) => Ok(s.set_metadata(p, Metadata { permissions: Some(mode), ..Metadata::empty() }).await?),
            Self::Ftp(f) => f.lock().await.chmod(p, mode).await,
        }
    }

    async fn get(
        &self,
        remote: &str,
        out: &mut (dyn AsyncWrite + Unpin + Send),
        name: &str,
        p: &mut Progress<'_>,
    ) -> Result<()> {
        let s = match self {
            Self::Sftp(s) => s,
            Self::Ftp(f) => return f.lock().await.get(remote, out, name, p).await,
        };
        let mut f = s.open(remote).await.with_context(|| t!("Cannot read {0}", remote))?;
        let total = f.metadata().await?.len();
        let (mut buf, mut done) = (vec![0; 256 * 1024], 0u64);
        loop {
            let n = f.read(&mut buf).await?;
            if n == 0 {
                return Ok(());
            }
            out.write_all(&buf[..n]).await?;
            done += n as u64;
            p.step(name, done, total.max(done))?;
        }
    }

    async fn put(
        &self,
        target: &str,
        input: &mut (dyn AsyncRead + Unpin + Send),
        total: u64,
        name: &str,
        p: &mut Progress<'_>,
    ) -> Result<()> {
        let s = match self {
            Self::Sftp(s) => s,
            Self::Ftp(f) => return f.lock().await.put(target, input, total, name, p).await,
        };
        // TRUNCATE keeps the permissions of an existing file
        let mut out = s
            .open_with_flags(target, OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE)
            .await
            .with_context(|| t!("Cannot write {0}", target))?;
        let (mut buf, mut done) = (vec![0; 256 * 1024], 0u64);
        loop {
            let n = input.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).await?;
            done += n as u64;
            p.step(name, done, total.max(done))?;
        }
        Ok(out.shutdown().await?)
    }

    pub async fn download(&self, remote: &str, is_dir: bool, local: &Path, p: &mut Progress<'_>) -> Result<()> {
        if is_dir {
            tokio::fs::create_dir_all(local).await?;
            for e in self.list(remote).await? {
                if !e.link {
                    Box::pin(self.download(&e.path, e.dir, &local.join(safe_name(&e.name)), p)).await?
                }
            }
            return Ok(());
        }
        let name = local.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut part = local.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        let r = async {
            let mut out = tokio::fs::File::create(&part).await?;
            self.get(remote, &mut out, &name, p).await?;
            out.sync_all().await?;
            drop(out);
            Ok(tokio::fs::rename(&part, local).await?)
        }
        .await;
        if r.is_err() {
            let _ = tokio::fs::remove_file(&part).await;
        }
        r
    }

    pub async fn upload(&self, local: &Path, dir: &str, p: &mut Progress<'_>) -> Result<()> {
        let name = local.file_name().context(t!("Invalid path"))?.to_string_lossy().into_owned();
        let target = join(dir, &name);
        if local.is_dir() {
            if !self.exists(&target).await? {
                self.mkdir(&target).await?
            }
            let mut d = tokio::fs::read_dir(local).await?;
            while let Some(e) = d.next_entry().await? {
                if !e.file_type().await?.is_symlink() {
                    Box::pin(self.upload(&e.path(), &target, p)).await?
                }
            }
            return Ok(());
        }
        let mut f = tokio::fs::File::open(local).await?;
        let total = f.metadata().await?.len();
        self.put(&target, &mut f, total, &name, p).await
    }

    pub async fn remove(&self, path: &str, is_dir: bool) -> Result<()> {
        if is_dir {
            for e in self.list(path).await? {
                Box::pin(self.remove(&e.path, e.dir && !e.link)).await?
            }
        }
        match self {
            Self::Sftp(s) => Ok(if is_dir { s.remove_dir(path).await? } else { s.remove_file(path).await? }),
            Self::Ftp(f) => f.lock().await.rm(path, is_dir).await,
        }
    }

    pub async fn read_text(&self, path: &str) -> Result<String> {
        let mut out = Limited(vec![]);
        self.get(path, &mut out, "", &mut Progress::silent()).await.map_err(|e| {
            if out.0.len() > EDIT_LIMIT {
                anyhow!(t!("This file is larger than 2 MB. Download it to open it."))
            } else {
                e
            }
        })?;
        String::from_utf8(out.0).ok().context(t!("This is not a UTF-8 text file. Download it to open it."))
    }
    pub async fn write_text(&self, path: &str, text: &str) -> Result<()> {
        self.put(path, &mut text.as_bytes(), text.len() as u64, "", &mut Progress::silent()).await
    }
}

const EDIT_LIMIT: usize = 2 * 1024 * 1024;
/// A buffer that fails once a file is too large for the built-in editor.
struct Limited(Vec<u8>);
impl AsyncWrite for Limited {
    fn poll_write(mut self: Pin<&mut Self>, _: &mut TaskContext<'_>, b: &[u8]) -> Poll<std::io::Result<usize>> {
        self.0.extend_from_slice(b);
        Poll::Ready(if self.0.len() > EDIT_LIMIT { Err(std::io::ErrorKind::FileTooLarge.into()) } else { Ok(b.len()) })
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

#[test]
fn names_cannot_escape_folder() {
    for (a, b) in [
        ("..", "_"),
        ("..\\..\\evil.exe", ".._.._evil.exe"),
        ("nul.txt", "_nul.txt"),
        ("com1", "_com1"),
        ("ổ cứng.log", "ổ cứng.log"),
        ("a/b", "a_b"),
    ] {
        assert_eq!(safe_name(a), b)
    }
}
