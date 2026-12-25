//! The transfer queue: copies files between this computer and any number of servers in the background.
//! It knows nothing about the interface, so the tests drive it directly.
use crate::{
    files::{Entry, Fs, Limiter, Progress, copy},
    history::{Action, History, MAX_FILE, Mark, Was, hash},
};
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Waiting,
    /// The target exists and the user has to decide.
    Asking,
    Active,
    Done,
    Skipped,
    Stopped,
    Failed,
}

/// What to do when the target exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rule {
    Ask,
    Replace,
    /// Replace only if the source is newer.
    Newer,
    /// Continue a partly transferred file.
    Resume,
    /// Keep both files.
    Rename,
    Skip,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Old {
    pub size: u64,
    pub modified: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub id: u64,
    /// Files added together. One answer can apply to the whole batch.
    pub batch: u64,
    /// Tab ids. Empty means this computer.
    pub from: String,
    pub to: String,
    pub name: String,
    pub source: String,
    pub target: String,
    pub size: u64,
    pub modified: u64,
    pub old: Option<Old>,
    pub done: u64,
    pub state: State,
    pub error: String,
    /// Part of the file is already at the target.
    #[serde(skip)]
    resume: bool,
    /// The partial file belonged to the user before we continued it, so it is never deleted.
    #[serde(skip)]
    adopted: bool,
    #[serde(skip)]
    rename: bool,
    #[serde(skip)]
    tries: u8,
    /// What was at the target is in the history, so the next attempt must not keep the half-written file.
    #[serde(skip)]
    kept: Option<Mark>,
    #[serde(skip)]
    action: Action,
    /// The state to take when an active transfer has stopped.
    #[serde(skip)]
    then: State,
}

#[derive(Clone, Deserialize)]
pub struct Pick {
    pub path: String,
    pub name: String,
    pub dir: bool,
    /// Target folder, if it differs from the common one.
    pub to: Option<String>,
}

#[derive(Clone, Default, Serialize)]
pub struct Update {
    pub items: Vec<Item>,
    pub removed: Vec<u64>,
    pub paused: bool,
}

pub type Pending<T> = Pin<Box<dyn Future<Output = T> + Send>>;
/// Returns the file system of a tab, or `None` while it is not connected.
pub type Connect = Arc<dyn Fn(String) -> Pending<Option<Fs>> + Send + Sync>;

/// Tells the place and the name of a session, or `None` if the tab is gone.
pub type PlaceOf = Arc<dyn Fn(&str) -> Option<(String, String)> + Send + Sync>;

struct Inner {
    next: u64,
    items: BTreeMap<u64, Item>,
    waiting: BTreeSet<u64>,
    active: HashMap<u64, (CancellationToken, Arc<AtomicU64>)>,
    changed: BTreeSet<u64>,
    removed: Vec<u64>,
    news: bool,
    paused: bool,
    max: usize,
    keep_time: bool,
    /// FTP connections do one thing at a time, so idle ones are kept for the next file.
    spare: HashMap<String, Vec<Fs>>,
    /// FTP servers that allow one connection. Their transfers share it with the file panel, one at a time.
    single: HashSet<String>,
    /// How many connections a server accepted before it refused one.
    cap: HashMap<String, usize>,
}
impl Inner {
    fn set(&mut self, id: u64, state: State) {
        if let Some(i) = self.items.get_mut(&id) {
            i.state = state;
            if state == State::Waiting {
                self.waiting.insert(id);
            } else {
                self.waiting.remove(&id);
            }
            self.changed.insert(id);
        }
    }
    fn busy(&self, tab: &str) -> usize {
        self.active.keys().filter_map(|i| self.items.get(i)).filter(|i| i.from == tab || i.to == tab).count()
    }
    fn free(&self, tab: &str) -> bool {
        tab.is_empty() || self.busy(tab) < self.cap.get(tab).copied().unwrap_or(usize::MAX)
    }
    fn forget(&mut self, id: u64) -> Option<Item> {
        self.waiting.remove(&id);
        self.changed.remove(&id);
        let i = self.items.remove(&id)?;
        self.removed.push(id);
        Some(i)
    }
}

