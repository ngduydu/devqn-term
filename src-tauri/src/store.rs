//! The session tree, stored in sessions.json. There is no session limit.
//! The format is shared with version 0.1, so old lists keep working.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    Folder,
    Ssh,
    Rdp,
    Sftp,
    Ftp,
    Vnc,
    Telnet,
    Serial,
    Shell,
}
impl Kind {
    pub fn port(self) -> u16 {
        match self {
            Self::Ssh | Self::Sftp => 22,
            Self::Rdp => 3389,
            Self::Ftp => 21,
            Self::Vnc => 5900,
            Self::Telnet => 23,
            _ => 0,
        }
    }
}

/// Per-session options. Unused fields stay empty.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Opt {
    /// Id of the SSH session used as a jump host.
    pub jump: String,
    pub startup: String,
    pub x11: bool,
    pub log: bool,
    /// Turns off the CPU and memory bar.
    pub no_monitor: bool,
    pub auto: bool,
    pub color: String,
    pub tunnels: Vec<crate::tunnel::Tunnel>,
    /// RDP: "windows" uses the control of Windows first. Anything else means the built-in engine.
    pub engine: String,
    pub drives: bool,
    pub printers: bool,
    pub admin: bool,
    pub mute: bool,
    /// FTP: encrypt with TLS.
    pub tls: bool,
    pub baud: u32,
    /// Local shell: program and arguments.
    pub cmd: Vec<String>,
    /// Folders to open first in the file manager.
    pub local_dir: String,
    pub remote_dir: String,
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Node {
    #[serde(default = "new_id")]
    pub id: String,
    pub kind: Kind,
    pub name: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub key_path: String,
    #[serde(default)]
    pub note: String,
    #[serde(default = "yes")]
    pub is_expanded: bool,
    #[serde(default)]
    pub children: Vec<Node>,
    #[serde(default)]
    pub opt: Opt,
    /// Fields from other versions are kept as they are when saving.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

impl Node {
    pub fn folder(name: &str) -> Self {
        Self::new(Kind::Folder, name, "", 0, "")
    }
    pub fn new(kind: Kind, name: &str, host: &str, port: u16, user: &str) -> Self {
        Self {
            id: new_id(),
            kind,
            name: name.into(),
            host: host.into(),
            port,
            user: user.into(),
            key_path: String::new(),
            note: String::new(),
            is_expanded: true,
            children: vec![],
            opt: Opt::default(),
            other: Default::default(),
        }
    }
    fn walk<'a>(&'a self, f: &mut impl FnMut(&'a Node)) {
        f(self);
        for c in &self.children {
            c.walk(f)
        }
    }
    pub fn count(nodes: &[Node]) -> usize {
        let mut n = 0;
        for x in nodes {
            x.walk(&mut |y| {
                if y.kind != Kind::Folder {
                    n += 1
                }
            })
        }
        n
    }
    fn key(&self) -> (Kind, String, String, u16, String) {
        (self.kind, self.name.clone(), self.host.to_lowercase(), self.port, self.user.clone())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Document {
    pub version: u32,
    pub sessions: Vec<Node>,
}

pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(d) = path.parent() {
        fs::create_dir_all(d)?
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)
}

pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn new(dir: &Path) -> Self {
        Self { path: dir.join("sessions.json") }
    }
    fn backup(&self) -> PathBuf {
        self.path.with_extension("json.bak")
    }

    fn read(path: &Path) -> Result<Vec<Node>> {
        let text = fs::read_to_string(path)?;
        Ok(serde_json::from_str::<Document>(text.trim_start_matches('\u{feff}'))?.sessions)
    }

    /// Returns the list and whether the backup had to be used.
    pub fn load(&self) -> Result<(Vec<Node>, bool)> {
        if !self.path.exists() && !self.backup().exists() {
            return Ok((vec![], false));
        }
        match Self::read(&self.path) {
            Ok(n) => Ok((n, false)),
            Err(e) => {
                let n = Self::read(&self.backup())
                    .map_err(|_| e)
                    .with_context(|| t!("Cannot read {0}", self.path.display()))?;
                if self.path.exists() {
                    let _ = fs::copy(&self.path, self.path.with_extension("json.broken"));
                }
                Ok((n, true))
            }
        }
    }

    pub fn save(&self, sessions: Vec<Node>) -> Result<()> {
        // Only back up a readable file, so .bak is always usable
        if Self::read(&self.path).is_ok() {
            fs::copy(&self.path, self.backup())?;
        }
        write_atomic(&self.path, &serde_json::to_vec_pretty(&Document { version: 1, sessions })?)?;
        Ok(())
    }
}

/// Merges trees: folders with the same name are shared and known sessions skipped. Returns (added, existing).
pub fn merge(into: &mut Vec<Node>, from: Vec<Node>) -> (usize, usize) {
    let mut have = HashSet::new();
    for n in into.iter() {
        n.walk(&mut |x| {
            if x.kind != Kind::Folder {
                have.insert(x.key());
            }
        })
    }
    fn go(
        list: &mut Vec<Node>,
        from: Vec<Node>,
        have: &mut HashSet<(Kind, String, String, u16, String)>,
        r: &mut (usize, usize),
    ) {
        for mut n in from {
            if n.kind != Kind::Folder {
                if have.insert(n.key()) {
                    list.push(n);
                    r.0 += 1
                } else {
                    r.1 += 1
                }
                continue;
            }
            let kids = std::mem::take(&mut n.children);
            if let Some(f) = list.iter_mut().find(|x| x.kind == Kind::Folder && x.name == n.name) {
                go(&mut f.children, kids, have, r)
            } else {
                go(&mut n.children, kids, have, r);
                if !n.children.is_empty() {
                    list.push(n)
                }
            }
        }
    }
    let mut r = (0, 0);
    go(into, from, &mut have, &mut r);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_v01_file_and_keeps_unknown_fields() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("sessions.json"), r#"{"Version":1,"Sessions":[{"Id":"a","Kind":"Folder","Name":"Office","Host":"","Port":0,"User":"","Secret":null,"KeyPath":"","Note":"","IsExpanded":true,"Children":[{"Id":"b","Kind":"Rdp","Name":"Tài chính","Host":"h","Port":3389,"User":"u","Secret":"xyz","KeyPath":"","Note":"","IsExpanded":true,"Children":[]}]}]}"#).unwrap();
        let s = Store::new(d.path());
        let (n, bak) = s.load().unwrap();
        assert!(!bak);
        assert_eq!(n[0].children[0].name, "Tài chính");
        s.save(n).unwrap();
        assert!(fs::read_to_string(d.path().join("sessions.json")).unwrap().contains(r#""Secret": "xyz""#));
    }

    #[test]
    fn broken_file_falls_back_to_backup_and_no_session_limit() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::new(d.path());
        let many: Vec<_> = (0..500).map(|i| Node::new(Kind::Ssh, &format!("m{i}"), "h", 22, "u")).collect();
        s.save(many.clone()).unwrap();
        s.save(many).unwrap();
        fs::write(d.path().join("sessions.json"), "{hỏng").unwrap();
        let (n, bak) = s.load().unwrap();
        assert!(bak);
        assert_eq!(n.len(), 500);
        s.save(n).unwrap();
        assert_eq!(s.load().unwrap().0.len(), 500);
    }

    #[test]
    fn unreadable_without_backup_is_an_error_not_an_empty_list() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("sessions.json"), "{").unwrap();
        assert!(Store::new(d.path()).load().is_err());
    }
}
