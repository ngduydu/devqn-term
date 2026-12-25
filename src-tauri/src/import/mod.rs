//! Reads session lists from other programs. Passwords are never read, only names, addresses and users.
mod ini;
mod ssh_config;
mod tables;
#[cfg(test)]
mod tests;
mod xml;

use crate::store::{Kind, Node};
use anyhow::{Result, bail};
use serde::Serialize;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Collects sessions into a folder tree.
#[derive(Default)]
pub struct Imported {
    pub nodes: Vec<Node>,
    pub count: usize,
    pub skipped: usize,
}

impl Imported {
    /// Adds a session, or counts it as skipped if the kind is unknown or the address is empty.
    fn add<'a>(
        &mut self,
        folder: impl IntoIterator<Item = &'a str>,
        kind: Option<Kind>,
        name: &str,
        host: &str,
        port: u16,
        user: &str,
    ) -> Option<&mut Node> {
        let (host, name) = (host.trim(), name.trim());
        let Some(kind) = kind.filter(|_| !host.is_empty()) else {
            self.skipped += 1;
            return None;
        };
        let mut list = &mut self.nodes;
        for part in folder.into_iter().map(str::trim).filter(|p| !p.is_empty()) {
            let i = list.iter().position(|n| n.kind == Kind::Folder && n.name == part).unwrap_or_else(|| {
                list.push(Node::folder(part));
                list.len() - 1
            });
            list = &mut list[i].children;
        }
        list.push(Node::new(
            kind,
            if name.is_empty() { host } else { name },
            host,
            if port == 0 { kind.port() } else { port },
            user.trim(),
        ));
        self.count += 1;
        list.last_mut()
    }
}

fn kind_of(name: &str) -> Option<Kind> {
    Some(match name.trim().to_ascii_lowercase().as_str() {
        "ssh" | "ssh1" | "ssh2" | "1" => Kind::Ssh,
        "sftp" => Kind::Sftp,
        "rdp" => Kind::Rdp,
        "vnc" => Kind::Vnc,
        "telnet" => Kind::Telnet,
        "ftp" => Kind::Ftp,
        _ => return None,
    })
}

fn port(text: &str) -> u16 {
    text.trim().parse().unwrap_or(0)
}

/// "host:port", "[ipv6]:port" or just "host".
fn split_host(text: &str) -> (&str, u16) {
    let t = text.trim();
    if let Some((h, p)) = t.strip_prefix('[').and_then(|r| r.split_once(']')) {
        return (h, port(p.trim_start_matches(':')));
    }
    match t.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') && p.parse::<u16>().is_ok() => (h, port(p)),
        _ => (t, 0),
    }
}

/// %20 style escapes used by PuTTY and WinSCP.
fn unescape(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(c) => {
                out.push(c);
                i += 3
            }
            None => {
                out.push(b[i]);
                i += 1
            }
        }
    }
    decode(&out).trim_start_matches('\u{feff}').into()
}

/// UTF-16 with a byte order mark, UTF-8, or Latin-1 as a last resort.
fn decode(b: &[u8]) -> String {
    let wide = |f: fn([u8; 2]) -> u16| {
        String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>())
    };
    if b.starts_with(&[0xFF, 0xFE]) {
        return wide(u16::from_le_bytes);
    }
    if b.starts_with(&[0xFE, 0xFF]) {
        return wide(u16::from_be_bytes);
    }
    match std::str::from_utf8(b) {
        Ok(s) => s.trim_start_matches('\u{feff}').into(),
        Err(_) => b.iter().map(|&c| c as char).collect(),
    }
}

/// Reads a file, a folder of session files, or "putty:", "winscp:" for the Windows registry.
pub fn load(source: &str) -> Result<Imported> {
    let mut out = Imported::default();
    match source {
        "putty:" => {
            registry(
                &mut out,
                &[r"Software\SimonTatham\PuTTY\Sessions", r"Software\9bis.com\KiTTY\Sessions"],
                ini::putty,
            );
            return Ok(out);
        }
        "winscp:" => {
            registry(&mut out, &[r"Software\Martin Prikryl\WinSCP 2\Sessions"], ini::winscp);
            return Ok(out);
        }
        _ => {}
    }
    let p = Path::new(source);
    if p.is_dir() {
        walk(p, &mut vec![], &mut out)?
    } else {
        file(p, &[], &mut out)?
    }
    Ok(out)
}

/// Xshell, Remmina and PuTTY on Linux keep one file per session.
fn walk(dir: &Path, folder: &mut Vec<String>, out: &mut Imported) -> Result<()> {
    if folder.len() > 12 {
        return Ok(());
    }
    let mut list: Vec<_> = fs::read_dir(dir)?.flatten().collect();
    list.sort_by_key(|e| e.file_name());
    for e in list {
        let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
        if e.file_type()?.is_dir() {
            folder.push(name);
            walk(&p, folder, out)?;
            folder.pop();
        } else if ["xsh", "remmina", "rdp"].iter().any(|x| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(x)))
            || dir.ends_with(".putty/sessions")
        {
            let f: Vec<&str> = folder.iter().map(String::as_str).collect();
            if file(&p, &f, out).is_err() {
                out.skipped += 1
            }
        }
    }
    Ok(())
}

