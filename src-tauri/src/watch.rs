//! Watches a folder of this computer and uploads whatever changes, for people who edit here and run there.
//! It only adds and replaces files. Nothing is ever deleted on the server.
use crate::{
    files::Fs,
    history::Action,
    transfer::{Pick, Queue, Rule},
};
use anyhow::{Result, bail};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio_util::sync::CancellationToken;

/// Folders that tools fill by themselves.
const SKIP: [&str; 9] = [".git", ".svn", ".hg", "node_modules", "__pycache__", ".venv", ".idea", ".vs", "$RECYCLE.BIN"];
const MAX: usize = 50_000;

type Stamp = (SystemTime, u64);
type Files = HashMap<PathBuf, Stamp>;

/// Files that editors and downloads leave behind while they work.
fn temporary(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with("~$")
        || n.starts_with(".#")
        || n.ends_with('~')
        || [".tmp", ".part", ".swp", ".swx", ".crdownload"].iter().any(|e| n.ends_with(e))
}

/// Every file below `root`. Links are not followed.
fn scan(root: &Path) -> Result<Files> {
    let (mut out, mut todo) = (Files::new(), vec![root.to_path_buf()]);
    while let Some(d) = todo.pop() {
        let list = match std::fs::read_dir(&d) {
            Ok(l) => l,
            // Only the root has to exist; others may vanish or be closed to us
            Err(e) if d == root => bail!(t!("Cannot open {0}: {1}", root.display(), e)),
            Err(_) => continue,
        };
        for e in list.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            // On Windows this does not touch the file again
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                if !SKIP.contains(&name.as_str()) {
                    todo.push(e.path())
                }
            } else if m.is_file() && !temporary(&name) {
                out.insert(e.path(), (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()));
                if out.len() > MAX {
                    bail!(t!("This folder has more than {0} files. Watch a smaller one.", MAX))
                }
            }
        }
    }
    Ok(out)
}
async fn look(root: &Path) -> Result<Files> {
    let root = root.to_path_buf();
    tokio::task::spawn_blocking(move || scan(&root)).await?
}

pub struct Job {
    pub root: PathBuf,
    pub tab: String,
    /// Folder on the server that matches `root`.
    pub target: String,
}

/// Watches until `stop`. `problem` gets a message when uploading starts to fail and an empty one when it works again.
pub async fn start(
    queue: Arc<Queue>,
    job: Job,
    stop: CancellationToken,
    problem: impl Fn(String) + Send + 'static,
) -> Result<()> {
    let mut sent = look(&job.root).await?;
    tokio::spawn(async move {
        let mut last = sent.clone();
        let (mut known, mut told) = (HashSet::new(), String::new());
        loop {
            tokio::select! { _ = tokio::time::sleep(Duration::from_millis(1500)) => {}, _ = stop.cancelled() => return }
            let r = async {
                let now = look(&job.root).await?;
                // Upload a file once it has stayed the same for one round, so nothing half written goes out
                let ready: Vec<PathBuf> = now
                    .iter()
                    .filter(|(p, s)| sent.get(*p) != Some(s) && last.get(*p) == Some(s))
                    .map(|(p, _)| p.clone())
                    .collect();
                last = now;
                let batch = queue.new_batch();
                for p in ready {
                    if stop.is_cancelled() {
                        break;
                    }
                    if upload(&queue, &job, &p, &mut known, batch).await? {
                        sent.insert(p.clone(), last[&p]);
                    }
                }
                // Forget deleted files, so they are uploaded if they come back
                sent.retain(|p, _| last.contains_key(p));
                anyhow::Ok(())
            }
            .await;
            let why = r.err().map(|e| format!("{e:#}")).unwrap_or_default();
            if why != told {
                known.clear();
                problem(why.clone());
                told = why
            }
        }
    });
    Ok(())
}

/// Queues one file. False if an earlier version of it is still on its way.
async fn upload(queue: &Arc<Queue>, job: &Job, file: &Path, known: &mut HashSet<String>, batch: u64) -> Result<bool> {
    let inside = file.strip_prefix(&job.root)?;
    let to = queue.fs(&job.tab).await?;
    let mut dir = job.target.clone();
    for part in inside.parent().into_iter().flat_map(Path::components) {
        dir = to.join(&dir, &part.as_os_str().to_string_lossy());
        if !known.contains(&dir) {
            if make(&to, &dir).await? {
                queue.made(batch, &job.tab, &dir, Action::Auto)
            }
            known.insert(dir.clone());
        }
    }
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if queue.busy_with(&job.tab, &to.join(&dir, &name)) {
        return Ok(false);
    }
    let pick = Pick { path: file.to_string_lossy().into_owned(), name, dir: false, to: None };
    match queue.add_as("", &job.tab, vec![pick], &dir, Rule::Replace, Action::Auto, batch).await {
        // Deleted between looking and uploading
        Err(_) if !file.exists() => Ok(true),
        r => r.map(|_| true),
    }
}
/// Creates a folder if it is missing. True if it did.
async fn make(to: &Fs, dir: &str) -> Result<bool> {
    let new = !to.exists(dir).await?;
    if new {
        to.mkdir(dir).await?
    }
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, sync::Mutex};

    async fn until(f: impl Fn() -> bool) {
        for _ in 0..200 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await
        }
        panic!("did not happen")
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn uploads_only_what_changes() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        fs::create_dir_all(a.join("node_modules")).unwrap();
        fs::create_dir(&b).unwrap();
        fs::write(a.join("old.txt"), "old").unwrap();
        let online = Arc::new(Mutex::new(true));
        let o = online.clone();
        let q = Queue::new(Arc::new(move |_| {
            let on = *o.lock().unwrap();
            Box::pin(async move { on.then_some(Fs::Local) })
        }));
        let (stop, said) = (CancellationToken::new(), Arc::new(Mutex::new(vec![])));
        let s = said.clone();
        let job = Job { root: a.clone(), tab: "s".into(), target: b.to_str().unwrap().into() };
        start(q, job, stop.clone(), move |m| s.lock().unwrap().push(m)).await.unwrap();

        fs::create_dir_all(a.join("x/y")).unwrap();
        fs::write(a.join("x/y/new.txt"), "1").unwrap();
        fs::write(a.join("node_modules/m.js"), "1").unwrap();
        fs::write(a.join("a.tmp"), "1").unwrap();
        let read = |p: &str| fs::read_to_string(b.join(p)).unwrap_or_default();
        until(|| read("x/y/new.txt") == "1").await;
        fs::write(a.join("x/y/new.txt"), "second").unwrap();
        until(|| read("x/y/new.txt") == "second").await;

        // Offline: says so once, and catches up afterwards
        *online.lock().unwrap() = false;
        fs::write(a.join("old.txt"), "changed").unwrap();
        until(|| said.lock().unwrap().len() == 1).await;
        tokio::time::sleep(Duration::from_secs(4)).await;
        *online.lock().unwrap() = true;
        until(|| read("old.txt") == "changed").await;
        until(|| said.lock().unwrap().len() == 2).await;
        assert!(said.lock().unwrap()[1].is_empty() && !said.lock().unwrap()[0].is_empty());

        // Deleting here never deletes there
        fs::remove_file(a.join("old.txt")).unwrap();
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert_eq!(read("old.txt"), "changed");
        assert!(!b.join("node_modules").exists() && !b.join("a.tmp").exists());
        stop.cancel();
    }
}
