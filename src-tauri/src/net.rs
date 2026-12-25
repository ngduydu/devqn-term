//! Telnet and small network tools.
use crate::{
    ssh::Stream,
    term::{Flow, TermCmd},
};
use anyhow::{Context, Result, bail};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{Semaphore, mpsc},
};

const IAC: u8 = 255;

/// Separates Telnet commands from data and prepares the replies.
#[derive(Default)]
pub struct Telnet {
    state: u8,
    verb: u8,
    sub: Vec<u8>,
    pub size: (u16, u16),
    naws: bool,
    /// The server repeats what is typed. Otherwise this side has to show it.
    pub echo: bool,
    /// The server speaks Telnet, and is not just some other service on that port.
    spoken: bool,
}

impl Telnet {
    fn naws(&self) -> Vec<u8> {
        let mut v = vec![IAC, 250, 31];
        for b in [self.size.0.to_be_bytes(), self.size.1.to_be_bytes()].concat() {
            v.push(b);
            if b == IAC {
                v.push(IAC)
            }
        }
        v.extend([IAC, 240]);
        v
    }
    pub fn resize(&mut self, c: u16, r: u16) -> Vec<u8> {
        self.size = (c, r);
        if self.naws { self.naws() } else { vec![] }
    }

    pub fn feed(&mut self, input: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let (mut out, mut reply) = (vec![], vec![]);
        for &b in input {
            match self.state {
                0 if b == IAC => {
                    self.state = 1;
                    self.spoken = true
                }
                0 => out.push(b),
                1 => match b {
                    IAC => {
                        out.push(b);
                        self.state = 0
                    }
                    251..=254 => {
                        self.verb = b;
                        self.state = 2
                    }
                    250 => {
                        self.sub.clear();
                        self.state = 3
                    }
                    _ => self.state = 0,
                },
                2 => {
                    if b == 1 && matches!(self.verb, 251 | 252) {
                        self.echo = self.verb == 251
                    }
                    // Accept BINARY, ECHO, SGA; offer BINARY, SGA, TTYPE, NAWS; refuse the rest.
                    match self.verb {
                        251 => reply.extend([IAC, if matches!(b, 0 | 1 | 3) { 253 } else { 254 }, b]),
                        253 => {
                            let ok = matches!(b, 0 | 3 | 24 | 31);
                            reply.extend([IAC, if ok { 251 } else { 252 }, b]);
                            if b == 31 {
                                self.naws = true;
                                reply.extend(self.naws())
                            }
                        }
                        _ => {}
                    }
                    self.state = 0;
                }
                3 => {
                    if b == IAC {
                        self.state = 4
                    } else if self.sub.len() < 256 {
                        self.sub.push(b)
                    }
                }
                _ => {
                    if b == IAC {
                        self.sub.push(b);
                        self.state = 3;
                        continue;
                    }
                    if self.sub.starts_with(&[24, 1]) {
                        reply.extend([IAC, 250, 24, 0]);
                        reply.extend(b"xterm-256color");
                        reply.extend([IAC, 240])
                    }
                    self.state = 0;
                }
            }
        }
        (out, reply)
    }
}

pub async fn telnet(
    s: Box<dyn Stream>,
    cols: u16,
    rows: u16,
    mut rx: mpsc::UnboundedReceiver<TermCmd>,
    flow: Flow,
) -> Result<()> {
    let (mut r, mut w) = tokio::io::split(s);
    let mut t = Telnet { size: (cols, rows), ..Default::default() };
    let mut buf = vec![0; 16 * 1024];
    loop {
        tokio::select! {
            n = r.read(&mut buf) => {
                let n = n?;
                if n == 0 { return Ok(()) }
                let (out, reply) = t.feed(&buf[..n]);
                if !reply.is_empty() { w.write_all(&reply).await? }
                flow.send(&out).await;
            }
            c = rx.recv() => match c {
                Some(TermCmd::Data(d)) => { if !t.echo { flow.send(&shown(&d)).await } let mut v = Vec::with_capacity(d.len()); for b in d { v.push(b); if b == IAC { v.push(b) } if b == b'\r' { v.push(if t.spoken { 0 } else { b'\n' }) } } w.write_all(&v).await? }
                Some(TermCmd::Resize(c, r)) => { let v = t.resize(c, r); if !v.is_empty() { w.write_all(&v).await? } }
                _ => return Ok(()),
            }
        }
    }
}

/// What typed keys look like on a screen that the server does not echo to.
fn shown(typed: &[u8]) -> Vec<u8> {
    // Arrow keys and the like are commands, not text
    if typed.first() == Some(&27) {
        return vec![];
    }
    let mut v = vec![];
    for &b in typed {
        match b {
            b'\r' => v.extend(b"\r\n"),
            8 | 127 => v.extend(b"\x08 \x08"),
            0..32 => {}
            _ => v.push(b),
        }
    }
    v
}

