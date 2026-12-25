//! XML formats: mRemoteNG, Remote Desktop Connection Manager, FileZilla and SecureCRT.
use super::{Imported, kind_of, port};
use crate::store::Kind;
use anyhow::{Result, bail};
use roxmltree::{Document, Node, ParsingOptions};

pub fn read(text: &str, out: &mut Imported) -> Result<()> {
    // FileZilla and RDCMan never use a DTD; leaving it off also blocks entity tricks
    let d = Document::parse_with_options(text, ParsingOptions { allow_dtd: false, ..Default::default() })?;
    let root = d.root_element();
    match root.tag_name().name() {
        "Connections" => {
            if root.attribute("FullFileEncryption").is_some_and(|v| v.eq_ignore_ascii_case("true")) {
                bail!(t!(
                    "This mRemoteNG file is fully encrypted. Turn off full file encryption, save it, then try again."
                ))
            }
            mremote(root, &mut vec![], out)
        }
        "RDCMan" => root.children().for_each(|n| rdcman(n, &mut vec![], out)),
        "FileZilla3" => {
            if let Some(s) = child(root, "Servers") {
                filezilla(s, &mut vec![], out)
            }
        }
        "VanDyke" => root
            .children()
            .filter(|n| n.attribute("name") == Some("Sessions"))
            .for_each(|n| securecrt(n, &mut vec![], out)),
        _ => bail!(t!("This file format is not supported.")),
    }
    Ok(())
}

fn child<'a, 'b>(n: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    n.children().find(|c| c.tag_name().name() == name)
}
fn value<'a>(n: Node<'a, '_>, name: &str) -> &'a str {
    child(n, name).and_then(|c| c.text()).unwrap_or("").trim()
}
fn with_domain(domain: &str, user: &str) -> String {
    if domain.is_empty() || user.is_empty() { user.into() } else { format!("{domain}\\{user}") }
}

fn mremote<'a>(n: Node<'a, '_>, path: &mut Vec<&'a str>, out: &mut Imported) {
    for c in n.children().filter(|c| c.tag_name().name() == "Node") {
        let get = |k: &str| c.attribute(k).unwrap_or("");
        if get("Type") == "Container" {
            path.push(get("Name"));
            mremote(c, path, out);
            path.pop();
            continue;
        }
        let kind = kind_of(get("Protocol"));
        if let Some(x) = out.add(
            path.iter().copied(),
            kind,
            get("Name"),
            get("Hostname"),
            port(get("Port")),
            &with_domain(get("Domain"), get("Username")),
        ) {
            x.note = get("Descr").into();
            x.opt.admin = get("ConnectToConsole").eq_ignore_ascii_case("true")
        }
    }
}

fn rdcman<'a>(n: Node<'a, '_>, path: &mut Vec<&'a str>, out: &mut Imported) {
    let props = child(n, "properties");
    match n.tag_name().name() {
        "file" | "group" => {
            let named = props.map_or("", |p| value(p, "name"));
            path.push(named);
            n.children().for_each(|c| rdcman(c, path, out));
            path.pop();
        }
        "server" => {
            let Some(p) = props else { return };
            let login = child(n, "logonCredentials");
            let get = |k: &str| login.map_or("", |l| value(l, k));
            let set = child(n, "connectionSettings");
            let domain = if matches!(get("domain"), "." | "[server]") { "" } else { get("domain") };
            let shown = if value(p, "displayName").is_empty() { value(p, "name") } else { value(p, "displayName") };
            if let Some(x) = out.add(
                path.iter().copied(),
                Some(Kind::Rdp),
                shown,
                value(p, "name"),
                set.map_or(0, |s| port(value(s, "port"))),
                &with_domain(domain, get("userName")),
            ) {
                x.note = value(p, "comment").into()
            }
        }
        _ => {}
    }
}

fn filezilla<'a>(n: Node<'a, '_>, path: &mut Vec<&'a str>, out: &mut Imported) {
    for c in n.children().filter(Node::is_element) {
        match c.tag_name().name() {
            // The folder name is the text right inside the element
            "Folder" => {
                path.push(c.text().unwrap_or("").trim());
                filezilla(c, path, out);
                path.pop();
            }
            "Server" => {
                let kind = match value(c, "Protocol") {
                    "" | "0" | "3" | "4" | "6" => Some(Kind::Ftp),
                    "1" => Some(Kind::Sftp),
                    _ => None,
                };
                let user = if value(c, "Logontype") == "0" { "anonymous" } else { value(c, "User") };
                if let Some(x) = out.add(
                    path.iter().copied(),
                    kind,
                    value(c, "Name"),
                    value(c, "Host"),
                    port(value(c, "Port")),
                    user,
                ) {
                    x.opt.tls = matches!(value(c, "Protocol"), "3" | "4");
                    x.key_path = value(c, "Keyfile").into();
                    x.note = value(c, "Comments").into()
                }
            }
            _ => {}
        }
    }
}

fn securecrt<'a>(n: Node<'a, '_>, path: &mut Vec<&'a str>, out: &mut Imported) {
    for c in n.children().filter(|c| c.tag_name().name() == "key") {
        let name = c.attribute("name").unwrap_or("");
        let get = |k: &str| c.children().find(|x| x.attribute("name") == Some(k)).and_then(|x| x.text()).unwrap_or("");
        if get("Hostname").is_empty() {
            path.push(name);
            securecrt(c, path, out);
            path.pop();
            continue;
        }
        if name == "Default" {
            continue;
        }
        let (kind, p) = match get("Protocol Name") {
            "Telnet" => (Some(Kind::Telnet), get("Port")),
            "RDP" => (Some(Kind::Rdp), get("Port")),
            p => (kind_of(p), get("[SSH2] Port")),
        };
        out.add(path.iter().copied(), kind, name, get("Hostname"), port(p), get("Username"));
    }
}
