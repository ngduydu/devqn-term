//! INI-like formats: MobaXterm, PuTTY, WinSCP, Xshell, Remmina and .rdp files.
use super::{Imported, Values, kind_of, port, split_host, unescape};
use crate::store::Kind;

pub fn pairs(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim()))
}

/// Lines look like `Name=#109#0%host%22%user%...`. Only [Bookmarks*] sections are read, never the password ones.
pub fn moba(text: &str, out: &mut Imported) {
    let (mut inside, mut folder) = (false, "");
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line.to_ascii_lowercase().starts_with("[bookmarks");
            folder = "";
            continue;
        }
        if !inside || line.starts_with("ImgNum=") {
            continue;
        }
        if let Some(f) = line.strip_prefix("SubRep=") {
            folder = f;
            continue;
        }
        let Some(at) = line.find("=#").or_else(|| line.find("= #")) else { continue };
        let f: Vec<&str> = line[at + 1..].trim().splitn(4, '#').nth(2).unwrap_or("").split('%').collect();
        let kind = match f.first() {
            Some(&"0") => Some(Kind::Ssh),
            Some(&"1") => Some(Kind::Telnet),
            Some(&"4") => Some(Kind::Rdp),
            Some(&"5") => Some(Kind::Vnc),
            Some(&"6") => Some(Kind::Ftp),
            Some(&"7") => Some(Kind::Sftp),
            _ => None,
        };
        let get = |i: usize| f.get(i).copied().unwrap_or("").trim();
        // "<default>" and "[saved credential]" are not user names
        out.add(
            folder.split('\\'),
            kind,
            &line[..at],
            get(1),
            port(get(2)),
            if get(3).starts_with(['<', '[']) { "" } else { get(3) },
        );
    }
}

pub fn putty(name: &str, v: &Values, out: &mut Imported) {
    let get = |k: &str| v.get(k).map_or("", String::as_str);
    if name == "Default Settings" && get("HostName").is_empty() {
        return;
    }
    let (user, host) = get("HostName").rsplit_once('@').unwrap_or((get("UserName"), get("HostName")));
    let kind = kind_of(if get("Protocol").is_empty() { "ssh" } else { get("Protocol") });
    if let Some(n) = out.add([], kind, name, host, port(get("PortNumber")), user) {
        n.key_path = get("PublicKeyFile").into()
    }
}

/// Folders are part of the name: `work/web 01`.
pub fn winscp(name: &str, v: &Values, out: &mut Imported) {
    let get = |k: &str| v.get(k).map_or("", String::as_str);
    if name == "Default Settings" {
        return;
    }
    let kind = match get("FSProtocol") {
        "" | "0" | "1" | "2" => Some(Kind::Sftp),
        "5" => Some(Kind::Ftp),
        _ => None,
    };
    let mut path: Vec<&str> = name.split('/').collect();
    let leaf = path.pop().unwrap_or(name);
    if let Some(n) =
        out.add(path, kind, leaf, &unescape(get("HostName")), port(get("PortNumber")), &unescape(get("UserName")))
    {
        n.key_path = unescape(get("PublicKeyFile"));
        n.opt.tls = !matches!(get("Ftps"), "" | "0");
    }
}

/// Splits a file into sections and hands each one with its values to `f`.
fn sections(text: &str, mut f: impl FnMut(&str, &Values)) {
    let (mut name, mut v) = ("", Values::new());
    for l in text.lines().map(str::trim).chain(["[]"]) {
        if let Some(n) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            if !name.is_empty() {
                f(name, &v)
            }
            name = n;
            v.clear()
        } else if let Some((k, x)) = l.split_once('=') {
            v.insert(k.trim().into(), x.trim().into());
        }
    }
}

pub fn winscp_file(text: &str, out: &mut Imported) {
    sections(text, |n, v| {
        if let Some(n) = n.strip_prefix("Sessions\\") {
            winscp(&unescape(n), v, out)
        }
    })
}

/// A registry export of PuTTY, KiTTY or WinSCP.
pub fn reg(text: &str, out: &mut Imported) {
    sections(text, |n, v| {
        let Some((app, name)) = n.split_once("\\Sessions\\") else { return };
        let v = v
            .iter()
            .map(|(k, x)| {
                (
                    k.trim_matches('"').to_string(),
                    match x.strip_prefix("dword:") {
                        Some(h) => u32::from_str_radix(h, 16).unwrap_or(0).to_string(),
                        None => x.trim_matches('"').replace("\\\\", "\\"),
                    },
                )
            })
            .collect();
        if app.contains("WinSCP") { winscp(&unescape(name), &v, out) } else { putty(&unescape(name), &v, out) }
    });
}

pub fn xshell(text: &str, folder: &[&str], name: &str, out: &mut Imported) {
    let mut all = Values::new();
    sections(text, |s, v| {
        for (k, x) in v {
            all.insert(format!("{s}/{k}"), x.clone());
        }
    });
    let get = |k: &str| all.get(k).map_or("", String::as_str);
    out.add(
        folder.iter().copied(),
        kind_of(get("CONNECTION/Protocol")),
        name,
        get("CONNECTION/Host"),
        port(get("CONNECTION/Port")),
        get("CONNECTION:AUTHENTICATION/UserName"),
    );
}

pub fn remmina(text: &str, folder: &[&str], name: &str, out: &mut Imported) {
    let v: Values = pairs(text).map(|(k, v)| (k.into(), v.into())).collect();
    let get = |k: &str| v.get(k).map_or("", String::as_str);
    let (host, p) = split_host(get("server"));
    let user = if get("domain").is_empty() {
        get("username").to_string()
    } else {
        format!("{}\\{}", get("domain"), get("username"))
    };
    let name = if get("name").is_empty() { name } else { get("name") };
    if let Some(n) =
        out.add(folder.iter().copied().chain(get("group").split('/')), kind_of(get("protocol")), name, host, p, &user)
    {
        n.key_path = get("ssh_tunnel_privatekey").into()
    }
}

pub fn rdp(text: &str, folder: &[&str], name: &str, out: &mut Imported) {
    let get = |key: &str| {
        text.lines()
            .filter_map(|l| {
                let mut p = l.trim().splitn(3, ':');
                (p.next()?.eq_ignore_ascii_case(key)).then(|| p.nth(1)).flatten()
            })
            .next()
            .unwrap_or("")
    };
    let (host, mut p) = split_host(get("full address"));
    if p == 0 {
        p = port(get("server port"))
    }
    let user = if get("domain").is_empty() || get("username").contains(['\\', '@']) {
        get("username").to_string()
    } else {
        format!("{}\\{}", get("domain"), get("username"))
    };
    if let Some(n) = out.add(folder.iter().copied(), Some(Kind::Rdp), name, host, p, &user) {
        n.opt.admin = get("administrative session") == "1";
        n.opt.drives = !get("drivestoredirect").is_empty();
        n.opt.printers = get("redirectprinters") == "1";
    }
}
