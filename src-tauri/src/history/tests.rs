use super::*;
use crate::transfer::{Pick, Queue, Rule};
use std::{fs, time::Duration};

struct World {
    dir: tempfile::TempDir,
    h: Arc<History>,
    q: Arc<Queue>,
}
impl World {
    /// This computer plays the server, under the tab id "s".
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for d in ["here/a", "server/a"] {
            fs::create_dir_all(dir.path().join(d)).unwrap()
        }
        let h = History::open(dir.path());
        h.set_key(Some([7; 32]));
        let q = Queue::new(Arc::new(|_| Box::pin(async { Some(Fs::Local) })));
        q.remember_in(h.clone(), Arc::new(|_| Some(("ssh:u@h:22".into(), "web".into()))));
        Self { dir, h, q }
    }
    fn p(&self, name: &str) -> String {
        self.dir.path().join(name).to_str().unwrap().into()
    }
    fn write(&self, name: &str, text: &str) {
        fs::write(self.p(name), text).unwrap()
    }
    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.p(name)).ok()
    }
    async fn upload(&self, names: &[(&str, bool)]) -> Set {
        let picks = names
            .iter()
            .map(|(n, dir)| Pick { path: self.p(&format!("here/{n}")), name: n.to_string(), dir: *dir, to: None })
            .collect();
        self.q.add("", "s", picks, &self.p("server"), Rule::Replace).await.unwrap();
        for _ in 0..500 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            let s = self.h.sets().into_iter().next();
            if let Some(s) = s.filter(|s| s.items.iter().all(|i| i.after.is_some())) {
                tokio::time::sleep(Duration::from_millis(30)).await;
                return s;
            }
        }
        panic!("the upload did not finish")
    }
    async fn undo(&self, id: u64) -> Report {
        let all: Vec<usize> = (0..self.h.set(id).unwrap().items.len()).collect();
        self.h.undo(id, &all, &[], &Fs::Local).await.unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_is_undone_and_done_again() {
    let w = World::new();
    w.write("server/a/old.txt", "old");
    w.write("server/a/other.txt", "not touched");
    w.write("here/a/old.txt", "new content");
    w.write("here/a/more.txt", "more");
    fs::create_dir(w.p("here/a/sub")).unwrap();
    w.write("here/a/sub/x.txt", "x");
    let s = w.upload(&[("a", true)]).await;
    assert_eq!(w.read("server/a/old.txt").unwrap(), "new content");
    assert_eq!(s.items.len(), 4); // three files and the folder

    let r = w.undo(s.head.id).await;
    assert_eq!((r.done, r.errors.len()), (4, 0), "{:?}", r.errors);
    assert_eq!(w.read("server/a/old.txt").unwrap(), "old");
    assert_eq!(w.read("server/a/other.txt").unwrap(), "not touched");
    assert!(w.read("server/a/more.txt").is_none() && !Path::new(&w.p("server/a/sub")).exists());
    assert!(w.h.set(s.head.id).unwrap().items.iter().all(|i| i.undone));

    let r = w.undo(r.set.unwrap()).await;
    assert_eq!((r.done, r.errors.len()), (4, 0), "{:?}", r.errors);
    assert_eq!(w.read("server/a/old.txt").unwrap(), "new content");
    assert_eq!(w.read("server/a/sub/x.txt").unwrap(), "x");
    // Back again, so the first undo can be repeated
    assert!(w.h.set(s.head.id).unwrap().items.iter().all(|i| !i.undone));
    assert_eq!(w.undo(s.head.id).await.done, 4);
    assert_eq!(w.read("server/a/old.txt").unwrap(), "old");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_work_of_others_is_never_overwritten() {
    let w = World::new();
    w.write("server/1.txt", "one");
    w.write("server/2.txt", "two");
    w.write("here/1.txt", "ONE!");
    w.write("here/2.txt", "TWO!");
    let s = w.upload(&[("1.txt", false), ("2.txt", false)]).await;
    let first = s.items.iter().position(|i| i.path.ends_with("1.txt")).unwrap();
    w.write("server/1.txt", "a colleague"); // another size
    assert_eq!(w.h.check(s.head.id, &Fs::Local).await.unwrap()[first], Check::Changed);
    let r = w.undo(s.head.id).await;
    assert_eq!((r.done, r.errors.len()), (1, 1));
    assert_eq!(w.read("server/1.txt").unwrap(), "a colleague");
    assert_eq!(w.read("server/2.txt").unwrap(), "two");
    // Only when asked to, and even then the colleague's version can be brought back
    let r = w.h.undo(s.head.id, &[first], &[first], &Fs::Local).await.unwrap();
    assert_eq!(w.read("server/1.txt").unwrap(), "one");
    w.undo(r.set.unwrap()).await;
    assert_eq!(w.read("server/1.txt").unwrap(), "a colleague");
}

#[tokio::test(flavor = "multi_thread")]
async fn same_size_and_no_times_still_shows_a_change() {
    let w = World::new();
    w.write("server/1.txt", "one");
    w.write("here/1.txt", "ONE");
    let s = w.upload(&[("1.txt", false)]).await;
    // Like FTP, which often tells no time
    let mut i = w.h.inner.lock().unwrap();
    if let Some(Some(a)) = &mut i.sets.get_mut(&s.head.id).unwrap().items[0].after {
        a.modified = 0
    }
    drop(i);
    assert_eq!(w.h.check(s.head.id, &Fs::Local).await.unwrap(), [Check::Ok]);
    w.write("server/1.txt", "0ne");
    assert_eq!(w.h.check(s.head.id, &Fs::Local).await.unwrap(), [Check::Changed]);
}

#[tokio::test(flavor = "multi_thread")]
async fn deleted_folders_come_back() {
    let w = World::new();
    fs::create_dir_all(w.p("server/a/b/empty")).unwrap();
    w.write("server/a/1.txt", "one");
    w.write("server/a/b/2.txt", "two");
    #[cfg(unix)]
    fs::set_permissions(w.p("server/a/1.txt"), std::os::unix::fs::PermissionsExt::from_mode(0o750)).unwrap();
    let picks = [(w.p("server/a"), true)];
    assert!(w.h.delete(&Fs::Local, "p", "web", &picks, false).await.unwrap().is_empty());
    assert!(!Path::new(&w.p("server/a")).exists());
    let id = w.h.sets()[0].head.id;
    let r = w.undo(id).await;
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(w.read("server/a/1.txt").unwrap(), "one");
    assert_eq!(w.read("server/a/b/2.txt").unwrap(), "two");
    assert!(Path::new(&w.p("server/a/b/empty")).is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(w.p("server/a/1.txt")).unwrap().permissions().mode() & 0o777, 0o750);
        // A link cannot be kept, so nothing happens before the person agrees
        std::os::unix::fs::symlink("1.txt", w.p("server/a/link")).unwrap();
        assert_eq!(w.h.delete(&Fs::Local, "p", "web", &picks, false).await.unwrap(), [w.p("server/a/link")]);
        assert_eq!(w.read("server/a/1.txt").unwrap(), "one");
        w.h.delete(&Fs::Local, "p", "web", &picks, true).await.unwrap();
        assert!(!Path::new(&w.p("server/a")).exists());
        let r = w.undo(w.h.sets()[0].head.id).await;
        assert_eq!(r.errors.len(), 1);
        assert_eq!(w.read("server/a/b/2.txt").unwrap(), "two");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn renames_go_back() {
    let w = World::new();
    w.write("server/new", "x");
    let set = w.h.begin(Action::Rename, "p", "web", None);
    w.h.created(set, &w.p("server/new"), Some(&w.p("server/old")), Was::default()).unwrap();
    let r = w.undo(set).await;
    assert_eq!(w.read("server/old").unwrap(), "x");
    w.undo(r.set.unwrap()).await;
    assert_eq!(w.read("server/new").unwrap(), "x");
    // The old name is taken
    w.write("server/old", "y");
    assert_eq!(w.undo(set).await.errors.len(), 1);
    assert_eq!(w.read("server/old").unwrap(), "y");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_in_the_middle_can_be_undone() {
    let w = World::new();
    w.write("server/1.txt", "one");
    let set = w.h.begin(Action::Upload, "p", "web", None);
    w.h.before(set, &Fs::Local, &w.p("server/1.txt")).await.unwrap();
    w.write("server/1.txt", "ON"); // half written, then the app is gone
    let file = w.dir.path().join(format!("history/sets/{set}.jsonl"));
    fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(b"\n{\"After\":[0,{\"si").unwrap();

    let h = History::open(w.dir.path());
    h.set_key(Some([7; 32]));
    assert_eq!(h.check(set, &Fs::Local).await.unwrap(), [Check::Ok]);
    h.undo(set, &[0], &[], &Fs::Local).await.unwrap();
    assert_eq!(w.read("server/1.txt").unwrap(), "one");
    let h = History::open(w.dir.path());
    assert!(h.set(set).unwrap().items[0].undone);
}

#[tokio::test]
async fn contents_are_encrypted_shared_and_pruned() {
    let w = World::new();
    w.write("server/1.txt", "DB_PASSWORD=hunter2");
    w.write("server/2.txt", "DB_PASSWORD=hunter2");
    let mut ids = vec![];
    for n in ["1.txt", "2.txt"] {
        let set = w.h.begin(Action::Edit, "p", "web", None);
        w.h.before(set, &Fs::Local, &w.p(&format!("server/{n}"))).await.unwrap();
        ids.push(set)
    }
    let blobs: Vec<_> = w.h.blobs().collect();
    assert_eq!(blobs.len(), 1);
    assert!(!fs::read(&blobs[0].0).unwrap().windows(7).any(|x| x == b"hunter2"));
    let h = w.h.set(ids[0]).unwrap().items[0].before.clone().unwrap().hash.unwrap();
    assert_eq!(w.h.content(&h).unwrap(), b"DB_PASSWORD=hunter2");
    // The wrong key, or a damaged file, must never reach a server
    let other = History::open(w.dir.path());
    other.set_key(Some([8; 32]));
    assert!(other.content(&h).is_err());

    let old = SystemTime::now() - Duration::from_secs(3600);
    fs::File::options().write(true).open(&blobs[0].0).unwrap().set_modified(old).unwrap();
    w.h.forget(&ids[..1]);
    w.h.prune();
    assert!(w.h.content(&h).is_ok()); // the second set still needs it
    w.h.forget(&ids);
    w.h.prune();
    assert_eq!(w.h.blobs().count(), 0);
}
