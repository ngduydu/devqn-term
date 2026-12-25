//! One set of file operations for this computer, SFTP and FTP. Never follows symlinks while walking folders.
use crate::ftp::Ftp;
use anyhow::{Context, Result, anyhow, bail};
use russh_sftp::{
    client::{SftpSession, fs::Metadata},
    protocol::OpenFlags,
};
use serde::Serialize;
use std::{
    path::{Component, Path, PathBuf},
    pin::Pin,
    sync::Arc,
    task::{Context as TaskContext, Poll},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt},
    sync::Mutex,
};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Serialize, Debug)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub dir: bool,
    pub link: bool,
    pub hidden: bool,
    pub size: u64,
    /// Seconds since 1970, or 0 when unknown.
    pub modified: u64,
    pub mode: Option<u32>,
}

/// Joins a remote path. Remote paths always use "/".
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

pub fn secs(t: std::io::Result<SystemTime>) -> u64 {
    t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

/// Shares one speed limit between all transfers.
#[derive(Default)]
pub struct Limiter {
    bytes_per_second: std::sync::atomic::AtomicU64,
    next: Mutex<Option<Instant>>,
}
impl Limiter {
    /// 0 means no limit.
    pub fn set(&self, bytes_per_second: u64) {
        self.bytes_per_second.store(bytes_per_second, std::sync::atomic::Ordering::Relaxed)
    }
    async fn take(&self, n: usize) {
        let rate = self.bytes_per_second.load(std::sync::atomic::Ordering::Relaxed);
        if rate == 0 {
            return;
        }
        let at = {
            let mut next = self.next.lock().await;
            let start = next.unwrap_or_else(Instant::now).max(Instant::now());
            *next = Some(start + Duration::from_secs_f64(n as f64 / rate as f64));
            start
        };
        tokio::time::sleep_until(at.into()).await
    }
}

/// Follows one transfer: reports the bytes done, stops it and slows it down.
pub struct Progress<'a> {
    pub report: &'a (dyn Fn(u64) + Send + Sync),
    pub stop: CancellationToken,
    pub limit: Option<&'a Limiter>,
}
impl Progress<'_> {
    pub fn silent() -> Self {
        Self { report: &|_| {}, stop: CancellationToken::new(), limit: None }
    }
    /// Called after `n` more bytes; `done` counts from the start of the file.
    pub async fn step(&self, n: usize, done: u64) -> Result<()> {
        if self.stop.is_cancelled() {
            bail!(t!("Stopped."))
        }
        (self.report)(done);
        if let Some(l) = self.limit {
            l.take(n).await
        }
        Ok(())
    }
}

/// A file system. Every operation works the same on all three.
#[derive(Clone)]
pub enum Fs {
    Local,
    Sftp(Arc<SftpSession>),
    Ftp(Arc<Mutex<Ftp>>),
}

#[derive(Serialize)]
pub struct Listing {
    pub path: String,
    /// Empty at the top. On Windows the list of drives is the folder "".
    pub parent: Option<String>,
    pub entries: Vec<Entry>,
}

pub struct Stat {
    pub dir: bool,
    pub size: u64,
    /// 0 when unknown.
    pub modified: u64,
    pub mode: Option<u32>,
}

fn local_path(p: &str) -> Result<PathBuf> {
    if p == "." || p == "~" {
        return dirs::home_dir().context(t!("The home folder was not found."));
    }
    let mut out = PathBuf::new();
    for c in std::path::absolute(p)?.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    Ok(out)
}
#[cfg(windows)]
fn drives() -> Vec<Entry> {
    ('A'..='Z')
        .map(|c| format!("{c}:\\"))
        .filter(|d| Path::new(d).exists())
        .map(|d| Entry {
            name: d.clone(),
            path: d,
            dir: true,
            link: false,
            hidden: false,
            size: 0,
            modified: 0,
            mode: None,
        })
        .collect()
}
fn local_entry(e: &std::fs::DirEntry) -> Option<Entry> {
    let m = e.metadata().ok()?; // does not follow links
    let name = e.file_name().into_string().ok()?;
    #[cfg(windows)]
    let (hidden, mode) = (std::os::windows::fs::MetadataExt::file_attributes(&m) & 2 != 0, None);
    #[cfg(unix)]
    let (hidden, mode) =
        (name.starts_with('.'), Some(std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o7777));
    Some(Entry {
        path: e.path().to_str()?.into(),
        name,
        dir: m.is_dir(),
        link: m.is_symlink(),
        hidden,
        size: m.len(),
        modified: secs(m.modified()),
        mode,
    })
}

