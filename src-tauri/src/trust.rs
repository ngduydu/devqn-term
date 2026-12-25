//! SSH host keys and RDP or FTPS certificates the user trusts.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Trust {
    Known,
    New,
    Changed,
}

pub struct TrustStore {
    path: PathBuf,
    lock: Mutex<()>,
}

impl TrustStore {
    pub fn new(dir: &Path) -> Self {
        Self { path: dir.join("trusted.json"), lock: Mutex::new(()) }
    }

    fn read(&self) -> anyhow::Result<BTreeMap<String, String>> {
        if !self.path.exists() {
            return Ok(BTreeMap::new());
        }
        Ok(serde_json::from_slice(&fs::read(&self.path)?)?)
    }

    /// `who` looks like "ssh host:port" or "rdp host:port".
    pub fn check(&self, who: &str, print: &str) -> anyhow::Result<Trust> {
        let _g = self.lock.lock().unwrap();
        Ok(match self.read()?.get(&who.to_lowercase()) {
            None => Trust::New,
            Some(p) if p == print => Trust::Known,
            Some(_) => Trust::Changed,
        })
    }

    pub fn trust(&self, who: &str, print: &str) -> anyhow::Result<()> {
        let _g = self.lock.lock().unwrap();
        let mut all = self.read()?;
        all.insert(who.to_lowercase(), print.into());
        Ok(crate::store::write_atomic(&self.path, &serde_json::to_vec_pretty(&all)?)?)
    }
}

#[test]
fn detects_changed_key() {
    let d = tempfile::tempdir().unwrap();
    let t = TrustStore::new(d.path());
    assert_eq!(t.check("ssh H:22", "a").unwrap(), Trust::New);
    t.trust("ssh H:22", "a").unwrap();
    assert_eq!(t.check("ssh h:22", "a").unwrap(), Trust::Known);
    assert_eq!(t.check("ssh h:22", "b").unwrap(), Trust::Changed);
    assert_eq!(t.check("rdp h:22", "b").unwrap(), Trust::New);
}
