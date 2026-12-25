//! Small servers that share one folder of this computer: HTTP, TFTP and FTP.
//! Read only unless the user allows writing. Nothing outside the folder can be reached.
use anyhow::{Context, Result, bail};
use std::{
    net::{IpAddr, SocketAddr},
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::{
    fs::{self, File},
    io::{AsyncBufReadExt, AsyncReadExt, AsyncSeekExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream, UdpSocket},
    time::timeout,
};
use tokio_util::sync::CancellationToken;

pub struct Share {
    root: PathBuf,
    write: bool,
    /// FTP: the password for any user name. Empty lets everyone in.
    password: String,
    log: Box<dyn Fn(String) + Send + Sync>,
}
impl Share {
    pub fn new(
        dir: &Path,
        write: bool,
        password: String,
        log: impl Fn(String) + Send + Sync + 'static,
    ) -> Result<Arc<Self>> {
        let root = dir.canonicalize().with_context(|| t!("Cannot open {0}", dir.display()))?;
        if !root.is_dir() {
            bail!(t!("Cannot open {0}", dir.display()))
        }
        Ok(Arc::new(Self { root, write, password, log: Box::new(log) }))
    }
    /// Maps a requested path into the folder. Links that lead out of it are refused.
    fn find(&self, path: &str) -> Option<PathBuf> {
        let mut p = self.root.clone();
        for part in path.split(['/', '\\']).filter(|x| !x.is_empty() && *x != ".") {
            // Exactly one plain name: no "..", drive letter or alternate stream
            let mut c = Path::new(part).components();
            if !matches!((c.next(), c.next()), (Some(Component::Normal(_)), None)) || part.contains([':', '\0']) {
                return None;
            }
            p.push(part)
        }
        // A new file does not exist yet, but its folder does
        let real = p.canonicalize().or_else(|_| p.parent().unwrap_or(&p).canonicalize()).ok()?;
        let link = p.symlink_metadata().is_ok_and(|m| m.is_symlink());
        (real.starts_with(&self.root) && !(link && !p.exists())).then_some(p)
    }
    fn log(&self, who: SocketAddr, what: &str) {
        let what: String = what.chars().filter(|c| !c.is_control()).take(200).collect();
        (self.log)(format!("{}  {what}", who.ip().to_canonical()))
    }
}

/// The addresses of this computer that others can probably use.
pub fn addresses() -> Vec<IpAddr> {
    // Connecting a UDP socket sends nothing; it only makes the system choose the outgoing address
    let out = |bind: &str, to: &str| {
        let s = std::net::UdpSocket::bind(bind).ok()?;
        s.connect(to).ok()?;
        Some(s.local_addr().ok()?.ip())
    };
    [out("0.0.0.0:0", "192.0.2.1:9"), out("0.0.0.0:0", "10.255.255.255:9"), out("0.0.0.0:0", "192.168.255.255:9")]
        .into_iter()
        .flatten()
        .filter(|a| !a.is_loopback() && !a.is_unspecified())
        .fold(vec![], |mut v, a| {
            if !v.contains(&a) {
                v.push(a)
            }
            v
        })
}

/// Starts a server and returns its port.
pub async fn start(kind: &str, port: u16, share: Arc<Share>, stop: CancellationToken) -> Result<u16> {
    let busy = |e: std::io::Error| anyhow::anyhow!(t!("Cannot use port {0}: {1}", port, e));
    if kind == "tftp" {
        let s = UdpSocket::bind(("0.0.0.0", port)).await.map_err(busy)?;
        let port = s.local_addr()?.port();
        tokio::spawn(async move {
            tokio::select! { _ = tftp(s, share) => {}, _ = stop.cancelled() => {} }
        });
        return Ok(port);
    }
    let l = TcpListener::bind(("0.0.0.0", port)).await.map_err(busy)?;
    let port = l.local_addr()?.port();
    let is_ftp = kind == "ftp";
    tokio::spawn(async move {
        let serve = async {
            loop {
                let Ok((s, who)) = l.accept().await else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                let (share, stop) = (share.clone(), stop.child_token());
                tokio::spawn(async move {
                    let work = async { if is_ftp { ftp(s, who, share).await } else { http(s, who, share).await } };
                    tokio::select! { _ = work => {}, _ = stop.cancelled() => {} }
                });
            }
        };
        tokio::select! { _ = serve => {}, _ = stop.cancelled() => {} }
    });
    Ok(port)
}

const IDLE: Duration = Duration::from_secs(300);

/// One line without its end. Longer than 8 KB is an attack or a mistake.
async fn line(r: &mut (impl AsyncBufReadExt + Unpin)) -> Result<Option<String>> {
    let mut b = vec![];
    let n = timeout(IDLE, r.take(8192).read_until(b'\n', &mut b)).await??;
    if n == 0 {
        return Ok(None);
    }
    if b.pop() != Some(b'\n') {
        bail!("line too long")
    }
    if b.last() == Some(&b'\r') {
        b.pop();
    }
    Ok(Some(String::from_utf8_lossy(&b).into_owned()))
}

struct Item {
    name: String,
    dir: bool,
    size: u64,
    time: SystemTime,
}
async fn items(dir: &Path) -> Result<Vec<Item>> {
    let (mut v, mut d) = (vec![], fs::read_dir(dir).await?);
    while let Some(e) = d.next_entry().await? {
        // Follows links; broken ones are left out
        let Ok(m) = fs::metadata(e.path()).await else { continue };
        v.push(Item {
            name: e.file_name().to_string_lossy().into_owned(),
            dir: m.is_dir(),
            size: m.len(),
            time: m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        })
    }
    v.sort_by_key(|i| (!i.dir, i.name.to_lowercase()));
    Ok(v)
}
fn stamp(t: SystemTime, format: &str) -> String {
    jiff::Timestamp::try_from(t).map(|t| t.strftime(format).to_string()).unwrap_or_default()
}

// ---- HTTP ----
fn decode(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        let hex = |x: Option<&u8>| x.and_then(|c| (*c as char).to_digit(16));
        match (b[i], hex(b.get(i + 1)), hex(b.get(i + 2))) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3
            }
            (c, ..) => {
                out.push(c);
                i += 1
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
fn mime(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "txt" | "log" | "md" | "sh" | "conf" | "cfg" | "yml" | "yaml" | "ini" | "csv" => "text/plain; charset=utf-8",
        "css" => "text/css",
        "js" => "text/javascript",
        "json" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}
/// `bytes=a-b`, `bytes=a-` or `bytes=-n` as first and last byte.
fn range(h: &str, size: u64) -> Option<(u64, u64)> {
    let (a, b) = h.strip_prefix("bytes=")?.split_once('-')?;
    let (a, b) = match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(a), Ok(b)) => (a, b.min(size.checked_sub(1)?)),
        (Ok(a), _) if b.is_empty() => (a, size.checked_sub(1)?),
        (_, Ok(n)) if a.is_empty() && n > 0 => (size.saturating_sub(n), size.checked_sub(1)?),
        _ => return None,
    };
    (a <= b).then_some((a, b))
}
async fn http(s: TcpStream, who: SocketAddr, share: Arc<Share>) -> Result<()> {
    let _ = s.set_nodelay(true);
    let mut s = BufReader::new(s);
    while let Some(first) = line(&mut s).await? {
        let mut words = first.split(' ');
        let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or("/"));
        let (mut part, mut keep, mut body) = (None, first.ends_with("1.1"), false);
        for n in 0.. {
            let Some(h) = line(&mut s).await? else { return Ok(()) };
            if h.is_empty() {
                break;
            }
            if n > 100 {
                return Ok(());
            }
            let Some((k, v)) = h.split_once(':') else { continue };
            match k.to_ascii_lowercase().as_str() {
                "range" => part = Some(v.trim().to_string()),
                "connection" if v.trim().eq_ignore_ascii_case("close") => keep = false,
                "content-length" => body = v.trim() != "0",
                "transfer-encoding" => body = true,
                _ => {}
            }
        }
        // Bodies are not read, so the connection cannot be used again after one
        keep &= !body;
        let path = decode(target.split(['?', '#']).next().unwrap_or("/"));
        let end = if keep { "" } else { "Connection: close\r\n" };
        let small = |code: &str, extra: &str, kind: &str, text: &str| {
            let head = format!(
                "HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nX-Content-Type-Options: nosniff\r\n{extra}{end}\r\n",
                text.len()
            );
            if method == "HEAD" { head } else { head + text }
        };
        let plain = "text/plain; charset=utf-8";
        let found = share.find(&path);
        let meta = match &found {
            Some(p) => fs::metadata(p).await.ok(),
            None => None,
        };
        let answer = match (method, found, meta) {
            ("GET" | "HEAD", Some(p), Some(m)) if m.is_dir() && !path.ends_with('/') => {
                let last = encode(&p.file_name().unwrap_or_default().to_string_lossy());
                small("301 Moved Permanently", &format!("Location: {last}/\r\n"), plain, "")
            }
            ("GET" | "HEAD", Some(p), Some(m)) if m.is_dir() => {
                let title = escape(&path);
                let mut page = format!(
                    "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width\"><title>{title}</title><style>body{{font:15px system-ui;margin:2em auto;max-width:60em;padding:0 1em}}td{{padding:.25em 1.5em .25em 0}}td+td{{color:#777;white-space:nowrap}}</style><h1>{title}</h1><table>"
                );
                if path.trim_matches('/') != "" {
                    page += "<tr><td><a href=\"../\">../</a>"
                }
                for i in items(&p).await.unwrap_or_default() {
                    let slash = if i.dir { "/" } else { "" };
                    page += &format!(
                        "<tr><td><a href=\"./{}{slash}\">{}{slash}</a><td>{}<td>{}",
                        encode(&i.name),
                        escape(&i.name),
                        if i.dir { String::new() } else { i.size.to_string() },
                        stamp(i.time, "%F %H:%M")
                    );
                }
                small("200 OK", "", "text/html; charset=utf-8", &(page + "</table>"))
            }
            ("GET" | "HEAD", Some(p), Some(m)) => {
                let size = m.len();
                let span = part.as_deref().map(|r| range(r, size));
                if let Some(None) = span {
                    small("416 Range Not Satisfiable", &format!("Content-Range: bytes */{size}\r\n"), plain, "")
                } else if let Ok(mut f) = File::open(&p).await {
                    let (a, b) = span.flatten().unwrap_or((0, size.saturating_sub(1)));
                    let count = if size == 0 { 0 } else { b - a + 1 };
                    let (code, extra) = match span {
                        Some(_) => ("206 Partial Content", format!("Content-Range: bytes {a}-{b}/{size}\r\n")),
                        None => ("200 OK", String::new()),
                    };
                    share.log(who, &format!("{method} {path}"));
                    let head = format!(
                        "HTTP/1.1 {code}\r\nContent-Type: {}\r\nContent-Length: {count}\r\nAccept-Ranges: bytes\r\nX-Content-Type-Options: nosniff\r\n{extra}{end}\r\n",
                        mime(&p)
                    );
                    s.write_all(head.as_bytes()).await?;
                    if method == "GET" {
                        f.seek(std::io::SeekFrom::Start(a)).await?;
                        if tokio::io::copy(&mut f.take(count), &mut s).await? != count {
                            return Ok(());
                        }
                    }
                    s.flush().await?;
                    if !keep {
                        return Ok(());
                    }
                    continue;
                } else {
                    small("403 Forbidden", "", plain, "Forbidden\n")
                }
            }
            ("GET" | "HEAD", ..) => small("404 Not Found", "", plain, "Not found\n"),
            _ => small("405 Method Not Allowed", "Allow: GET, HEAD\r\n", plain, "Only GET is supported\n"),
        };
        share.log(who, &format!("{method} {path} {}", &answer[9..12]));
        s.write_all(answer.as_bytes()).await?;
        s.flush().await?;
        if !keep {
            break;
        }
    }
    Ok(())
}