impl Fs {
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local)
    }
    /// The path of `name` inside `dir`. Names from a server are cleaned before they are used on this computer.
    pub fn join(&self, dir: &str, name: &str) -> String {
        match self {
            Self::Local => Path::new(dir).join(safe_name(name)).to_string_lossy().into_owned(),
            _ => join(dir, name),
        }
    }

    pub async fn real(&self, path: &str) -> Result<String> {
        match self {
            Self::Local => Ok(local_path(path)?.to_string_lossy().into_owned()),
            Self::Sftp(s) => Ok(s.canonicalize(path).await?.into()),
            Self::Ftp(f) => f.lock().await.real(path).await,
        }
    }

    /// Opens a folder for a file panel. "." is the home folder.
    pub async fn open(&self, path: &str) -> Result<Listing> {
        #[cfg(windows)]
        if self.is_local() && path.is_empty() {
            return Ok(Listing { path: String::new(), parent: None, entries: drives() });
        }
        // Asking the server for the full path takes as long as reading a folder, so only do it when it is needed
        let plain = path.starts_with('/') && !path.split('/').any(|p| p == "." || p == "..");
        let path = match self {
            Self::Sftp(_) | Self::Ftp(_) if plain => match path.trim_end_matches('/') {
                "" => "/".into(),
                p => p.to_string(),
            },
            _ => self.real(path).await?,
        };
        let parent = if self.is_local() {
            let up = Path::new(&path).parent().map(|p| p.to_string_lossy().into_owned());
            if cfg!(windows) { up.or(Some(String::new())) } else { up }
        } else {
            let p = path.trim_end_matches('/');
            p.rfind('/').map(|i| if i == 0 { "/".into() } else { p[..i].into() })
        };
        Ok(Listing { entries: self.list(&path).await?, parent, path })
    }

    pub async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        let mut v: Vec<Entry> = match self {
            Self::Local => {
                let d = dir.to_string();
                tokio::task::spawn_blocking(move || {
                    let r = std::fs::read_dir(&d).with_context(|| t!("Cannot open {0}", d))?;
                    anyhow::Ok(r.filter_map(|e| local_entry(&e.ok()?)).collect())
                })
                .await??
            }
            Self::Sftp(s) => s
                .read_dir(dir)
                .await?
                .map(|e| {
                    let (m, t, name) = (e.metadata(), e.file_type(), String::from(e.file_name()));
                    Entry {
                        path: join(dir, &name),
                        hidden: name.starts_with('.'),
                        name,
                        dir: t.is_dir(),
                        link: t.is_symlink(),
                        size: m.len(),
                        mode: m.permissions.map(|p| p & 0o7777),
                        modified: secs(m.modified()),
                    }
                })
                .filter(|e| e.name != "." && e.name != "..")
                .collect(),
            Self::Ftp(f) => f.lock().await.list(dir).await?,
        };
        v.sort_by_key(|e| (!e.dir, e.name.to_lowercase()));
        Ok(v)
    }

    /// Follows links. `None` when there is nothing at this path.
    pub async fn stat(&self, path: &str) -> Result<Option<Stat>> {
        match self {
            Self::Local => match tokio::fs::metadata(path).await {
                Ok(m) => {
                    #[cfg(unix)]
                    let mode = Some(std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o7777);
                    #[cfg(not(unix))]
                    let mode = None;
                    Ok(Some(Stat { dir: m.is_dir(), size: m.len(), modified: secs(m.modified()), mode }))
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            },
            Self::Sftp(s) => {
                if !s.try_exists(path).await? {
                    return Ok(None);
                }
                let m = s.metadata(path).await?;
                let mode = m.permissions.map(|p| p & 0o7777);
                Ok(Some(Stat { dir: m.is_dir(), size: m.len(), modified: secs(m.modified()), mode }))
            }
            Self::Ftp(f) => {
                if let Some(size) = f.lock().await.size(path).await? {
                    return Ok(Some(Stat { dir: false, size, modified: 0, mode: None }));
                }
                let (d, n) = path.trim_end_matches('/').rsplit_once('/').unwrap_or(("", path));
                let list = self.list(if d.is_empty() { "/" } else { d }).await?;
                Ok(list.into_iter().find(|e| e.name == n).map(|e| Stat {
                    dir: e.dir,
                    size: e.size,
                    modified: e.modified,
                    mode: e.mode,
                }))
            }
        }
    }
    pub async fn exists(&self, path: &str) -> Result<bool> {
        Ok(self.stat(path).await?.is_some())
    }
    pub async fn mkdir(&self, p: &str) -> Result<()> {
        match self {
            Self::Local => Ok(tokio::fs::create_dir(p).await?),
            Self::Sftp(s) => Ok(s.create_dir(p).await?),
            Self::Ftp(f) => f.lock().await.mkdir(p).await,
        }
    }
    pub async fn rename(&self, a: &str, b: &str) -> Result<()> {
        match self {
            Self::Local => Ok(tokio::fs::rename(a, b).await?),
            Self::Sftp(s) => Ok(s.rename(a, b).await?),
            Self::Ftp(f) => f.lock().await.rename(a, b).await,
        }
    }
    pub async fn chmod(&self, p: &str, mode: u32) -> Result<()> {
        match self {
            #[cfg(unix)]
            Self::Local => Ok(tokio::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(mode)).await?),
            #[cfg(not(unix))]
            Self::Local => bail!(t!("Windows does not use these permissions.")),
            Self::Sftp(s) => Ok(s.set_metadata(p, Metadata { permissions: Some(mode), ..Metadata::empty() }).await?),
            Self::Ftp(f) => f.lock().await.chmod(p, mode).await,
        }
    }
    /// Changes the permissions of everything inside a folder, optionally of files or folders only.
    pub async fn chmod_all(&self, dir: &str, mode: u32, files: bool, dirs: bool) -> Result<()> {
        for e in self.list(dir).await? {
            if e.link {
                continue;
            }
            if e.dir {
                Box::pin(self.chmod_all(&e.path, mode, files, dirs)).await?
            }
            if if e.dir { dirs } else { files } {
                self.chmod(&e.path, mode).await.with_context(|| e.path.clone())?
            }
        }
        Ok(())
    }
    /// Best effort: some servers do not allow it.
    pub async fn set_modified(&self, p: &str, secs: u64) -> Result<()> {
        match self {
            Self::Local => {
                let (p, t) = (p.to_string(), UNIX_EPOCH + Duration::from_secs(secs));
                Ok(tokio::task::spawn_blocking(move || std::fs::File::options().write(true).open(p)?.set_modified(t))
                    .await??)
            }
            Self::Sftp(s) => {
                let t = Some(secs.try_into()?);
                Ok(s.set_metadata(p, Metadata { atime: t, mtime: t, ..Metadata::empty() }).await?)
            }
            Self::Ftp(f) => f.lock().await.set_modified(p, secs).await,
        }
    }

    /// Reads a file from `offset` into `out`.
    async fn get(
        &self,
        path: &str,
        offset: u64,
        out: &mut (dyn AsyncWrite + Unpin + Send),
        p: &Progress<'_>,
    ) -> Result<()> {
        match self {
            Self::Local => {
                let mut f = tokio::fs::File::open(path).await.with_context(|| t!("Cannot read {0}", path))?;
                f.seek(std::io::SeekFrom::Start(offset)).await?;
                pump(&mut f, out, offset, p).await
            }
            Self::Sftp(s) => {
                let mut f = s.open(path).await.with_context(|| t!("Cannot read {0}", path))?;
                if offset > 0 {
                    f.seek(std::io::SeekFrom::Start(offset)).await?;
                }
                pump(&mut f, out, offset, p).await
            }
            Self::Ftp(f) => f.lock().await.get(path, offset, out, p).await,
        }
    }

    /// Writes `input` to a file from `offset`. Offset 0 replaces the file but keeps its permissions.
    async fn put(
        &self,
        path: &str,
        offset: u64,
        input: &mut (dyn AsyncRead + Unpin + Send),
        p: &Progress<'_>,
    ) -> Result<()> {
        match self {
            Self::Local => {
                let f = tokio::fs::File::options().create(true).write(true).truncate(offset == 0).open(path).await;
                let mut f = f.with_context(|| t!("Cannot write {0}", path))?;
                if offset > 0 {
                    f.set_len(offset).await?;
                    f.seek(std::io::SeekFrom::Start(offset)).await?;
                }
                pump(input, &mut f, offset, p).await?;
                f.flush().await?;
                Ok(f.sync_all().await?)
            }
            Self::Sftp(s) => {
                let mode = OpenFlags::CREATE | OpenFlags::WRITE;
                let mode = if offset == 0 { mode | OpenFlags::TRUNCATE } else { mode };
                let mut f = s.open_with_flags(path, mode).await.with_context(|| t!("Cannot write {0}", path))?;
                if offset > 0 {
                    f.seek(std::io::SeekFrom::Start(offset)).await?;
                }
                pump(input, &mut f, offset, p).await?;
                Ok(f.shutdown().await?)
            }
            Self::Ftp(f) => f.lock().await.put(path, offset, input, p).await,
        }
    }

    pub async fn remove(&self, path: &str, is_dir: bool) -> Result<()> {
        if self.is_local() {
            // Files of this computer go to the recycle bin
            let p = PathBuf::from(path);
            return tokio::task::spawn_blocking(move || trash::delete(p))
                .await?
                .map_err(|e| anyhow!(t!("Could not move to the recycle bin: {0}", e)));
        }
        if is_dir {
            for e in self.list(path).await? {
                Box::pin(self.remove(&e.path, e.dir && !e.link)).await?
            }
        }
        match self {
            Self::Local => unreachable!(),
            Self::Sftp(s) => Ok(if is_dir { s.remove_dir(path).await? } else { s.remove_file(path).await? }),
            Self::Ftp(f) => f.lock().await.rm(path, is_dir).await,
        }
    }

    /// Deletes one file or one empty folder, on this computer too without the recycle bin.
    pub async fn remove_now(&self, path: &str, is_dir: bool) -> Result<()> {
        match self {
            Self::Local if is_dir => Ok(tokio::fs::remove_dir(path).await?),
            Self::Local => Ok(tokio::fs::remove_file(path).await?),
            Self::Sftp(s) => Ok(if is_dir { s.remove_dir(path).await? } else { s.remove_file(path).await? }),
            Self::Ftp(f) => f.lock().await.rm(path, is_dir).await,
        }
    }

    /// The whole file. Fails if it is larger than `limit`.
    pub async fn read_bytes(&self, path: &str, limit: u64) -> Result<Vec<u8>> {
        let mut tries = 0;
        loop {
            let mut out = Limited(vec![], limit as usize);
            match self.get(path, 0, &mut out, &Progress::silent()).await {
                Err(e) if e.is::<crate::ftp::Crossed>() && tries < 12 => tries += 1,
                r => return r.map(|_| out.0),
            }
        }
    }
    pub async fn read_text(&self, path: &str) -> Result<String> {
        let mut out = Limited(vec![], EDIT_LIMIT);
        self.get(path, 0, &mut out, &Progress::silent()).await.map_err(|e| {
            if out.0.len() > EDIT_LIMIT {
                anyhow!(t!("This file is larger than 2 MB. Download it to open it."))
            } else {
                e
            }
        })?;
        String::from_utf8(out.0).ok().context(t!("This is not a UTF-8 text file. Download it to open it."))
    }
    pub async fn write_text(&self, path: &str, text: &str) -> Result<()> {
        self.write_bytes(path, text.as_bytes()).await
    }
    /// Replaces a file, or creates it.
    pub async fn write_bytes(&self, path: &str, bytes: &[u8]) -> Result<()> {
        let mut tries = 0;
        loop {
            match self.put(path, 0, &mut &*bytes, &Progress::silent()).await {
                Err(e) if e.is::<crate::ftp::Crossed>() && tries < 12 => tries += 1,
                r => return r,
            }
        }
    }
}