/// Turns "22,80,8000-8010" into a list of ports.
pub fn ports(text: &str) -> Result<Vec<u16>> {
    let mut v = vec![];
    for p in text.split([',', ' ']).filter(|p| !p.is_empty()) {
        let (a, b) = p.split_once('-').unwrap_or((p, p));
        let (a, b): (u16, u16) =
            (a.trim().parse().context(t!("Invalid port"))?, b.trim().parse().context(t!("Invalid port"))?);
        if a == 0 || a > b {
            bail!(t!("Invalid port range: {0}", p))
        }
        v.extend(a..=b);
    }
    v.sort_unstable();
    v.dedup();
    if v.is_empty() {
        bail!(t!("Enter at least one port"))
    }
    Ok(v)
}

pub async fn scan(host: &str, list: Vec<u16>) -> Result<Vec<u16>> {
    let addr = tokio::net::lookup_host((host, 0))
        .await
        .with_context(|| t!("Cannot find {0}", host))?
        .next()
        .context(t!("Cannot find the host"))?
        .ip();
    let gate = Arc::new(Semaphore::new(200));
    let mut set = tokio::task::JoinSet::new();
    for p in list {
        let gate = gate.clone();
        set.spawn(async move {
            let _g = gate.acquire_owned().await;
            matches!(
                tokio::time::timeout(Duration::from_millis(1500), tokio::net::TcpStream::connect((addr, p))).await,
                Ok(Ok(_))
            )
            .then_some(p)
        });
    }
    let mut open: Vec<u16> = set.join_all().await.into_iter().flatten().collect();
    open.sort_unstable();
    Ok(open)
}

pub async fn resolve(host: &str) -> Result<Vec<String>> {
    let mut v: Vec<String> = tokio::net::lookup_host((host, 0))
        .await
        .with_context(|| t!("Cannot find {0}", host))?
        .map(|a| a.ip().to_string())
        .collect();
    v.sort();
    v.dedup();
    Ok(v)
}

pub async fn wake(mac: &str) -> Result<()> {
    let hex: String = mac.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 12 || mac.chars().any(|c| !c.is_ascii_hexdigit() && !":- .".contains(c)) {
        bail!(t!("A MAC address looks like 00:11:22:33:44:55"))
    }
    let m: Vec<u8> = (0..6).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)).collect::<Result<_, _>>()?;
    let packet = [vec![0xFF; 6], m.repeat(16)].concat();
    // Without an address of its own, the packet would leave through one network card only
    let mut from = crate::serve::addresses();
    from.retain(|a| a.is_ipv4());
    from.push(std::net::Ipv4Addr::UNSPECIFIED.into());
    let mut sent = Err(anyhow::anyhow!(t!("This computer has no network.")));
    for a in from {
        let r: Result<()> = async {
            let s = tokio::net::UdpSocket::bind((a, 0)).await?;
            s.set_broadcast(true)?;
            s.send_to(&packet, "255.255.255.255:9").await?;
            Ok(())
        }
        .await;
        if r.is_ok() || sent.is_err() {
            sent = r
        }
    }
    sent
}

#[test]
fn telnet_negotiates_and_unescapes() {
    let mut t = Telnet { size: (80, 24), ..Default::default() };
    // A command split across packets must still work
    assert_eq!(t.feed(&[b'a', 255]), (vec![b'a'], vec![]));
    assert_eq!(t.feed(&[251, 1, b'b', 255, 255]), (vec![b'b', 255], vec![255, 253, 1]));
    assert_eq!(t.feed(&[255, 253, 31]).1, [255, 251, 31, 255, 250, 31, 0, 80, 0, 24, 255, 240]);
    assert_eq!(t.feed(&[255, 253, 39]).1, [255, 252, 39]);
    assert!(t.feed(&[255, 250, 24, 1, 255, 240]).1.windows(5).any(|w| w == b"xterm"));
    assert_eq!(t.resize(255, 1)[3..], [0, 255, 255, 0, 1, 255, 240]);
}
#[test]
fn telnet_shows_keys_only_without_echo() {
    let mut t = Telnet::default();
    assert!(!t.echo);
    t.feed(&[255, 251, 1]);
    assert!(t.echo);
    t.feed(&[255, 252, 1]);
    assert!(!t.echo);
    assert_eq!(shown(b"ab\x7f\r"), b"ab\x08 \x08\r\n");
    assert!(shown(b"\x1b[A").is_empty());
}
#[test]
fn port_lists() {
    assert_eq!(ports("80, 22,8000-8002 22").unwrap(), [22, 80, 8000, 8001, 8002]);
    assert!(ports("5-1").is_err());
    assert!(ports("70000").is_err());
}
