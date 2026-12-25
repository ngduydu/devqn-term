//! Đọc danh sách phiên người dùng đã lưu trong MobaXterm.ini hoặc .mxtsessions.
//! Chỉ đọc các mục [Bookmarks*], không đụng tới mục mật khẩu.
use std::{fs, path::{Path, PathBuf}, time::SystemTime};
use serde::Serialize;
use crate::store::{Kind, Node};

pub struct Imported { pub nodes: Vec<Node>, pub count: usize, pub skipped: usize }

#[derive(Serialize)]
pub struct Candidate { pub path: String, pub modified: u64, pub sessions: usize }

/// File Moba mới sửa nhất. Bản portable cũng có thể ghi vào %APPDATA%, khi đó file cạnh exe là bản cũ.
pub fn find(dirs: &[PathBuf]) -> Option<Candidate> {
    dirs.iter().filter_map(|d| {
        let p = d.join("MobaXterm.ini");
        let modified = fs::metadata(&p).ok()?.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs();
        let sessions = import_file(&p).ok()?.count;
        (sessions > 0).then(|| Candidate { path: p.display().to_string(), modified, sessions })
    }).max_by_key(|c| c.modified)
}

pub fn import_file(path: &Path) -> std::io::Result<Imported> {
    let b = fs::read(path)?;
    let text = String::from_utf8(b).unwrap_or_else(|e| e.into_bytes().iter().map(|&c| c as char).collect());
    Ok(import(text.trim_start_matches('\u{feff}')))
}

pub fn import(text: &str) -> Imported {
    let mut out = Imported { nodes: vec![], count: 0, skipped: 0 };
    let (mut inside, mut folder) = (false, String::new());
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') { inside = line.to_ascii_lowercase().starts_with("[bookmarks"); folder.clear(); continue }
        if !inside || line.starts_with("ImgNum=") { continue }
        if let Some(f) = line.strip_prefix("SubRep=") { folder = f.into(); continue }
        // Tên=#109#0%host%22%user%...
        let Some(at) = line.find("=#").or_else(|| line.find("= #")) else { continue };
        let name = line[..at].trim();
        let f: Vec<&str> = line[at + 1..].trim().splitn(4, '#').nth(2).unwrap_or("").split('%').collect();
        let kind = match f.first() { Some(&"0") => Kind::Ssh, Some(&"4") => Kind::Rdp, _ => { out.skipped += 1; continue } };
        if f.len() < 4 || f[1].trim().is_empty() || name.is_empty() { out.skipped += 1; continue }
        let user = f[3].trim();
        let user = if user.starts_with(['<', '[']) { "" } else { user };
        let port = f[2].parse().ok().filter(|p| *p > 0).unwrap_or(if kind == Kind::Rdp { 3389 } else { 22 });
        let mut list = &mut out.nodes;
        for part in folder.split('\\').map(str::trim).filter(|p| !p.is_empty()) {
            let i = list.iter().position(|n| n.kind == Kind::Folder && n.name == part).unwrap_or_else(|| { list.push(Node::folder(part)); list.len() - 1 });
            list = &mut list[i].children;
        }
        list.push(Node::new(kind, name, f[1].trim(), port, user));
        out.count += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::merge;

    const INI: &str = "[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\nweb=#109#0%1.1.1.1%2222%root%%-1#MobaFont%10#0#\r\n[Bookmarks_1]\r\nSubRep=work\\win\r\n12 - Phòng= #91#4%2.2.2.2%3399%<default>%0#\r\nftp=#130#6%3.3.3.3%21%x%#\r\n[Passwords]\r\nroot@1=#109#0%bimat%22%bimat%\r\n";

    #[test]
    fn imports_nested_and_never_reads_passwords() {
        let r = import(INI);
        assert_eq!((r.count, r.skipped), (2, 1));
        assert_eq!((r.nodes[0].port, r.nodes[0].user.as_str()), (2222, "root"));
        let w = &r.nodes[1].children[0].children[0];
        assert_eq!((w.kind, w.port, w.user.as_str(), w.name.as_str()), (Kind::Rdp, 3399, "", "12 - Phòng"));
        assert!(!serde_json::to_string(&r.nodes).unwrap().contains("bimat"));
    }

    #[test]
    fn importing_twice_adds_nothing() {
        let mut s = vec![];
        assert_eq!(merge(&mut s, import(INI).nodes), (2, 0));
        assert_eq!(merge(&mut s, import(INI).nodes), (0, 2));
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn finds_newest_and_reads_ansi() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(a.path().join("MobaXterm.ini"), INI).unwrap();
        let ansi: Vec<u8> = INI.chars().map(|c| c as u32 as u8).collect();
        fs::write(b.path().join("MobaXterm.ini"), ansi).unwrap();
        let old = SystemTime::now() - std::time::Duration::from_secs(9999);
        fs::File::options().write(true).open(a.path().join("MobaXterm.ini")).unwrap().set_modified(old).unwrap();
        let c = find(&[a.path().into(), b.path().into(), "/khong/co".into()]).unwrap();
        assert!(c.path.starts_with(b.path().to_str().unwrap()));
        assert_eq!(import_file(Path::new(&c.path)).unwrap().nodes[1].children[0].children[0].name, "12 - Phòng");
    }
}