// ---- TFTP: RFC 1350 with the options of RFC 2347 to 2349 ----
fn tftp_error(code: u16, text: &str) -> Vec<u8> {
    [&[0, 5][..], &code.to_be_bytes(), text.as_bytes(), &[0]].concat()
}
async fn tftp(s: UdpSocket, share: Arc<Share>) -> Result<()> {
    let mut b = vec![0; 2048];
    loop {
        // Windows reports an unreachable client as an error of the shared socket
        let Ok((n, who)) = s.recv_from(&mut b).await else { continue };
        let (share, p) = (share.clone(), b[..n].to_vec());
        tokio::spawn(async move {
            let s = UdpSocket::bind("0.0.0.0:0").await?;
            s.connect(who).await?;
            if let Err(e) = tftp_file(&s, who, &share, &p).await {
                let _ = s.send(&tftp_error(0, &e.to_string())).await;
                share.log(who, &format!("TFTP: {e}"));
            }
            anyhow::Ok(())
        });
    }
}
/// Sends a packet until the matching answer comes.
async fn tftp_turn(s: &UdpSocket, out: &[u8], wait: Duration, want: (u16, u16), buf: &mut [u8]) -> Result<usize> {
    for _ in 0..6 {
        s.send(out).await?;
        let until = tokio::time::Instant::now() + wait;
        while let Ok(r) = tokio::time::timeout_at(until, s.recv(buf)).await {
            let Ok(n @ 4..) = r else { continue };
            let (op, block) = (u16::from_be_bytes([buf[0], buf[1]]), u16::from_be_bytes([buf[2], buf[3]]));
            if op == 5 {
                bail!("stopped by the client")
            }
            if (op, block) == want {
                return Ok(n);
            }
        }
    }
    bail!("the client stopped answering")
}
async fn tftp_file(s: &UdpSocket, who: SocketAddr, share: &Share, packet: &[u8]) -> Result<()> {
    let op = u16::from_be_bytes([*packet.first().context("empty")?, *packet.get(1).context("short")?]);
    let mut f = packet[2..].split(|b| *b == 0).map(|b| String::from_utf8_lossy(b).into_owned());
    let (name, _mode) = (f.next().unwrap_or_default(), f.next());
    if op != 1 && op != 2 {
        bail!("not a request")
    }
    let Some(path) = share.find(&name) else {
        s.send(&tftp_error(2, "Access violation")).await?;
        return Ok(());
    };
    let (mut size, mut wait, mut oack) = (512usize, Duration::from_secs(2), vec![0u8, 6]);
    let total = fs::metadata(&path).await.map(|m| m.len()).unwrap_or(0);
    while let (Some(k), Some(v)) = (f.next(), f.next()) {
        let k = k.to_ascii_lowercase();
        let v = match (k.as_str(), v.parse::<u64>()) {
            ("blksize", Ok(n @ 8..)) => {
                size = n.min(1428) as usize;
                size as u64
            }
            ("timeout", Ok(n @ 1..=60)) => {
                wait = Duration::from_secs(n);
                n
            }
            ("tsize", Ok(n)) => {
                if op == 1 {
                    total
                } else {
                    n
                }
            }
            _ => continue,
        };
        oack.extend(format!("{k}\0{v}\0").bytes());
    }
    let mut buf = vec![0; 2048];
    if op == 1 {
        let Ok(mut file) = File::open(&path).await else {
            s.send(&tftp_error(1, "File not found")).await?;
            share.log(who, &format!("TFTP: {name} not found"));
            return Ok(());
        };
        share.log(who, &format!("TFTP: sends {name}"));
        if oack.len() > 2 {
            tftp_turn(s, &oack, wait, (4, 0), &mut buf).await?;
        }
        let mut block = 1u16;
        loop {
            let mut data = [&[0, 3][..], &block.to_be_bytes()].concat();
            (&mut file).take(size as u64).read_to_end(&mut data).await?;
            tftp_turn(s, &data, wait, (4, block), &mut buf).await?;
            if data.len() < size + 4 {
                return Ok(());
            }
            block = block.wrapping_add(1); // files above 65535 blocks start again at 0, like most servers do
        }
    }
    if !share.write || path.exists() {
        let (code, why) = if share.write { (6, "File already exists") } else { (2, "Read only") };
        s.send(&tftp_error(code, why)).await?;
        share.log(who, &format!("TFTP: {name} refused, {why}"));
        return Ok(());
    }
    let mut file = File::options().write(true).create_new(true).open(&path).await?;
    share.log(who, &format!("TFTP: receives {name}"));
    let (mut reply, mut block) = (if oack.len() > 2 { oack } else { vec![0, 4, 0, 0] }, 1u16);
    let got: Result<()> = async {
        loop {
            let n = tftp_turn(s, &reply, wait, (3, block), &mut buf).await?;
            file.write_all(&buf[4..n]).await?;
            reply = [&[0, 4][..], &block.to_be_bytes()].concat();
            if n < size + 4 {
                file.flush().await?;
                s.send(&reply).await?;
                return Ok(());
            }
            block = block.wrapping_add(1);
        }
    }
    .await;
    if got.is_err() {
        drop(file);
        let _ = fs::remove_file(&path).await; // half a file is worse than none
    }
    got
}

