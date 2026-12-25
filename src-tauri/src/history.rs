//! Undo for servers. Before the app replaces, deletes or renames something on a server, it keeps what was there.
//!
//! Everything one action did forms a set, such as an upload of thirty files, and is undone together. An undo is a set
//! too, so it can be undone itself. Nothing is installed on the server.
//!
//! Each set is a journal that only grows: the old state is on disk before the server is touched, so a crash or a lost
//! connection in the middle can still be undone. Contents are stored once per hash and encrypted with a key that lives
//! in the system keychain, because server files often hold secrets.
use crate::files::{Entry, Fs, Stat};
use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit},
};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

/// Larger files are not kept: reading them back first would make every upload wait.
pub const MAX_FILE: u64 = 64 * 1024 * 1024;
/// Deleting more than this at once asks first, instead of downloading for a long time.
const MAX_DELETE: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Upload,
    /// Uploaded because it was saved in a watched folder.
    Auto,
    Edit,
    Delete,
    Rename,
    Undo,
}

/// What was, or is, at a path.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Was {
    #[serde(default)]
    pub dir: bool,
    pub size: u64,
    /// 0 when unknown.
    pub modified: u64,
    pub mode: Option<u32>,
    /// None if the content was not kept or is not known.
    pub hash: Option<String>,
}
impl From<Stat> for Was {
    fn from(s: Stat) -> Self {
        Self { dir: s.dir, size: s.size, modified: s.modified, mode: s.mode, hash: None }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub path: String,
    /// The old path of something that was renamed.
    pub from: Option<String>,
    /// None if there was nothing.
    pub before: Option<Was>,
    /// Why the old content could not be kept.
    #[serde(default)]
    pub lost: String,
    /// What the action left behind. The outer None means that it never finished.
    #[serde(default)]
    pub after: Option<Option<Was>>,
    #[serde(default)]
    pub undone: bool,
    /// For an undo: the item it took back.
    #[serde(default)]
    pub of: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Head {
    /// Milliseconds since 1970, made unique.
    pub id: u64,
    pub action: Action,
    /// Protocol, user, host and port. Every session that goes there can undo it.
    pub place: String,
    /// Name of the session.
    pub name: String,
    /// For an undo: the set it took back.
    pub of: Option<u64>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Set {
    #[serde(flatten)]
    pub head: Head,
    pub items: Vec<Item>,
}

/// One line of a journal.
#[derive(Serialize, Deserialize)]
enum Line {
    Head(Head),
    Item(Item),
    After(usize, Option<Was>),
    Undone(usize, bool),
}

#[derive(Default)]
struct Inner {
    sets: BTreeMap<u64, Set>,
    on: bool,
    max_bytes: u64,
    days: u64,
}
pub struct History {
    dir: PathBuf,
    key: std::sync::OnceLock<Option<[u8; 32]>>,
    inner: Mutex<Inner>,
}

/// An item that is about to change. `after` finishes it.
#[derive(Clone, Copy, Debug)]
pub struct Mark {
    pub set: u64,
    pub item: usize,
}

/// The present state of an item, compared with what the action left behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Check {
    Ok,
    /// Somebody changed, deleted or created it since.
    Changed,
    /// The old content was not kept.
    Lost,
    Undone,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    /// The set that takes this undo back.
    pub set: Option<u64>,
    pub done: usize,
    pub errors: Vec<String>,
}

/// Like `Fs::stat`, but nothing is also what there is inside a folder that is gone. FTP calls that an error.
async fn stat(fs: &Fs, path: &str) -> Result<Option<Stat>> {
    let r = fs.stat(path).await;
    if r.is_err() {
        let mut up = path.trim_end_matches('/');
        while let Some((parent, _)) = up.rsplit_once('/').filter(|p| !p.0.is_empty()) {
            if let Ok(s) = fs.stat(parent).await {
                return if s.is_none() { Ok(None) } else { r };
            }
            up = parent
        }
    }
    r
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}
pub fn hash(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}

impl History {
    pub fn open(dir: &Path) -> Arc<Self> {
        let dir = dir.join("history");
        let mut sets = BTreeMap::new();
        for e in std::fs::read_dir(dir.join("sets")).into_iter().flatten().flatten() {
            if let Some(s) = read_set(&e.path()) {
                sets.insert(s.head.id, s);
            }
        }
        let inner = Inner { sets, on: true, max_bytes: 2 << 30, days: 30 };
        Arc::new(Self { dir, key: Default::default(), inner: Mutex::new(inner) })
    }
    /// Must be called before anything is kept. Without a key the contents are stored as they are.
    pub fn set_key(&self, key: Option<[u8; 32]>) {
        let _ = self.key.set(key);
    }
    pub fn configure(&self, on: bool, max_bytes: u64, days: u64) {
        let mut i = self.inner.lock().unwrap();
        (i.on, i.max_bytes, i.days) = (on, max_bytes, days)
    }
    pub fn is_on(&self) -> bool {
        self.inner.lock().unwrap().on
    }
    pub fn sets(&self) -> Vec<Set> {
        self.inner.lock().unwrap().sets.values().rev().filter(|s| !s.items.is_empty()).cloned().collect()
    }
    pub fn set(&self, id: u64) -> Result<Set> {
        self.inner.lock().unwrap().sets.get(&id).cloned().context(t!("This entry is no longer in the history."))
    }

    fn write(&self, id: u64, line: &Line, sync: bool) -> Result<()> {
        let dir = self.dir.join("sets");
        std::fs::create_dir_all(&dir)?;
        let mut f = private().append(true).create(true).open(dir.join(format!("{id}.jsonl")))?;
        // The line break comes first, so a line cut off by a crash cannot spoil the next one
        f.write_all(format!("\n{}", serde_json::to_string(line)?).as_bytes())?;
        if sync {
            f.sync_data()?
        }
        Ok(())
    }

    /// Starts a set. It is written once it has its first item.
    pub fn begin(&self, action: Action, place: &str, name: &str, of: Option<u64>) -> u64 {
        let mut i = self.inner.lock().unwrap();
        let id = now().max(i.sets.keys().next_back().map_or(0, |l| l + 1));
        let head = Head { id, action, place: place.into(), name: name.into(), of };
        i.sets.insert(id, Set { head, items: vec![] });
        id
    }
    fn add(&self, set: u64, item: Item) -> Result<Mark> {
        // The lock is held while writing, so the lines of the file have the order of the items
        let mut i = self.inner.lock().unwrap();
        let s = i.sets.get_mut(&set).context(t!("This entry is no longer in the history."))?;
        if s.items.is_empty() {
            self.write(set, &Line::Head(s.head.clone()), false)?
        }
        // Waiting for the disk is only worth it where something could be lost
        self.write(set, &Line::Item(item.clone()), item.before.is_some())?;
        s.items.push(item);
        Ok(Mark { set, item: s.items.len() - 1 })
    }

    /// Keeps what is at `path` now. A file that cannot be kept is noted as lost and does not stop the action.
    pub async fn before(&self, set: u64, fs: &Fs, path: &str) -> Result<Mark> {
        let now = stat(fs, path).await?;
        let item = self.look(fs, path, now).await?;
        self.add(set, item)
    }
    /// The keychain can take a moment when the app starts.
    pub async fn ready(&self) {
        for _ in 0..100 {
            if self.key.get().is_some() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await
        }
    }
    async fn look(&self, fs: &Fs, path: &str, now: Option<Stat>) -> Result<Item> {
        let mut item = Item {
            path: path.into(),
            from: None,
            before: now.map(Was::from),
            lost: String::new(),
            after: None,
            undone: false,
            of: None,
        };
        let Some(was) = item.before.as_mut().filter(|w| !w.dir) else { return Ok(item) };
        if was.size > MAX_FILE {
            item.lost = t!("Larger than {0} MB", MAX_FILE >> 20);
            return Ok(item);
        }
        self.ready().await;
        match fs.read_bytes(path, MAX_FILE).await {
            Ok(b) => {
                was.size = b.len() as u64;
                match self.keep(&b) {
                    Ok(h) => was.hash = Some(h),
                    Err(e) => item.lost = format!("{e:#}"),
                }
            }
            Err(e) => item.lost = format!("{e:#}"),
        }
        Ok(item)
    }
    /// Like `before`, for a path where nothing was a moment ago. It asks the server nothing.
    pub fn before_new(&self, set: u64, path: &str) -> Result<Mark> {
        let item = Item {
            path: path.into(),
            from: None,
            before: None,
            lost: String::new(),
            after: None,
            undone: false,
            of: None,
        };
        self.add(set, item)
    }
    /// Notes what the action left behind. `hash` is that of the new content, if it is known.
    pub async fn after(&self, m: Mark, fs: &Fs, path: &str, hash: Option<String>) -> Result<()> {
        let is = stat(fs, path).await?.map(|s| Was { hash, ..s.into() });
        self.finish(m, is)
    }
    pub fn finish(&self, m: Mark, is: Option<Was>) -> Result<()> {
        let mut i = self.inner.lock().unwrap();
        self.write(m.set, &Line::After(m.item, is.clone()), false)?;
        if let Some(x) = i.sets.get_mut(&m.set).and_then(|s| s.items.get_mut(m.item)) {
            x.after = Some(is)
        }
        Ok(())
    }
    /// Something new: a folder, or the target of a rename.
    pub fn created(&self, set: u64, path: &str, from: Option<&str>, is: Was) -> Result<()> {
        let item = Item {
            path: path.into(),
            from: from.map(Into::into),
            before: None,
            lost: String::new(),
            after: Some(Some(is)),
            undone: false,
            of: None,
        };
        self.add(set, item).map(drop)
    }
    fn mark(&self, set: u64, item: usize, undone: bool) -> Result<()> {
        let mut i = self.inner.lock().unwrap();
        let Some(x) = i.sets.get_mut(&set).and_then(|s| s.items.get_mut(item)) else { return Ok(()) };
        x.undone = undone;
        self.write(set, &Line::Undone(item, undone), false)
    }

    // ---- Contents ----
    fn blob(&self, hash: &str) -> PathBuf {
        self.dir.join("files").join(&hash[..2]).join(hash)
    }
    fn keep(&self, b: &[u8]) -> Result<String> {
        let h = hash(b);
        let path = self.blob(&h);
        if path.exists() {
            return Ok(h);
        }
        let sealed = match self.key.get().copied().flatten() {
            Some(k) => {
                let nonce: [u8; 12] = rand::random();
                let c = Aes256Gcm::new(&k.into()).encrypt(&Nonce::from(nonce), b).map_err(|_| anyhow!("encryption"))?;
                [&[1][..], &nonce, &c].concat()
            }
            None => [&[0][..], b].concat(),
        };
        std::fs::create_dir_all(path.parent().unwrap())?;
        // The name appears only when the content is complete
        let temp = path.with_extension(format!("{:x}", rand::random::<u64>()));
        let mut f = private().write(true).create_new(true).open(&temp)?;
        f.write_all(&sealed)?;
        f.sync_all()?;
        std::fs::rename(&temp, &path)?;
        Ok(h)
    }
    pub fn content(&self, h: &str) -> Result<Vec<u8>> {
        if h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("hash")
        }
        let b = std::fs::read(self.blob(h)).context(t!("The kept copy is missing."))?;
        let open = match b.split_first() {
            Some((0, b)) => Some(b.to_vec()),
            Some((1, b)) => b.split_first_chunk::<12>().and_then(|(n, c)| {
                Aes256Gcm::new(&self.key.get().copied().flatten()?.into()).decrypt(&Nonce::from(*n), c).ok()
            }),
            _ => None,
        };
        // Never put something on a server that is not exactly what was there
        open.filter(|b| hash(b) == h).context(t!("The kept copy cannot be read. Its key is not in the keychain."))
    }

    // ---- Undo ----
    async fn check_one(&self, fs: &Fs, i: &Item) -> Result<Check> {
        if i.undone {
            return Ok(Check::Undone);
        }
        if i.before.as_ref().is_some_and(|b| !b.dir && b.hash.is_none()) {
            return Ok(Check::Lost);
        }
        let is = stat(fs, &i.path).await?;
        if let Some(from) = &i.from {
            return Ok(if is.is_some() && stat(fs, from).await?.is_none() { Check::Ok } else { Check::Changed });
        }
        // The action broke off, so whatever is there now is its half-done work
        let Some(left) = &i.after else { return Ok(Check::Ok) };
        Ok(match (left, is) {
            (None, None) => Check::Ok,
            (Some(l), Some(s)) if l.dir && s.dir => Check::Ok,
            (Some(l), Some(s)) if l.dir == s.dir && l.size == s.size => {
                let same = if l.modified > 0 && l.modified == s.modified {
                    true
                } else if let Some(h) = &l.hash {
                    // Times are missing over FTP, so look at the content
                    s.size <= MAX_FILE && hash(&fs.read_bytes(&i.path, MAX_FILE).await?) == *h
                } else {
                    l.modified == 0 || s.modified == 0
                };
                if same { Check::Ok } else { Check::Changed }
            }
            _ => Check::Changed,
        })
    }
    /// Compares every item with the server. Changes nothing.
    pub async fn check(&self, id: u64, fs: &Fs) -> Result<Vec<Check>> {
        let mut out = vec![];
        for i in &self.set(id)?.items {
            out.push(self.check_one(fs, i).await?)
        }
        Ok(out)
    }

    /// Takes the picked items back. Items that somebody changed since are left alone, unless they are in `force`.
    /// What is replaced is kept first, so this can be undone as well.
    pub async fn undo(&self, id: u64, picks: &[usize], force: &[usize], fs: &Fs) -> Result<Report> {
        let set = self.set(id)?;
        let mut r = Report::default();
        let mut todo = vec![];
        for &n in picks {
            let Some(i) = set.items.get(n) else { continue };
            match self.check_one(fs, i).await? {
                Check::Ok => todo.push((n, i)),
                Check::Changed if force.contains(&n) => todo.push((n, i)),
                Check::Changed => r.errors.push(t!("{0} was changed since, so it was left alone.", i.path)),
                Check::Lost => r.errors.push(t!("{0} was not kept: {1}", i.path, i.lost)),
                Check::Undone => {}
            }
        }
        if todo.is_empty() {
            return Ok(r);
        }
        let back = self.begin(Action::Undo, &set.head.place, &set.head.name, Some(id));
        // Deleted folders come first, from the top down. Folders the action made go last, from the bottom up
        let is_dir = |w: &Option<Was>| w.as_ref().is_some_and(|w| w.dir);
        let made = |i: &Item| i.from.is_none() && i.before.is_none() && matches!(&i.after, Some(Some(w)) if w.dir);
        todo.sort_by_key(|(n, i)| {
            if is_dir(&i.before) {
                (0, *n as i64)
            } else if made(i) {
                (2, -(*n as i64))
            } else {
                (1, -(*n as i64)) // the last change first, if a file appears twice
            }
        });
        for (n, i) in todo {
            match self.undo_one(back, n, i, fs).await {
                Ok(()) => {
                    r.done += 1;
                    self.mark(id, n, true)?;
                    // Taking back an undo brings the first action back
                    if let (Some(first), Some(k)) = (set.head.of, i.of) {
                        self.mark(first, k, false)?
                    }
                }
                Err(e) => r.errors.push(format!("{}: {e:#}", i.path)),
            }
        }
        r.set = (r.done > 0).then_some(back);
        Ok(r)
    }
    async fn undo_one(&self, back: u64, n: usize, i: &Item, fs: &Fs) -> Result<()> {
        if let Some(from) = &i.from {
            fs.rename(&i.path, from).await?;
            let is = stat(fs, from).await?.map(Was::from).unwrap_or_default();
            let item = Item {
                path: from.clone(),
                from: Some(i.path.clone()),
                before: None,
                lost: String::new(),
                after: Some(Some(is)),
                undone: false,
                of: Some(n),
            };
            return self.add(back, item).map(drop);
        }
        let now = stat(fs, &i.path).await?;
        let there = now.as_ref().map(|s| s.dir);
        let mut item = self.look(fs, &i.path, now).await?;
        item.of = Some(n);
        // Do not destroy a version that cannot be kept, not even with force
        if !item.lost.is_empty() && i.after.is_some() {
            bail!(t!("The present version cannot be kept: {0}", item.lost))
        }
        match &i.before {
            None => match there {
                None => return Ok(()),
                Some(true) => {
                    if !fs.list(&i.path).await?.is_empty() {
                        bail!(t!("The folder is not empty."))
                    }
                    let m = self.add(back, item)?;
                    fs.remove_now(&i.path, true).await?;
                    self.finish(m, None)
                }
                Some(false) => {
                    let m = self.add(back, item)?;
                    fs.remove_now(&i.path, false).await?;
                    self.finish(m, None)
                }
            },
            Some(w) if w.dir => {
                if there == Some(true) {
                    return Ok(());
                }
                let m = self.add(back, item)?;
                fs.mkdir(&i.path).await?;
                if let Some(mode) = w.mode {
                    let _ = fs.chmod(&i.path, mode).await;
                }
                self.after(m, fs, &i.path, None).await
            }
            Some(w) => {
                let h = w.hash.as_deref().context(t!("The kept copy is missing."))?;
                let b = self.content(h)?;
                let m = self.add(back, item)?;
                fs.write_bytes(&i.path, &b).await?;
                if there.is_none()
                    && let Some(mode) = w.mode
                {
                    let _ = fs.chmod(&i.path, mode).await;
                }
                if w.modified > 0 {
                    let _ = fs.set_modified(&i.path, w.modified).await;
                }
                self.after(m, fs, &i.path, Some(h.into())).await
            }
        }
    }

    // ---- Deleting ----
    /// Deletes things from a server and keeps them. If some cannot be kept, nothing is deleted and their paths are
    /// returned, unless `force` is set.
    pub async fn delete(
        &self,
        fs: &Fs,
        place: &str,
        name: &str,
        picks: &[(String, bool)],
        force: bool,
    ) -> Result<Vec<String>> {
        let (mut lost, mut total) = (vec![], 0);
        // Path, what it is, and whether it is a link
        let mut all: Vec<(String, Stat, bool)> = vec![];
        for (path, dir) in picks {
            let parent =
                path.trim_end_matches('/').rsplit_once('/').map_or("/", |p| if p.0.is_empty() { "/" } else { p.0 });
            // The listing knows links and permissions, which a plain look at the path does not
            let Some(e) = fs.list(parent).await?.into_iter().find(|e| e.path == *path) else { continue };
            let mut todo = vec![Entry { dir: *dir && !e.link, ..e }];
            while let Some(e) = todo.pop() {
                let dir = e.dir && !e.link;
                if dir {
                    todo.extend(fs.list(&e.path).await?)
                } else if e.link || e.size > MAX_FILE {
                    lost.push(e.path.clone())
                } else {
                    total += e.size
                }
                all.push((e.path, Stat { dir, size: e.size, modified: e.modified, mode: e.mode }, e.link))
            }
        }
        if total > MAX_DELETE {
            lost = picks.iter().map(|p| p.0.clone()).collect()
        }
        if !lost.is_empty() && !force {
            return Ok(lost);
        }
        let set = self.begin(Action::Delete, place, name, None);
        let mut marks: HashMap<String, Mark> = HashMap::new();
        for (path, s, link) in &all {
            let was = Was { dir: s.dir, size: s.size, modified: s.modified, mode: s.mode, hash: None };
            let mut item = if *link || total > MAX_DELETE && !s.dir {
                let lost = if *link { t!("This is a link") } else { t!("Too much at once") };
                Item { before: Some(was), lost, ..self.look(fs, path, None).await? }
            } else {
                let s = Stat { dir: s.dir, size: s.size, modified: s.modified, mode: s.mode };
                self.look(fs, path, Some(s)).await?
            };
            if !force && !item.lost.is_empty() {
                // It could be listed but not read
                lost.push(path.clone());
                continue;
            }
            item.after = None;
            marks.insert(path.clone(), self.add(set, item)?);
        }
        if !lost.is_empty() && !force {
            self.forget(&[set]);
            return Ok(lost);
        }
        // Everything is safe on this computer. Only now touch the server, from the bottom up
        for (path, s, _) in all.iter().rev() {
            fs.remove_now(path, s.dir).await.with_context(|| path.clone())?;
            if let Some(m) = marks.get(path) {
                self.finish(*m, None)?
            }
        }
        Ok(vec![])
    }

    // ---- Housekeeping ----
    /// Whether there is a key to encrypt with.
    pub fn sealed(&self) -> bool {
        self.key.get().is_some_and(|k| k.is_some())
    }
    /// Bytes on disk.
    pub fn size(&self) -> u64 {
        self.blobs().map(|(_, n)| n).sum()
    }
    fn blobs(&self) -> impl Iterator<Item = (PathBuf, u64)> {
        let dirs = std::fs::read_dir(self.dir.join("files")).into_iter().flatten().flatten();
        dirs.flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
            .filter_map(|f| Some((f.path(), f.metadata().ok()?.len())))
    }
    pub fn forget(&self, ids: &[u64]) {
        let mut i = self.inner.lock().unwrap();
        for id in ids {
            i.sets.remove(id);
            let _ = std::fs::remove_file(self.dir.join("sets").join(format!("{id}.jsonl")));
        }
    }
    /// Drops what is too old, and then the oldest until the rest fits. Contents nobody refers to go with it.
    pub fn prune(&self) {
        let (max, days) = {
            let i = self.inner.lock().unwrap();
            (i.max_bytes, i.days)
        };
        let limit = now().saturating_sub(days * 24 * 3600 * 1000);
        let old: Vec<u64> = self.inner.lock().unwrap().sets.keys().copied().filter(|id| *id < limit).collect();
        self.forget(&old);
        loop {
            let used: HashSet<String> = {
                let i = self.inner.lock().unwrap();
                i.sets.values().flat_map(|s| &s.items).filter_map(|x| x.before.as_ref()?.hash.clone()).collect()
            };
            let mut total = 0;
            for (p, n) in self.blobs().collect::<Vec<_>>() {
                let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                // A file written a moment ago may belong to an item that is just being added
                let fresh =
                    p.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() < 600));
                if used.contains(&name) || fresh {
                    total += n
                } else {
                    let _ = std::fs::remove_file(p);
                }
            }
            if total <= max {
                return;
            }
            let first = self.inner.lock().unwrap().sets.keys().next().copied();
            // The newest set stays, even if it is large
            match first {
                Some(id) if self.inner.lock().unwrap().sets.len() > 1 => self.forget(&[id]),
                _ => return,
            }
        }
    }
}

/// Only the owner may read these files.
fn private() -> std::fs::OpenOptions {
    let mut o = std::fs::File::options();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.read(false);
    o
}

fn read_set(p: &Path) -> Option<Set> {
    let text = std::fs::read_to_string(p).ok()?;
    let mut set: Option<Set> = None;
    // A line cut off by a crash was never acted on
    for l in text.lines().filter_map(|l| serde_json::from_str::<Line>(l).ok()) {
        match (l, &mut set) {
            (Line::Head(head), s) => *s = Some(Set { head, items: vec![] }),
            (Line::Item(i), Some(s)) => s.items.push(i),
            (Line::After(n, w), Some(s)) => s.items.get_mut(n)?.after = Some(w),
            (Line::Undone(n, u), Some(s)) => s.items.get_mut(n)?.undone = u,
            _ => return None,
        }
    }
    set
}

#[cfg(test)]
mod tests;