pub struct Queue {
    inner: Mutex<Inner>,
    connect: Connect,
    pub limit: Limiter,
    history: std::sync::OnceLock<(Arc<History>, PlaceOf)>,
    /// Set of the history for each batch.
    sets: Mutex<HashMap<u64, u64>>,
}

/// Finished files kept in the list; older ones are dropped.
const KEEP_DONE: usize = 2000;
/// Blocks in flight may arrive out of order when a connection breaks, so resuming goes back a little.
const STEP_BACK: u64 = 2 * 1024 * 1024;

impl Queue {
    pub fn new(connect: Connect) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                next: 1,
                items: BTreeMap::new(),
                waiting: BTreeSet::new(),
                active: HashMap::new(),
                changed: BTreeSet::new(),
                removed: vec![],
                news: false,
                paused: false,
                max: 3,
                keep_time: true,
                spare: HashMap::new(),
                single: HashSet::new(),
                cap: HashMap::new(),
            }),
            connect,
            limit: Limiter::default(),
            history: Default::default(),
            sets: Default::default(),
        })
    }
    /// From now on, what is replaced on servers is kept.
    pub fn remember_in(&self, history: Arc<History>, place: PlaceOf) {
        let _ = self.history.set((history, place));
    }
    pub fn new_batch(&self) -> u64 {
        let mut q = self.inner.lock().unwrap();
        q.next += 1;
        q.next
    }
    fn set_of(&self, batch: u64, tab: &str, action: Action) -> Option<(&Arc<History>, u64)> {
        let (h, place) = self.history.get()?;
        if tab.is_empty() || !h.is_on() {
            return None;
        }
        let mut sets = self.sets.lock().unwrap();
        if let Some(s) = sets.get(&batch) {
            return Some((h, *s));
        }
        let (place, name) = place(tab)?;
        let s = h.begin(action, &place, &name, None);
        sets.insert(batch, s);
        Some((h, s))
    }
    /// Notes a folder that was created on a server.
    pub fn made(&self, batch: u64, tab: &str, dir: &str, action: Action) {
        if let Some((h, s)) = self.set_of(batch, tab, action) {
            let _ = h.created(s, dir, None, Was { dir: true, ..Default::default() });
        }
    }

    /// `limit` is in bytes per second, 0 for none.
    pub fn configure(self: &Arc<Self>, max: usize, limit: u64, keep_time: bool) {
        self.limit.set(limit);
        {
            let mut q = self.inner.lock().unwrap();
            q.max = max.clamp(1, 10);
            q.keep_time = keep_time;
        }
        self.pump()
    }

    /// What changed since the last call.
    pub fn changes(&self) -> Option<Update> {
        let mut q = self.inner.lock().unwrap();
        let live: Vec<(u64, u64)> = q.active.iter().map(|(id, (_, n))| (*id, n.load(Ordering::Relaxed))).collect();
        for (id, done) in live {
            if let Some(i) = q.items.get_mut(&id)
                && i.done != done
            {
                i.done = done;
                q.changed.insert(id);
            }
        }
        if q.changed.is_empty() && q.removed.is_empty() && !q.news {
            return None;
        }
        q.news = false;
        let changed = std::mem::take(&mut q.changed);
        Some(Update {
            items: changed.iter().filter_map(|i| q.items.get(i).cloned()).collect(),
            removed: std::mem::take(&mut q.removed),
            paused: q.paused,
        })
    }

    /// Whether a file is still waiting for this target or on its way to it.
    pub fn busy_with(&self, tab: &str, target: &str) -> bool {
        let q = self.inner.lock().unwrap();
        q.items.values().any(|i| i.to == tab && i.target == target && matches!(i.state, State::Waiting | State::Active))
    }
    pub async fn fs(&self, tab: &str) -> Result<Fs> {
        if tab.is_empty() {
            return Ok(Fs::Local);
        }
        (self.connect)(tab.into()).await.ok_or_else(|| anyhow!(t!("The session is not connected.")))
    }

    /// Walks through the picked files and folders and adds every file. Transfers start while it is still walking.
    /// Returns the number of files.
    pub async fn add(self: &Arc<Self>, from: &str, to: &str, picks: Vec<Pick>, dir: &str, rule: Rule) -> Result<usize> {
        self.add_as(from, to, picks, dir, rule, Action::Upload, self.new_batch()).await
    }
    /// Files of one batch are undone together.
    #[allow(clippy::too_many_arguments)]
    pub async fn add_as(
        self: &Arc<Self>,
        from: &str,
        to: &str,
        picks: Vec<Pick>,
        dir: &str,
        rule: Rule,
        action: Action,
        batch: u64,
    ) -> Result<usize> {
        let (a, b) = (self.fs(from).await?, self.fs(to).await?);
        let mut have: HashMap<String, HashMap<String, Entry>> = HashMap::new();
        let mut todo = std::collections::VecDeque::new();
        for p in picks {
            let into = p.to.clone().unwrap_or_else(|| dir.to_string());
            let (mut size, mut modified, mut is_dir) = (0, 0, p.dir);
            if !p.dir {
                let s = a.stat(&p.path).await?.ok_or_else(|| anyhow!(t!("{0} no longer exists.", p.path)))?;
                (size, modified, is_dir) = (s.size, s.modified, s.dir)
            }
            // Copying a folder into itself would never end
            let sep = |c: char| c == '/' || c == '\\';
            if from == to && (into == p.path || into.strip_prefix(&p.path).is_some_and(|r| r.starts_with(sep))) {
                bail!(t!("A folder cannot be copied into itself."))
            }
            todo.push_back((p.path, p.name, is_dir, size, modified, into))
        }
        let mut count = 0;
        while let Some((source, name, is_dir, size, modified, into)) = todo.pop_front() {
            if !have.contains_key(&into) {
                let list = b.list(&into).await?;
                have.insert(into.clone(), list.into_iter().map(|e| (key(&b, &e.name), e)).collect());
            }
            let target = b.join(&into, &name);
            let saved = target.rsplit(['/', '\\']).next().unwrap_or(&name).to_string();
            let old = have[&into].get(&key(&b, &saved)).cloned();
            if is_dir {
                match &old {
                    None => {
                        b.mkdir(&target).await?;
                        self.made(batch, to, &target, action);
                        have.insert(target.clone(), HashMap::new());
                    }
                    Some(e) if !e.dir && !e.link => bail!(t!("{0} exists and is not a folder.", target)),
                    _ => {}
                }
                for e in a.list(&source).await?.into_iter().rev().filter(|e| !e.link) {
                    todo.push_front((e.path, e.name, e.dir, e.size, e.modified, target.clone()))
                }
                continue;
            }
            count += 1;
            let mut q = self.inner.lock().unwrap();
            q.next += 1;
            let id = q.next;
            let mut item = Item {
                id,
                batch,
                from: from.into(),
                to: to.into(),
                name,
                source,
                target,
                size,
                modified,
                old: old.as_ref().map(|e| Old { size: e.size, modified: e.modified }),
                done: 0,
                state: State::Waiting,
                error: String::new(),
                resume: false,
                adopted: false,
                rename: false,
                tries: 0,
                kept: None,
                action,
                then: State::Stopped,
            };
            let state = if from == to && item.source == item.target {
                item.rename = true;
                State::Waiting
            } else if old.is_some_and(|e| e.dir) {
                item.error = t!("A folder with this name exists.");
                State::Failed
            } else {
                decide(&mut item, rule)
            };
            q.items.insert(id, item);
            q.set(id, state);
            drop(q);
            self.pump()
        }
        Ok(count)
    }

    /// Starts as many waiting transfers as allowed.
    pub fn pump(self: &Arc<Self>) {
        loop {
            let mut q = self.inner.lock().unwrap();
            if q.paused || q.active.len() >= q.max {
                return;
            }
            let found = q.waiting.iter().find(|i| {
                let i = &q.items[i];
                q.free(&i.from) && q.free(&i.to)
            });
            let Some(id) = found.copied() else { return };
            let stop = CancellationToken::new();
            let done = Arc::new(AtomicU64::new(q.items[&id].done));
            q.active.insert(id, (stop.clone(), done.clone()));
            q.set(id, State::Active);
            let item = q.items[&id].clone();
            drop(q);
            let me = self.clone();
            tokio::spawn(async move { me.work(item, stop, done).await });
        }
    }

    /// A connection that can transfer while the file panel keeps working.
    async fn worker(&self, tab: &str) -> Result<Fs> {
        if let Some(f) = self.inner.lock().unwrap().spare.get_mut(tab).and_then(Vec::pop) {
            return Ok(f);
        }
        match self.fs(tab).await? {
            Fs::Ftp(f) => {
                if self.inner.lock().unwrap().single.contains(tab) {
                    return Ok(Fs::Ftp(f));
                }
                let new = f.lock().await.another().await;
                match new {
                    Ok(new) => Ok(Fs::Ftp(Arc::new(tokio::sync::Mutex::new(new)))),
                    Err(e) => {
                        let mut q = self.inner.lock().unwrap();
                        if q.busy(tab) > 1 {
                            return Err(e);
                        }
                        q.single.insert(tab.into());
                        q.cap.insert(tab.into(), 1);
                        Ok(Fs::Ftp(f))
                    }
                }
            }
            f => Ok(f),
        }
    }
    fn give_back(&self, tab: &str, f: Fs) {
        let mut q = self.inner.lock().unwrap();
        if matches!(f, Fs::Ftp(_)) && !q.single.contains(tab) {
            q.spare.entry(tab.into()).or_default().push(f)
        }
    }

    async fn work(self: Arc<Self>, mut item: Item, stop: CancellationToken, done: Arc<AtomicU64>) {
        let keep_time = self.inner.lock().unwrap().keep_time;
        let (from, to) = (item.from.clone(), item.to.clone());
        let mut online = true;
        let mut refused = false;
        let first = item.done;
        let mut started = false;
        let r = async {
            let a = match self.worker(&from).await {
                Ok(a) => a,
                Err(e) => {
                    (online, refused) = (self.fs(&from).await.is_ok(), true);
                    return Err(e);
                }
            };
            let b = match self.worker(&to).await {
                Ok(b) => b,
                Err(e) => {
                    self.give_back(&from, a);
                    (online, refused) = (self.fs(&to).await.is_ok(), true);
                    return Err(e);
                }
            };
            if let (Fs::Ftp(a), Fs::Ftp(b)) = (&a, &b)
                && Arc::ptr_eq(a, b)
            {
                bail!(t!("This server allows only one connection, so files cannot be copied within it."))
            }
            let report = |n| done.store(n, Ordering::Relaxed);
            let p = Progress { report: &report, stop: stop.clone(), limit: Some(&self.limit) };
            started = true;
            let keep = self.set_of(item.batch, &to, item.action);
            run(&a, &b, &mut item, &p, keep_time, keep).await?;
            self.give_back(&from, a);
            self.give_back(&to, b);
            Ok(())
        };
        let r = tokio::select! { r = r => r, _ = stop.cancelled() => Err(anyhow!(t!("Stopped."))) };
        let moved = done.load(Ordering::Relaxed);
        if r.is_err() && !refused {
            online = online && self.fs(&from).await.is_ok() && self.fs(&to).await.is_ok();
        }

        let known = {
            let mut q = self.inner.lock().unwrap();
            q.active.remove(&item.id);
            q.items.contains_key(&item.id)
        };
        if !known {
            // Removed from the list while it ran
            self.clean(&item).await;
            return self.pump();
        }
        let mut pause = false;
        {
            let mut q = self.inner.lock().unwrap();
            let others = [&from, &to].iter().filter(|t| !t.is_empty()).map(|t| q.busy(t)).max().unwrap_or(0);
            let Some(i) = q.items.get_mut(&item.id) else { return };
            (i.target, i.size, i.modified, i.adopted) = (item.target, item.size, item.modified, item.adopted);
            i.rename = item.rename;
            i.kept = item.kept;
            i.resume = item.resume || started;
            i.done = moved;
            let state = match &r {
                Ok(()) => {
                    i.done = i.size;
                    i.error.clear();
                    State::Done
                }
                Err(_) if stop.is_cancelled() => i.then,
                // Wait until the session is connected again
                Err(_) if !online => State::Waiting,
                Err(e) if refused && others > 0 => {
                    i.error = format!("{e:#}");
                    q.cap.insert(if from.is_empty() { to.clone() } else { from.clone() }, others);
                    State::Waiting
                }
                Err(e) => {
                    i.error = format!("{e:#}");
                    i.tries += 1;
                    // A cut data connection says nothing about the file, so it gets more chances
                    let cut = e.is::<crate::ftp::Crossed>();
                    pause = (cut || moved > first) && i.tries < if cut { 12 } else { 4 };
                    if pause { State::Waiting } else { State::Failed }
                }
            };
            q.set(item.id, state);
            if !online {
                q.waiting.remove(&item.id); // `retry_tab` puts it back
            }
            if pause {
                q.waiting.remove(&item.id);
            }
            if state == State::Done {
                let old: Vec<u64> = q.items.values().filter(|i| i.state == State::Done).map(|i| i.id).collect();
                for id in old.iter().take(old.len().saturating_sub(KEEP_DONE)) {
                    q.forget(*id);
                }
            }
        }
        if pause {
            let (me, id) = (self.clone(), item.id);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(2)).await;
                {
                    let mut q = me.inner.lock().unwrap();
                    if q.items.get(&id).is_some_and(|i| i.state == State::Waiting) {
                        q.waiting.insert(id);
                    }
                }
                me.pump()
            });
        }
        self.pump()
    }

    /// Deletes the partial file of a download that will not continue.
    async fn clean(&self, item: &Item) {
        if item.to.is_empty() && item.state != State::Done {
            let part = part(&item.target);
            if item.adopted {
                let _ = tokio::fs::rename(&part, &item.target).await;
            } else {
                let _ = tokio::fs::remove_file(&part).await;
            }
        }
    }

    pub fn stop(&self, ids: &[u64]) {
        let mut q = self.inner.lock().unwrap();
        for id in ids {
            match q.items.get(id).map(|i| i.state) {
                Some(State::Active) => {
                    q.items.get_mut(id).unwrap().then = State::Stopped;
                    q.active.get(id).inspect(|a| a.0.cancel());
                }
                Some(State::Waiting | State::Asking) => q.set(*id, State::Stopped),
                _ => {}
            }
        }
    }
    /// Starts stopped, failed or skipped files again, from where they stopped.
    pub fn start(self: &Arc<Self>, ids: &[u64]) {
        {
            let mut q = self.inner.lock().unwrap();
            for id in ids {
                let Some(i) = q.items.get_mut(id) else { continue };
                if matches!(i.state, State::Stopped | State::Failed | State::Skipped) {
                    i.tries = 0;
                    i.error.clear();
                    q.set(*id, State::Waiting)
                }
            }
        }
        self.pump()
    }
    pub async fn remove(self: &Arc<Self>, ids: &[u64]) {
        let gone: Vec<Item> = {
            let mut q = self.inner.lock().unwrap();
            ids.iter()
                .filter_map(|id| {
                    let active = q.active.get(id).inspect(|a| a.0.cancel()).is_some();
                    q.forget(*id).filter(|i| !active && i.resume)
                })
                .collect()
        };
        for i in gone {
            self.clean(&i).await
        }
        self.pump()
    }
    pub fn pause(self: &Arc<Self>, on: bool) {
        {
            let mut q = self.inner.lock().unwrap();
            q.paused = on;
            q.news = true;
            if on {
                for id in q.active.keys().copied().collect::<Vec<_>>() {
                    if let Some(i) = q.items.get_mut(&id) {
                        i.then = State::Waiting
                    }
                    q.active[&id].0.cancel()
                }
            }
        }
        self.pump()
    }
    /// The user's answer for files whose target exists.
    pub fn resolve(self: &Arc<Self>, ids: &[u64], rule: Rule) {
        {
            let mut q = self.inner.lock().unwrap();
            for id in ids {
                if let Some(i) = q.items.get_mut(id).filter(|i| i.state == State::Asking) {
                    let s = decide(i, rule);
                    q.set(*id, s)
                }
            }
        }
        self.pump()
    }
    /// A tab has connected again: its files continue.
    pub fn retry_tab(self: &Arc<Self>, tab: &str) {
        {
            let mut q = self.inner.lock().unwrap();
            q.spare.remove(tab);
            q.single.remove(tab);
            q.cap.remove(tab);
            let ids: Vec<u64> = q
                .items
                .values()
                .filter(|i| i.state == State::Waiting && (i.from == tab || i.to == tab))
                .map(|i| i.id)
                .collect();
            q.waiting.extend(ids)
        }
        self.pump()
    }
    /// A tab was closed: what is left of its files cannot continue.
    pub fn drop_tab(&self, tab: &str) {
        let ids: Vec<u64> = {
            let mut q = self.inner.lock().unwrap();
            q.spare.remove(tab);
            q.single.remove(tab);
            q.cap.remove(tab);
            q.items.values().filter(|i| i.from == tab || i.to == tab).map(|i| i.id).collect()
        };
        self.stop(&ids)
    }
}