// ---- FTP: passive mode only ----
async fn ftp(s: TcpStream, who: SocketAddr, share: Arc<Share>) -> Result<()> {
    let here = s.local_addr()?.ip().to_canonical();
    let mut s = BufReader::new(s);
    macro_rules! say { ($($x:tt)*) => {{ let l = format!($($x)*) + "\r\n"; s.write_all(l.as_bytes()).await?; s.flush().await?; }}; }
    say!("220 DevQN Term");
    let (mut inside, mut tries, mut cwd) = (false, 0, "/".to_string());
    let (mut data, mut skip, mut from): (Option<TcpListener>, u64, Option<PathBuf>) = (None, 0, None);
    while let Some(l) = line(&mut s).await? {
        let (cmd, arg) = l.split_once(' ').unwrap_or((&l, ""));
        let cmd = cmd.to_ascii_uppercase();
        let full =
            |a: &str| if a.starts_with('/') { a.to_string() } else { format!("{}/{a}", cwd.trim_end_matches('/')) };
        match cmd.as_str() {
            "USER" => {
                say!("331 Password please");
                continue;
            }
            "PASS" => {
                inside = share.password.is_empty() || arg == share.password;
                if inside {
                    share.log(who, "FTP: signed in");
                    say!("230 Welcome")
                } else {
                    tries += 1;
                    share.log(who, "FTP: wrong password");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    say!("530 Wrong password");
                    if tries >= 5 {
                        return Ok(());
                    }
                }
                continue;
            }
            "QUIT" => {
                say!("221 Bye");
                return Ok(());
            }
            "FEAT" => {
                say!("211-Features\r\n UTF8\r\n SIZE\r\n MDTM\r\n REST STREAM\r\n EPSV\r\n PASV\r\n211 End");
                continue;
            }
            "AUTH" => {
                say!("502 No TLS");
                continue;
            }
            _ if !inside => {
                say!("530 Sign in first");
                continue;
            }
            _ => {}
        }
        if ["STOR", "APPE", "DELE", "MKD", "RMD", "RNFR", "RNTO"].contains(&cmd.as_str()) && !share.write {
            say!("550 Read only");
            continue;
        }
        match cmd.as_str() {
            "SYST" => say!("215 UNIX Type: L8"),
            "NOOP" | "TYPE" | "MODE" | "STRU" | "OPTS" | "ALLO" => say!("200 OK"),
            "PWD" | "XPWD" => say!("257 \"{}\"", cwd.replace('"', "\"\"")),
            "CWD" | "CDUP" => {
                // ".." is resolved here, on the text, so it can never leave the shared folder
                let mut parts: Vec<String> = vec![];
                for p in full(if cmd == "CDUP" { ".." } else { arg }).split('/') {
                    match p {
                        "" | "." => {}
                        ".." => {
                            parts.pop();
                        }
                        p => parts.push(p.into()),
                    }
                }
                let to = format!("/{}", parts.join("/"));
                if share.find(&to).is_some_and(|p| p.is_dir()) {
                    cwd = to;
                    say!("250 OK")
                } else {
                    say!("550 No such folder")
                }
            }
            "PASV" | "EPSV" => {
                let l = TcpListener::bind((here, 0)).await?;
                let port = l.local_addr()?.port();
                data = Some(l);
                match here {
                    IpAddr::V4(a) if cmd == "PASV" => {
                        let [a, b, c, d] = a.octets();
                        say!("227 Passive ({a},{b},{c},{d},{},{})", port >> 8, port & 255)
                    }
                    _ => say!("229 Passive (|||{port}|)"),
                }
            }
            "REST" => {
                skip = arg.parse().unwrap_or(0);
                say!("350 OK")
            }
            "SIZE" | "MDTM" => match share.find(&full(arg)).and_then(|p| p.metadata().ok()).filter(|m| m.is_file()) {
                Some(m) if cmd == "SIZE" => say!("213 {}", m.len()),
                Some(m) => say!("213 {}", stamp(m.modified()?, "%Y%m%d%H%M%S")),
                None => say!("550 No such file"),
            },
            "LIST" | "NLST" | "RETR" | "STOR" | "APPE" => {
                let skip = std::mem::take(&mut skip);
                let Some(l) = data.take() else {
                    say!("425 Use PASV first");
                    continue;
                };
                let listing = cmd == "LIST" || cmd == "NLST";
                let arg = if listing && arg.starts_with('-') { "" } else { arg };
                let Some(path) = share.find(&full(arg)) else {
                    say!("550 Not found");
                    continue;
                };
                // Opened first, so problems are reported before the data connection
                let file = match cmd.as_str() {
                    "RETR" => File::open(&path).await.ok().filter(|_| path.is_file()),
                    "STOR" if skip == 0 => File::create(&path).await.ok(),
                    "STOR" => File::options().write(true).open(&path).await.ok(),
                    "APPE" => File::options().append(true).create(true).open(&path).await.ok(),
                    _ => None,
                };
                if file.is_none() && !(listing && path.is_dir()) {
                    say!("550 Cannot open it");
                    continue;
                }
                say!("150 Here it comes");
                let peer = timeout(Duration::from_secs(20), l.accept()).await;
                // Only the client that asked may take the data
                let Ok(Ok((mut d, other))) = peer else {
                    say!("425 No data connection");
                    continue;
                };
                if other.ip() != who.ip() {
                    say!("425 Wrong client");
                    continue;
                }
                let done: Result<()> = async {
                    if let Some(mut f) = file {
                        if skip > 0 {
                            f.seek(std::io::SeekFrom::Start(skip)).await?;
                        }
                        if cmd == "RETR" {
                            tokio::io::copy(&mut f, &mut d).await?;
                        } else {
                            tokio::io::copy(&mut d, &mut f).await?;
                            f.flush().await?;
                        }
                    } else {
                        let mut t = String::new();
                        for i in items(&path).await? {
                            if cmd == "NLST" {
                                t += &format!("{}\r\n", i.name)
                            } else {
                                let recent = i.time.elapsed().is_ok_and(|e| e.as_secs() < 180 * 86400);
                                t += &format!(
                                    "{} 1 ftp ftp {:>12} {} {}\r\n",
                                    if i.dir { "drwxr-xr-x" } else { "-rw-r--r--" },
                                    i.size,
                                    stamp(i.time, if recent { "%b %d %H:%M" } else { "%b %d  %Y" }),
                                    i.name
                                )
                            }
                        }
                        d.write_all(t.as_bytes()).await?;
                    }
                    d.shutdown().await?;
                    Ok(())
                }
                .await;
                if !listing {
                    share.log(who, &format!("FTP: {cmd} {}", full(arg)))
                }
                if done.is_ok() { say!("226 Done") } else { say!("426 Transfer failed") }
            }
            "DELE" | "RMD" | "MKD" | "RNFR" | "RNTO" => {
                let Some(p) = share.find(&full(arg)).filter(|p| *p != share.root) else {
                    say!("550 Not found");
                    continue;
                };
                let r = match cmd.as_str() {
                    "DELE" => fs::remove_file(&p).await,
                    "RMD" => fs::remove_dir(&p).await,
                    "MKD" => fs::create_dir(&p).await,
                    "RNFR" if p.exists() => {
                        from = Some(p);
                        say!("350 And the new name?");
                        continue;
                    }
                    "RNTO" if from.is_some() && !p.exists() => fs::rename(from.take().unwrap(), &p).await,
                    _ => Err(std::io::ErrorKind::NotFound.into()),
                };
                share.log(who, &format!("FTP: {cmd} {}", full(arg)));
                match r {
                    Ok(()) if cmd == "MKD" => say!("257 \"{}\" created", full(arg).replace('"', "\"\"")),
                    Ok(()) => say!("250 Done"),
                    Err(e) => say!("550 {e}"),
                }
            }
            _ => say!("502 Not supported"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stays_inside_the_folder() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("share");
        std::fs::create_dir_all(root.join("in")).unwrap();
        std::fs::write(root.join("in/a.txt"), "x").unwrap();
        std::fs::write(d.path().join("secret"), "x").unwrap();
        let s = Share::new(&root, true, String::new(), |_| {}).unwrap();
        assert!(s.find("/in/a.txt").is_some() && s.find("/in/new").is_some() && s.find("/").is_some());
        for bad in ["../secret", "/in/../../secret", "..\\secret", "C:/x", "a:b", "/none/new"] {
            assert_eq!(s.find(bad), None, "{bad}")
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.path().join("secret"), root.join("out")).unwrap();
            std::os::unix::fs::symlink(d.path().join("new"), root.join("dangling")).unwrap();
            assert_eq!((s.find("/out"), s.find("/dangling")), (None, None));
        }
    }
    #[test]
    fn ranges() {
        assert_eq!(range("bytes=2-5", 10), Some((2, 5)));
        assert_eq!(range("bytes=2-", 10), Some((2, 9)));
        assert_eq!(range("bytes=-3", 10), Some((7, 9)));
        assert_eq!((range("bytes=10-", 10), range("bytes=0-", 0), range("x", 10)), (None, None, None));
        assert_eq!(decode("/a%20b%2"), "/a b%2");
    }
}
