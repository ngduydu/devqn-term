//! Our own JSON, electerm bookmarks and plain CSV.
use super::{Imported, kind_of, port};
use crate::store::{Document, Kind, Node};
use anyhow::{Context, Result};
use serde_json::Value;

pub fn json(text: &str, out: &mut Imported) -> Result<()> {
    let v: Value = serde_json::from_str(text)?;
    if v.get("Sessions").is_some() {
        out.nodes = serde_json::from_value::<Document>(v)?.sessions;
        out.count = Node::count(&out.nodes);
        return Ok(());
    }
    let list =
        v.get("bookmarks").and_then(Value::as_array).with_context(|| t!("This file format is not supported."))?;
    let empty = vec![];
    let groups = v.get("bookmarkGroups").and_then(Value::as_array).unwrap_or(&empty);
    for b in list {
        let get = |k: &str| b.get(k).map_or(String::new(), |x| x.as_str().map_or_else(|| x.to_string(), Into::into));
        let id = get("id");
        let group = groups
            .iter()
            .find(|g| g["bookmarkIds"].as_array().is_some_and(|a| a.iter().any(|x| x == id.as_str())))
            .and_then(|g| g["title"].as_str())
            .filter(|t| *t != "default")
            .unwrap_or("");
        let kind = if get("type").is_empty() { Some(Kind::Ssh) } else { kind_of(&get("type")) };
        out.add([group], kind, &get("title"), &get("host"), port(&get("port")), &get("username"));
    }
    Ok(())
}

/// The first row names the columns: name, host, port, user, protocol, folder, note. Only host is required.
pub fn csv(text: &str, out: &mut Imported) -> Result<()> {
    let first = text.lines().next().unwrap_or("");
    let sep = [',', ';', '\t'].into_iter().max_by_key(|c| first.matches(*c).count()).unwrap_or(',');
    let mut rows = rows(text, sep).into_iter();
    let head: Vec<String> = rows.next().unwrap_or_default().iter().map(|h| h.trim().to_lowercase()).collect();
    let col = |names: &[&str]| head.iter().position(|h| names.contains(&h.as_str()));
    let host = col(&["host", "hostname", "address", "ip", "server"])
        .with_context(|| t!("The first row of the CSV file must name its columns, including \"host\"."))?;
    let (name, prt, user, proto, folder, note) = (
        col(&["name", "title", "label"]),
        col(&["port"]),
        col(&["user", "username", "login"]),
        col(&["protocol", "type", "kind"]),
        col(&["folder", "group", "path"]),
        col(&["note", "notes", "comment", "description"]),
    );
    for r in rows.filter(|r| r.iter().any(|c| !c.trim().is_empty())) {
        let get = |i: Option<usize>| i.and_then(|i| r.get(i)).map_or("", String::as_str);
        let kind = if get(proto).trim().is_empty() {
            Some(if port(get(prt)) == 3389 { Kind::Rdp } else { Kind::Ssh })
        } else {
            kind_of(get(proto))
        };
        if let Some(n) =
            out.add(get(folder).split(['/', '\\']), kind, get(name), get(Some(host)), port(get(prt)), get(user))
        {
            n.note = get(note).trim().into()
        }
    }
    Ok(())
}

fn rows(text: &str, sep: char) -> Vec<Vec<String>> {
    let (mut all, mut row, mut cell, mut quoted) = (vec![], vec![], String::new(), false);
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => {
                cell.push('"');
                it.next();
            }
            '"' => quoted = !quoted,
            c if c == sep && !quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                all.push(std::mem::take(&mut row))
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        all.push(row)
    }
    all
}