/// Copies until the end of `input`, counting from `done`.
pub async fn pump(
    input: &mut (dyn AsyncRead + Unpin + Send),
    out: &mut (dyn AsyncWrite + Unpin + Send),
    mut done: u64,
    p: &Progress<'_>,
) -> Result<()> {
    let mut buf = vec![0; 256 * 1024];
    loop {
        let n = input.read(&mut buf).await?;
        if n == 0 {
            return Ok(());
        }
        out.write_all(&buf[..n]).await?;
        done += n as u64;
        p.step(n, done).await?;
    }
}

/// Copies one file between any two file systems, also from one server straight to another.
pub async fn copy(from: &Fs, source: &str, to: &Fs, target: &str, offset: u64, p: &Progress<'_>) -> Result<()> {
    let work = async {
        let quiet = Progress::silent();
        // The bytes are counted on the server side: this computer is always faster than the network
        let (counted, plain) = if to.is_local() { (p, &quiet) } else { (&quiet, p) };
        let (mut a, mut b) = tokio::io::duplex(512 * 1024);
        let read = async {
            let r = from.get(source, offset, &mut a, counted).await;
            if r.is_ok() {
                a.shutdown().await?;
            }
            // Dropping the pipe without a clean end would look like a complete file, so the error is returned below
            drop(a);
            r
        };
        let write = async {
            let r = to.put(target, offset, &mut b, plain).await;
            drop(b);
            r
        };
        let (r, w) = tokio::join!(read, write);
        // When writing fails, reading only sees a closed pipe
        w.and(r)
    };
    tokio::select! { r = work => r, _ = p.stop.cancelled() => bail!(t!("Stopped.")) }
}

