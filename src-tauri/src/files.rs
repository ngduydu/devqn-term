//! Duyệt và truyền file qua SFTP. Không đi theo symlink khi duyệt thư mục.
use std::{path::{Path, PathBuf}, time::{Duration, Instant, UNIX_EPOCH}};
use anyhow::{Context, Result, bail};
use russh_sftp::{client::SftpSession, protocol::OpenFlags};
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

#[derive(Serialize, Debug)]
pub struct Entry { pub name: String, pub path: String, pub dir: bool, pub link: bool, pub size: u64, pub modified: u64 }

pub fn join(dir: &str, name: &str) -> String { format!("{}/{name}", dir.trim_end_matches('/')) }

/// Tên do server gửi không đáng tin: đổi thành tên file hợp lệ trên mọi hệ điều hành, không thoát khỏi thư mục đích.
pub fn safe_name(remote: &str) -> String {
    let s: String = remote.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let s = s.trim_end_matches(['.', ' ']);
    if s.is_empty() { return "_".into() }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let numbered = stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| ('1'..='9').contains(&c));
    if numbered || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) { format!("_{s}") } else { s.into() }
}

pub async fn list(s: &SftpSession, dir: &str) -> Result<Vec<Entry>> {
    let mut v: Vec<Entry> = s.read_dir(dir).await?.map(|e| {
        let (m, t, name) = (e.metadata(), e.file_type(), e.file_name());
        Entry { path: join(dir, &name), name, dir: t.is_dir(), link: t.is_symlink(), size: m.len(),
            modified: m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()) }
    }).filter(|e| e.name != "." && e.name != "..").collect();
    v.sort_by_key(|e| (!e.dir, e.name.to_lowercase()));
    Ok(v)
}

/// Báo tiến độ tối đa 10 lần mỗi giây.
pub struct Progress<'a> { pub report: &'a (dyn Fn(&str, u64, u64) + Send + Sync), pub stop: CancellationToken, last: Instant }
impl<'a> Progress<'a> {
    pub fn new(report: &'a (dyn Fn(&str, u64, u64) + Send + Sync), stop: CancellationToken) -> Self { Self { report, stop, last: Instant::now() - Duration::from_secs(1) } }
    fn step(&mut self, name: &str, done: u64, total: u64) -> Result<()> {
        if self.stop.is_cancelled() { bail!("Đã dừng.") }
        if done == total || self.last.elapsed() > Duration::from_millis(100) { self.last = Instant::now(); (self.report)(name, done, total) }
        Ok(())
    }
}

pub async fn download(s: &SftpSession, remote: &str, is_dir: bool, local: &Path, p: &mut Progress<'_>) -> Result<()> {
    if is_dir {
        tokio::fs::create_dir_all(local).await?;
        for e in list(s, remote).await? {
            if !e.link { Box::pin(download(s, &e.path, e.dir, &local.join(safe_name(&e.name)), p)).await? }
        }
        return Ok(());
    }
    let name = local.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut part = local.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let r = async {
        let mut f = s.open(remote).await.with_context(|| format!("Không đọc được {remote}"))?;
        let total = f.metadata().await?.len();
        let mut out = tokio::fs::File::create(&part).await?;
        let (mut buf, mut done) = (vec![0; 256 * 1024], 0u64);
        loop {
            let n = f.read(&mut buf).await?;
            if n == 0 { break }
            out.write_all(&buf[..n]).await?;
            done += n as u64;
            p.step(&name, done, total.max(done))?;
        }
        out.sync_all().await?;
        drop(out);
        tokio::fs::rename(&part, local).await?;
        Ok(())
    }.await;
    if r.is_err() { let _ = tokio::fs::remove_file(&part).await; }
    r
}

pub async fn upload(s: &SftpSession, local: &Path, dir: &str, p: &mut Progress<'_>) -> Result<()> {
    let name = local.file_name().context("Đường dẫn không hợp lệ")?.to_string_lossy().into_owned();
    let target = join(dir, &name);
    if local.is_dir() {
        if !s.try_exists(&target).await? { s.create_dir(&target).await? }
        let mut d = tokio::fs::read_dir(local).await?;
        while let Some(e) = d.next_entry().await? {
            if !e.file_type().await?.is_symlink() { Box::pin(upload(s, &e.path(), &target, p)).await? }
        }
        return Ok(());
    }
    let mut f = tokio::fs::File::open(local).await?;
    let total = f.metadata().await?.len();
    let mut out = s.open_with_flags(&target, OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE).await.with_context(|| format!("Không ghi được {target}"))?;
    let (mut buf, mut done) = (vec![0; 256 * 1024], 0u64);
    loop {
        let n = f.read(&mut buf).await?;
        if n == 0 { break }
        out.write_all(&buf[..n]).await?;
        done += n as u64;
        p.step(&name, done, total.max(done))?;
    }
    out.shutdown().await?;
    Ok(())
}

pub async fn remove(s: &SftpSession, path: &str, is_dir: bool) -> Result<()> {
    if !is_dir { return Ok(s.remove_file(path).await?) }
    for e in list(s, path).await? { Box::pin(remove(s, &e.path, e.dir && !e.link)).await? }
    Ok(s.remove_dir(path).await?)
}

const EDIT_LIMIT: u64 = 2 * 1024 * 1024;

pub async fn read_text(s: &SftpSession, path: &str) -> Result<String> {
    if s.metadata(path).await?.len() > EDIT_LIMIT { bail!("File trên 2 MB, hãy tải xuống rồi mở.") }
    let mut b = vec![];
    s.open(path).await?.take(EDIT_LIMIT + 1).read_to_end(&mut b).await?;
    String::from_utf8(b).ok().context("Đây không phải file văn bản UTF-8, hãy tải xuống rồi mở.")
}

/// Ghi đè nội dung, giữ nguyên quyền của file trên server.
pub async fn write_text(s: &SftpSession, path: &str, text: &str) -> Result<()> {
    let mut f = s.open_with_flags(path, OpenFlags::TRUNCATE | OpenFlags::WRITE).await?;
    f.write_all(text.as_bytes()).await?;
    f.shutdown().await?;
    Ok(())
}

#[test]
fn names_cannot_escape_folder() {
    for (a, b) in [("..", "_"), ("..\\..\\evil.exe", ".._.._evil.exe"), ("nul.txt", "_nul.txt"), ("com1", "_com1"), ("ổ cứng.log", "ổ cứng.log"), ("a/b", "a_b")] { assert_eq!(safe_name(a), b) }
}
