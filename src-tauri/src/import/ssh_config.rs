//! OpenSSH client configuration.
use super::{Imported, port};
use crate::store::Kind;

fn words(line: &str) -> Option<(String, Vec<String>)> {
    let l = line.trim();
    if l.is_empty() || l.starts_with('#') {
        return None;
    }
    let (k, v) = l.split_once(|c: char| c.is_whitespace() || c == '=')?;
    let v = v.trim_start_matches(|c: char| c.is_whitespace() || c == '=');
    // Quotes group words: IdentityFile "C:\My Keys\id"
    let (mut out, mut cur, mut quoted) = (vec![], String::new(), false);
    for c in v.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur))
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur)
    }
    Some((k.to_ascii_lowercase(), out))
}

pub fn looks_like(text: &str) -> bool {
    text.lines().filter_map(words).any(|(k, v)| k == "host" && !v.is_empty())
}

/// The first value wins, as in ssh itself; `Host *` blocks supply defaults.
pub fn read(text: &str, out: &mut Imported) {
    type Block = (Vec<String>, Vec<(String, String)>);
    let mut blocks: Vec<Block> = vec![(vec!["*".into()], vec![])];
    for (k, v) in text.lines().filter_map(words) {
        match k.as_str() {
            "host" => blocks.push((v, vec![])),
            "match" => blocks.push((vec![], vec![])),
            _ => {
                if let (Some(b), Some(x)) = (blocks.last_mut(), v.into_iter().next()) {
                    b.1.push((k, x))
                }
            }
        }
    }
    let names: Vec<String> =
        blocks.iter().flat_map(|b| &b.0).filter(|n| !n.contains(['*', '?', '!'])).cloned().collect();
    let mut jumps = vec![];
    for name in &names {
        let get = |key: &str| {
            blocks
                .iter()
                .filter(|b| matches(&b.0, name))
                .flat_map(|b| &b.1)
                .find(|(k, _)| k == key)
                .map_or("", |(_, v)| v.as_str())
        };
        let host = if get("hostname").is_empty() { name.clone() } else { get("hostname").replace("%h", name) };
        let key = match get("identityfile").strip_prefix("~/") {
            Some(r) => dirs::home_dir().unwrap_or_default().join(r).display().to_string(),
            None => get("identityfile").to_string(),
        };
        if let Some(n) = out.add([], Some(Kind::Ssh), name, &host, port(get("port")), get("user")) {
            n.key_path = key;
            n.opt.x11 = get("forwardx11").eq_ignore_ascii_case("yes");
            n.opt.startup = get("remotecommand").into();
        }
        let j = get("proxyjump");
        if !j.is_empty() && !j.eq_ignore_ascii_case("none") {
            jumps.push((name.clone(), j.split(',').next_back().unwrap_or(j).to_string()))
        }
    }
    // Link jump hosts that are sessions themselves
    for (name, jump) in jumps {
        let alias = jump.rsplit('@').next().unwrap_or(&jump).to_string();
        let id = out.nodes.iter().find(|n| n.name == alias).map(|n| n.id.clone());
        if let (Some(id), Some(n)) = (id, out.nodes.iter_mut().find(|n| n.name == name)) {
            n.opt.jump = id
        }
    }
}

fn matches(patterns: &[String], name: &str) -> bool {
    let hit = |p: &str| glob(p.as_bytes(), name.as_bytes());
    patterns.iter().any(|p| !p.starts_with('!') && hit(p))
        && !patterns.iter().any(|p| p.strip_prefix('!').is_some_and(hit))
}
fn glob(p: &[u8], s: &[u8]) -> bool {
    match (p.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => glob(&p[1..], s) || (!s.is_empty() && glob(p, &s[1..])),
        (Some(b'?'), Some(_)) => glob(&p[1..], &s[1..]),
        (Some(a), Some(b)) if a == b => glob(&p[1..], &s[1..]),
        _ => false,
    }
}
