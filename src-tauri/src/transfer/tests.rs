use super::*;
use std::{fs, path::Path};

fn queue() -> Arc<Queue> {
    Queue::new(Arc::new(|_| Box::pin(async { None })))
}
fn pick(p: &Path, dir: bool) -> Pick {
    Pick { path: p.to_str().unwrap().into(), name: p.file_name().unwrap().to_str().unwrap().into(), dir, to: None }
}
async fn settle(q: &Arc<Queue>) -> BTreeMap<u64, Item> {
    for _ in 0..600 {
        {
            let i = q.inner.lock().unwrap();
            if i.active.is_empty() && i.waiting.is_empty() {
                return i.items.clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await
    }
    panic!("still busy")
}
fn noise(n: usize) -> Vec<u8> {
    (0..n as u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect()
}
fn age(p: &Path, secs: u64) {
    fs::File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn copies_folders_and_keeps_times() {
    let d = tempfile::tempdir().unwrap();
    let (src, to) = (d.path().join("src"), d.path().join("to"));
    fs::create_dir_all(src.join("a/empty")).unwrap();
    fs::create_dir(&to).unwrap();
    for i in 0..30 {
        fs::write(src.join(format!("a/{i}.bin")), noise(i * 20_011)).unwrap()
    }
    age(&src.join("a/3.bin"), 1_600_000_000);
    let q = queue();
    assert_eq!(q.add("", "", vec![pick(&src, true)], to.to_str().unwrap(), Rule::Ask).await.unwrap(), 30);
    assert!(settle(&q).await.values().all(|i| i.state == State::Done && i.done == i.size));
    for i in 0..30 {
        assert!(fs::read(to.join(format!("src/a/{i}.bin"))).unwrap() == noise(i * 20_011))
    }
    assert!(to.join("src/a/empty").is_dir());
    assert_eq!(fs::read_dir(to.join("src/a")).unwrap().count(), 31); // no .part left
    let t = fs::metadata(to.join("src/a/3.bin")).unwrap().modified();
    assert_eq!(crate::files::secs(t), 1_600_000_000);
    assert!(q.add("", "", vec![pick(&src, true)], src.join("a").to_str().unwrap(), Rule::Ask).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn existing_files_follow_the_answer() {
    let d = tempfile::tempdir().unwrap();
    let to = d.path().join("to");
    fs::create_dir(&to).unwrap();
    let f = d.path().join("a.tar.gz");
    fs::write(&f, "new text").unwrap();
    let there = to.join("a.tar.gz");
    let q = queue();
    for (rule, old, time, want) in [
        (Rule::Replace, "old", 1, "new text"),
        (Rule::Skip, "old", 1, "old"),
        (Rule::Newer, "old", 1, "new text"),
        (Rule::Newer, "old", 4_000_000_000, "old"),
        (Rule::Resume, "new", 1, "new text"),
        (Rule::Resume, "longer than the source", 1, "longer than the source"),
        (Rule::Rename, "old", 1, "old"),
    ] {
        fs::write(&there, old).unwrap();
        age(&there, time);
        q.add("", "", vec![pick(&f, false)], to.to_str().unwrap(), Rule::Ask).await.unwrap();
        let id = *q.inner.lock().unwrap().items.last_key_value().unwrap().0;
        assert_eq!(settle(&q).await[&id].state, State::Asking);
        q.resolve(&[id], rule);
        settle(&q).await;
        assert_eq!(fs::read_to_string(&there).unwrap(), want, "{rule:?}");
    }
    assert_eq!(fs::read_to_string(to.join("a (2).tar.gz")).unwrap(), "new text");
}

#[tokio::test(flavor = "multi_thread")]
async fn stops_and_continues() {
    let d = tempfile::tempdir().unwrap();
    let to = d.path().join("to");
    fs::create_dir(&to).unwrap();
    let f = d.path().join("big.bin");
    let data = noise(24_000_000);
    fs::write(&f, &data).unwrap();
    let q = queue();
    q.configure(3, 20_000_000, true);
    q.add("", "", vec![pick(&f, false)], to.to_str().unwrap(), Rule::Ask).await.unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    q.pause(true);
    tokio::time::sleep(Duration::from_millis(300)).await;
    q.changes();
    let i = q.inner.lock().unwrap().items.values().next().unwrap().clone();
    assert!(i.state == State::Waiting && i.done > 4_000_000 && i.done < 20_000_000, "{i:?}");
    assert!(!to.join("big.bin").exists() && to.join("big.bin.part").exists());
    q.configure(3, 0, true);
    q.pause(false);
    assert_eq!(settle(&q).await[&i.id].state, State::Done);
    assert!(fs::read(to.join("big.bin")).unwrap() == data);

    // Removing an unfinished download deletes its partial file
    fs::remove_file(to.join("big.bin")).unwrap();
    q.configure(3, 10_000_000, true);
    q.add("", "", vec![pick(&f, false)], to.to_str().unwrap(), Rule::Ask).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let id = *q.inner.lock().unwrap().active.keys().next().unwrap();
    q.remove(&[id]).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn compares_folders() {
    let d = tempfile::tempdir().unwrap();
    let (x, y) = (d.path().join("x"), d.path().join("y"));
    for p in ["x/same", "x/only", "y/same", "y/old"] {
        fs::create_dir_all(d.path().join(p)).unwrap()
    }
    for (p, text, t) in [
        ("x/a", "1", 100),
        ("y/a", "1", 100),
        ("x/same/b", "2", 200),
        ("y/same/b", "1", 100),
        ("x/same/c", "22", 100),
        ("y/same/c", "1", 100),
        ("y/same/z", "1", 100),
    ] {
        fs::write(d.path().join(p), text).unwrap();
        age(&d.path().join(p), t)
    }
    let stop = CancellationToken::new();
    let r = compare(&Fs::Local, x.to_str().unwrap(), &Fs::Local, y.to_str().unwrap(), &stop);
    let r: Vec<_> = r.await.unwrap().into_iter().map(|c| (c.kind, c.name)).collect();
    let want = [("new", "only"), ("changed", "same/b"), ("changed", "same/c"), ("extra", "old"), ("extra", "same/z")];
    assert_eq!(r, want.map(|(a, b)| (a, b.to_string())));
}

#[test]
fn numbers_names() {
    for (a, b) in [("a.tar.gz", "a (2).tar.gz"), ("a", "a (2)"), (".env", ".env (2)"), ("é.txt", "é (2).txt")] {
        assert_eq!(numbered(a, 2), b)
    }
}