/// Everything below `dir` whose name matches. `*` and `?` are wildcards; without them any part of the name matches.
pub async fn find(
    fs: &Fs,
    dir: &str,
    pattern: &str,
    stop: &CancellationToken,
    found: impl Fn(Vec<Entry>),
) -> Result<()> {
    let pattern = pattern.to_lowercase();
    let pattern = if pattern.contains(['*', '?']) { pattern } else { format!("*{pattern}*") };
    let (mut todo, mut count) = (std::collections::VecDeque::from([dir.to_string()]), 0);
    while let Some(d) = todo.pop_front() {
        // Folders without permission are skipped
        let list = tokio::select! { r = fs.list(&d) => r.unwrap_or_default(), _ = stop.cancelled() => return Ok(()) };
        todo.extend(list.iter().filter(|e| e.dir && !e.link).map(|e| e.path.clone()));
        let hits: Vec<Entry> = list.into_iter().filter(|e| wild(&pattern, &e.name.to_lowercase())).collect();
        count += hits.len();
        if !hits.is_empty() {
            found(hits)
        }
        if count > 5000 {
            break;
        }
    }
    Ok(())
}
fn wild(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < n.len() {
        if i < p.len() && (p[i] == '?' || p[i] == n[j]) && p[i] != '*' {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((s, k)) = star {
            star = Some((s, k + 1));
            i = s + 1;
            j = k + 1;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

const EDIT_LIMIT: usize = 2 * 1024 * 1024;
/// A buffer that fails once a file is too large.
struct Limited(Vec<u8>, usize);
impl AsyncWrite for Limited {
    fn poll_write(mut self: Pin<&mut Self>, _: &mut TaskContext<'_>, b: &[u8]) -> Poll<std::io::Result<usize>> {
        self.0.extend_from_slice(b);
        Poll::Ready(if self.0.len() > self.1 { Err(std::io::ErrorKind::FileTooLarge.into()) } else { Ok(b.len()) })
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

#[test]
fn wildcards() {
    for (p, n, ok) in [
        ("*.log", "a.log", true),
        ("*.log", "a.logs", false),
        ("a?c", "abc", true),
        ("*a*b*", "xxaxxb", true),
        ("a*", "ba", false),
        ("*", "", true),
    ] {
        assert_eq!(wild(p, n), ok, "{p} {n}")
    }
}
#[tokio::test]
async fn local_paths() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("sub")).unwrap();
    std::fs::write(d.path().join("sub/a.txt"), "x").unwrap();
    let sub = d.path().join("sub").to_string_lossy().into_owned();
    let l = Fs::Local.open(&format!("{sub}/x/..")).await.unwrap();
    assert_eq!((l.path.as_str(), l.parent.as_deref(), l.entries.len()), (sub.as_str(), d.path().to_str(), 1));
    assert!(Fs::Local.stat(&Fs::Local.join(&sub, "../a.txt")).await.unwrap().is_none());
}