fn file(p: &Path, folder: &[&str], out: &mut Imported) -> Result<()> {
    if fs::metadata(p)?.len() > 50 * 1024 * 1024 {
        bail!(t!("This file is too large to be a session list."))
    }
    let text = decode(&fs::read(p)?);
    let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = p.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    match ext.as_str() {
        "xsh" => ini::xshell(&text, folder, &name, out),
        "remmina" => ini::remmina(&text, folder, &name, out),
        "rdp" => ini::rdp(&text, folder, &name, out),
        "csv" => tables::csv(&text, out)?,
        "reg" => ini::reg(&text, out),
        "json" => tables::json(&text, out)?,
        "xml" | "rdg" => xml::read(&text, out)?,
        "ini" | "mxtsessions" if text.contains("[Bookmarks") => ini::moba(&text, out),
        "ini" if text.contains("[Sessions\\") => ini::winscp_file(&text, out),
        _ if text.contains("HostName=") && text.contains("Protocol=") => {
            let v = ini::pairs(&text).map(|(k, v)| (k.into(), v.into())).collect();
            ini::putty(&unescape(&p.file_name().unwrap_or_default().to_string_lossy()), &v, out)
        }
        _ if ssh_config::looks_like(&text) => ssh_config::read(&text, out),
        _ => bail!(t!("This file format is not supported.")),
    }
    Ok(())
}

type Values = HashMap<String, String>;

#[cfg(windows)]
fn registry(out: &mut Imported, paths: &[&str], read: fn(&str, &Values, &mut Imported)) {
    use windows_registry::CURRENT_USER;
    for path in paths {
        let Ok(root) = CURRENT_USER.open(path) else { continue };
        for name in root.keys().into_iter().flatten() {
            let Ok(k) = root.open(&name) else { continue };
            let v = ["HostName", "Protocol", "UserName", "PublicKeyFile"]
                .into_iter()
                .filter_map(|n| Some((n.to_string(), k.get_string(n).ok()?)))
                .chain(
                    ["PortNumber", "FSProtocol", "Ftps"]
                        .into_iter()
                        .filter_map(|n| Some((n.to_string(), k.get_u32(n).ok()?.to_string()))),
                )
                .collect();
            read(&unescape(&name), &v, out);
        }
    }
}
#[cfg(not(windows))]
fn registry(_: &mut Imported, _: &[&str], _: fn(&str, &Values, &mut Imported)) {}

#[derive(Serialize)]
pub struct Source {
    pub app: &'static str,
    pub source: String,
    /** Unix seconds, 0 if unknown. */
    pub modified: u64,
    pub sessions: usize,
}

/// Looks in the usual places. A portable MobaXterm may still write to %APPDATA%, so both are listed, newest first.
pub fn scan() -> Vec<Source> {
    let join = |d: Option<PathBuf>, p: &str| d.map(|d| d.join(p));
    let (config, docs, home, local) =
        (dirs::config_dir(), dirs::document_dir(), dirs::home_dir(), dirs::data_local_dir());
    let places = [
        ("MobaXterm", join(config.clone(), "MobaXterm/MobaXterm.ini")),
        ("MobaXterm", join(docs.clone(), "MobaXterm/MobaXterm.ini")),
        ("mRemoteNG", join(config.clone(), "mRemoteNG/confCons.xml")),
        ("FileZilla", join(config.clone(), "FileZilla/sitemanager.xml")),
        ("FileZilla", join(config.clone(), "filezilla/sitemanager.xml")),
        ("WinSCP", join(config.clone(), "WinSCP.ini")),
        ("OpenSSH", join(home.clone(), ".ssh/config")),
        ("PuTTY", join(home, ".putty/sessions")),
        ("Remmina", join(local, "remmina")),
        ("Xshell", join(docs.clone(), "NetSarang Computer/8/Xshell/Sessions")),
        ("Xshell", join(docs, "NetSarang Computer/7/Xshell/Sessions")),
    ];
    let mut v: Vec<Source> =
        places
            .into_iter()
            .filter_map(|(app, p)| {
                let p = p.filter(|p| p.exists())?;
                let modified =
                    fs::metadata(&p).ok()?.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs();
                let source = p.display().to_string();
                Some(Source { app, sessions: load(&source).ok()?.count, source, modified })
            })
            .chain([("PuTTY", "putty:"), ("WinSCP", "winscp:")].into_iter().filter_map(|(app, s)| {
                Some(Source { app, source: s.into(), modified: 0, sessions: load(s).ok()?.count })
            }))
            .filter(|s| s.sessions > 0)
            .collect();
    v.sort_by_key(|s| std::cmp::Reverse(s.modified));
    v
}