/// Windows and macOS do not tell "A" from "a".
fn key(fs: &Fs, name: &str) -> String {
    if fs.is_local() && !cfg!(target_os = "linux") { name.to_lowercase() } else { name.into() }
}
fn part(target: &str) -> String {
    format!("{target}.part")
}

fn decide(i: &mut Item, rule: Rule) -> State {
    let Some(old) = i.old else { return State::Waiting };
    match rule {
        Rule::Ask => State::Asking,
        Rule::Replace => State::Waiting,
        Rule::Skip => State::Skipped,
        // Some file systems store times in steps of 2 seconds
        Rule::Newer if i.modified > old.modified + 2 => State::Waiting,
        Rule::Newer => State::Skipped,
        Rule::Rename => {
            i.rename = true;
            State::Waiting
        }
        Rule::Resume if old.size < i.size => {
            i.resume = true;
            i.adopted = true;
            State::Waiting
        }
        Rule::Resume => State::Skipped,
    }
}

/// "a.tar.gz" becomes "a (2).tar.gz".
fn numbered(name: &str, n: u32) -> String {
    let i = name.char_indices().skip(1).find(|c| c.1 == '.').map_or(name.len(), |c| c.0);
    format!("{} ({n}){}", &name[..i], &name[i..])
}

/// Transfers one file, continuing where an earlier attempt stopped.
async fn run(
    a: &Fs,
    b: &Fs,
    i: &mut Item,
    p: &Progress<'_>,
    keep_time: bool,
    keep: Option<(&Arc<History>, u64)>,
) -> Result<()> {
    if i.rename {
        let cut = i.target.rfind(['/', '\\']).map_or(0, |n| n + 1);
        let (dir, name) = (i.target[..cut].to_string(), i.target[cut..].to_string());
        let mut n = 2;
        loop {
            let t = format!("{dir}{}", numbered(&name, n));
            if !b.exists(&t).await? {
                i.target = t;
                break;
            }
            n += 1
        }
        i.rename = false;
    }
    let now = a.stat(&i.source).await?.ok_or_else(|| anyhow!(t!("{0} no longer exists.", i.source)))?;
    let same = now.size == i.size && (now.modified == 0 || i.modified == 0 || now.modified == i.modified);
    i.size = now.size;
    if now.modified > 0 {
        i.modified = now.modified
    }
    // Downloads get a temporary name, so an unfinished file is never mistaken for a complete one
    let temp = if b.is_local() { part(&i.target) } else { i.target.clone() };
    if i.adopted && b.is_local() && !b.exists(&temp).await? {
        b.rename(&i.target, &temp).await?
    }
    let offset = if i.resume && (same || i.adopted) {
        b.stat(&temp).await?.map_or(0, |s| s.size).min(i.size).saturating_sub(STEP_BACK)
    } else {
        0
    };
    if let (Some((h, set)), None) = (keep, i.kept) {
        i.kept = Some(match i.old.is_none() && !i.resume {
            true => h.before_new(set, &i.target)?,
            false => h.before(set, b, &i.target).await?,
        })
    }
    i.resume = true;
    (p.report)(offset);
    copy(a, &i.source, b, &temp, offset, p).await?;
    let left = b.stat(&temp).await.ok().flatten();
    if let Some(s) = &left
        && s.size != i.size
    {
        // The source may have grown meanwhile, like a log file
        let source = a.stat(&i.source).await?.map_or(0, |s| s.size);
        if s.size < source.min(i.size) {
            bail!(t!("The copy is incomplete: {0} of {1} bytes.", s.size, i.size))
        }
        i.size = s.size
    }
    let dated = keep_time && i.modified > 0 && b.set_modified(&temp, i.modified).await.is_ok();
    if temp != i.target {
        b.rename(&temp, &i.target).await?
    }
    if let (Some((h, _)), Some(m)) = (keep, i.kept) {
        // Some servers tell no times, so remember the content to recognise it later
        let sum = match a.is_local() && i.size <= MAX_FILE {
            true => tokio::fs::read(&i.source).await.ok().map(|b| hash(&b)),
            false => None,
        };
        let is = left.map(|s| Was { hash: sum, modified: if dated { i.modified } else { s.modified }, ..s.into() });
        h.finish(m, Some(is.unwrap_or(Was { size: i.size, ..Default::default() })))?
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Change {
    /// "new", "changed", or "extra" for something that only exists at the target.
    pub kind: &'static str,
    /// Path below the compared folders.
    pub name: String,
    pub source: String,
    pub target_dir: String,
    pub target: String,
    pub dir: bool,
    pub size: u64,
    pub modified: u64,
    pub old_modified: u64,
}
/// What it takes to make folder `y` contain what folder `x` contains.
pub async fn compare(a: &Fs, x: &str, b: &Fs, y: &str, stop: &CancellationToken) -> Result<Vec<Change>> {
    let mut out = vec![];
    let mut todo = vec![(x.to_string(), y.to_string(), String::new())];
    while let Some((x, y, at)) = todo.pop() {
        if stop.is_cancelled() {
            bail!(t!("Stopped."))
        }
        let (from, to) = tokio::try_join!(a.list(&x), b.list(&y))?;
        let mut to: HashMap<String, Entry> = to.into_iter().map(|e| (key(b, &e.name), e)).collect();
        for e in from.into_iter().filter(|e| !e.link) {
            let target = b.join(&y, &e.name);
            let saved = target.rsplit(['/', '\\']).next().unwrap_or(&e.name).to_string();
            let old = to.remove(&key(b, &saved));
            let name = format!("{at}{}", e.name);
            let kind = match &old {
                None => "new",
                Some(o) if o.link || o.dir != e.dir => continue,
                Some(o) if e.dir => {
                    todo.push((e.path, o.path.clone(), format!("{name}/")));
                    continue;
                }
                Some(o) if o.size != e.size || e.modified > o.modified + 2 => "changed",
                _ => continue,
            };
            out.push(Change {
                kind,
                name,
                source: e.path,
                target_dir: y.clone(),
                target,
                dir: e.dir,
                size: if e.dir { 0 } else { e.size },
                modified: e.modified,
                old_modified: old.map_or(0, |o| o.modified),
            })
        }
        out.extend(to.into_values().filter(|e| !e.link).map(|e| Change {
            kind: "extra",
            name: format!("{at}{}", e.name),
            source: String::new(),
            target_dir: y.clone(),
            target: e.path,
            dir: e.dir,
            size: if e.dir { 0 } else { e.size },
            modified: 0,
            old_modified: e.modified,
        }))
    }
    out.sort_by_key(|c| (c.kind == "extra", c.name.to_lowercase()));
    Ok(out)
}

#[cfg(test)]
mod tests;
