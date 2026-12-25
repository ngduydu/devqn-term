#[macro_use]
pub mod i18n;
pub mod ask;
pub mod edit;
pub mod files;
pub mod ftp;
pub mod history;
pub mod import;
pub mod keyboard;
pub mod net;
pub mod picture;
pub mod rdp;
pub mod serve;
pub mod ssh;
pub mod store;
pub mod term;
pub mod transfer;
pub mod trust;
pub mod tunnel;
pub mod vault;
pub mod watch;
pub mod x11;

use anyhow::Context;
use ask::{AskFn, AskKind, Asks, Reply, asker};
use base64::Engine;
use files::{Entry, Fs, Listing};
use history::{Action, Check, History, Report, Was};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use store::{Kind, Node, Store};
use tauri::{
    AppHandle, Emitter, Manager, State,
    ipc::{Channel, InvokeBody, InvokeResponseBody, Request, Response},
};
use term::{Flow, TermCmd};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc,
};
use tokio_util::sync::CancellationToken;
use transfer::{Pick, Queue};
use trust::TrustStore;
use tunnel::{Backward, Tunnel};

type R<T> = Result<T, String>;
fn text(e: impl Into<anyhow::Error>) -> String {
    format!("{:#}", e.into())
}

type Handle = russh::client::Handle<ssh::Verifier>;

/// A tab with a terminal, files, or both.
struct Terminal {
    tx: mpsc::UnboundedSender<TermCmd>,
    flow: Flow,
    ssh: Option<Ssh>,
    fs: Arc<tokio::sync::Mutex<Option<Fs>>>,
    tunnels: Arc<Mutex<HashMap<String, CancellationToken>>>,
    stop: CancellationToken,
    /// For the history: where this goes, and the name of the session.
    place: (String, String),
}
#[derive(Clone)]
struct Ssh {
    handle: Arc<Handle>,
    back: Arc<Backward>,
}

struct Core {
    dir: PathBuf,
    relays: Mutex<HashMap<String, mpsc::UnboundedSender<Vec<u8>>>>,
    store: Mutex<Store>,
    trust: Arc<TrustStore>,
    terminals: Mutex<HashMap<String, Terminal>>,
    screens: Mutex<HashMap<String, rdp::Session>>,
    /// RDP passwords of open tabs, so that connecting again does not ask.
    typed: Mutex<HashMap<String, String>>,
    /// Cancels tabs that are still connecting.
    opening: Mutex<HashMap<String, CancellationToken>>,
    jobs: Mutex<HashMap<String, CancellationToken>>,
    queue: Arc<Queue>,
    history: Arc<History>,
    /// The small file servers, by kind.
    servers: Mutex<HashMap<String, Server>>,
    /// Tunnels with a connection of their own, by id. They need no open tab.
    lines: Mutex<HashMap<String, Line>>,
    /// Watched folders, by tab.
    watches: Mutex<HashMap<String, Watch>>,
}
struct Line {
    state: &'static str,
    error: String,
    stop: CancellationToken,
}
#[derive(Clone, Serialize)]
struct Watch {
    root: PathBuf,
    target: String,
    #[serde(skip)]
    stop: CancellationToken,
}
#[derive(Clone, Serialize)]
struct Server {
    kind: String,
    dir: PathBuf,
    write: bool,
    urls: Vec<String>,
    #[serde(skip)]
    stop: CancellationToken,
}

#[derive(Serialize)]
struct Loaded {
    sessions: Vec<Node>,
    from_backup: bool,
}

#[tauri::command]
fn load_sessions(c: State<Core>) -> R<Loaded> {
    let (sessions, from_backup) = c.store.lock().unwrap().load().map_err(text)?;
    Ok(Loaded { sessions, from_backup })
}
#[tauri::command]
fn save_sessions(c: State<Core>, sessions: Vec<Node>) -> R<()> {
    c.store.lock().unwrap().save(sessions).map_err(text)
}

/// Session lists of other programs found on this computer.
#[tauri::command(async)]
fn find_imports() -> Vec<import::Source> {
    import::scan()
}
#[derive(Serialize)]
struct Merged {
    sessions: Vec<Node>,
    added: usize,
    existing: usize,
    skipped: usize,
}
#[tauri::command(async)]
fn import_sessions(source: String, mut sessions: Vec<Node>) -> R<Merged> {
    let i = import::load(&source).map_err(text)?;
    if i.count == 0 {
        return Err(t!("No sessions were found in this file."));
    }
    let (added, existing) = store::merge(&mut sessions, i.nodes);
    Ok(Merged { sessions, added, existing, skipped: i.skipped })
}

#[tauri::command(async)]
fn has_password(id: String) -> bool {
    vault::has(&id)
}
#[tauri::command(async)]
fn set_password(id: String, password: String) -> R<()> {
    vault::set(&id, &password)
}
#[tauri::command(async)]
fn delete_password(id: String) -> R<()> {
    vault::delete(&id)
}

#[tauri::command]
fn master_status() -> vault::Status {
    vault::status()
}
#[tauri::command(async)]
fn master_unlock(password: String) -> R<bool> {
    vault::unlock(&password)
}
#[tauri::command]
fn master_lock() {
    vault::lock()
}
/// An empty password removes the master password.
#[tauri::command(async)]
fn master_set(password: String, ids: Vec<String>) -> R<()> {
    vault::set_master(&password, &ids)
}

#[tauri::command(async)]
fn copy_password(from: String, to: String) -> R<()> {
    vault::get(&from).map_or(Ok(()), |p| vault::set(&to, &p))
}

#[tauri::command]
fn answer(a: State<Asks>, id: u64, reply: Option<Reply>) {
    a.answer(id, reply)
}

#[derive(Clone, Serialize)]
struct Closed {
    tab: String,
    reason: String,
    /** The connection dropped, as opposed to a normal end. */
    lost: bool,
}
fn closed(app: &AppHandle, tab: &str, reason: String, lost: bool) {
    let _ = app.emit("closed", Closed { tab: tab.into(), reason, lost });
}

/// Walks through the jump hosts and returns the last one.
async fn hops(app: &AppHandle, c: &Core, tab: &str, via: Vec<Node>) -> anyhow::Result<Option<Arc<Handle>>> {
    hops_with(app, c, asker(app, tab), via).await
}
async fn hops_with(app: &AppHandle, c: &Core, ask: AskFn, via: Vec<Node>) -> anyhow::Result<Option<Arc<Handle>>> {
    let mut last: Option<Arc<Handle>> = None;
    for n in via {
        let r = login_with(app, c, ask.clone(), &n, true, last.as_deref())
            .await
            .with_context(|| t!("Jump host {0}", n.name))?;
        if let Some(p) = last.take() {
            keep(r.handle.clone(), p)
        }
        last = Some(r.handle);
    }
    Ok(last)
}
/// Keeps the parent session alive until the child closes.
fn keep(child: Arc<Handle>, parent: Arc<Handle>) {
    let w = Arc::downgrade(&child);
    tokio::spawn(async move {
        while w.upgrade().is_some_and(|h| !h.is_closed()) {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await
        }
        drop(parent)
    });
}

async fn saved(id: &str) -> Option<String> {
    let id = id.to_string();
    tokio::task::spawn_blocking(move || vault::get(&id)).await.ok().flatten()
}
async fn remember(app: &AppHandle, id: &str, p: String) {
    let id = id.to_string();
    if let Ok(Err(e)) = tokio::task::spawn_blocking(move || vault::set(&id, &p)).await {
        let _ = app.emit("notice", e);
    }
}

async fn login(
    app: &AppHandle,
    c: &Core,
    tab: &str,
    n: &Node,
    stored: bool,
    via: Option<&Handle>,
) -> anyhow::Result<Ssh> {
    login_with(app, c, asker(app, tab), n, stored, via).await
}
async fn login_with(
    app: &AppHandle,
    c: &Core,
    ask: AskFn,
    n: &Node,
    stored: bool,
    via: Option<&Handle>,
) -> anyhow::Result<Ssh> {
    let target = ssh::Target { host: n.host.clone(), port: n.port, user: n.user.clone(), key_path: n.key_path.clone() };
    let pass = if stored { saved(&n.id).await } else { None };
    let r = ssh::connect(&target, pass, stored, c.trust.clone(), ask, via).await?;
    if let Some(p) = r.save {
        remember(app, &n.id, p).await
    }
    Ok(Ssh { handle: Arc::new(r.handle), back: r.back })
}

/// The saved password, or asks the user.
async fn password(
    app: &AppHandle,
    ask_fn: &AskFn,
    n: &Node,
    title: &str,
    stored: bool,
    retry: bool,
) -> anyhow::Result<String> {
    if stored
        && !retry
        && let Some(p) = saved(&n.id).await
    {
        return Ok(p);
    }
    let r = ask::ask(ask_fn, AskKind::Password, title, format!("{}@{}", n.user, n.host), stored)
        .await
        .context(t!("Cancelled."))?;
    if r.save {
        remember(app, &n.id, r.text.clone()).await
    }
    Ok(r.text)
}

fn begin(c: &Core, tab: &str) -> CancellationToken {
    let t = CancellationToken::new();
    if let Some(old) = c.opening.lock().unwrap().insert(tab.into(), t.clone()) {
        old.cancel()
    }
    t
}

fn sink(out: Channel<InvokeResponseBody>) -> Arc<dyn Fn(Vec<u8>) + Send + Sync> {
    Arc::new(move |d| {
        let _ = out.send(InvokeResponseBody::Raw(d));
    })
}

/// Writes everything the terminal receives to a file.
fn with_log(
    dir: &std::path::Path,
    name: &str,
    out: Arc<dyn Fn(Vec<u8>) + Send + Sync>,
) -> anyhow::Result<Arc<dyn Fn(Vec<u8>) + Send + Sync>> {
    let dir = dir.join("logs");
    std::fs::create_dir_all(&dir)?;
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs();
    let f = Mutex::new(
        std::fs::File::options()
            .create(true)
            .append(true)
            .open(dir.join(format!("{}-{secs}.log", files::safe_name(name))))?,
    );
    Ok(Arc::new(move |d: Vec<u8>| {
        let _ = f.lock().unwrap().write_all(&d);
        out(d)
    }))
}

/// Opens a terminal or file session, depending on the kind of `node`. Returns once connected.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn open_terminal(
    app: AppHandle,
    c: State<'_, Core>,
    tab: String,
    node: Node,
    via: Vec<Node>,
    stored: bool,
    cols: u16,
    rows: u16,
    out: Channel<InvokeResponseBody>,
) -> R<()> {
    let stop = begin(&c, &tab);
    let (tx, rx) = mpsc::unbounded_channel();
    let mut sinked = sink(out);
    if node.opt.log {
        sinked = with_log(&c.dir, &node.name, sinked).map_err(text)?
    }
    let flow = Flow::new(sinked);
    let fs: Arc<tokio::sync::Mutex<Option<Fs>>> = Default::default();
    let work = async {
        let hop = hops(&app, &c, &tab, via).await?;
        let ftp_hop = hop.clone().filter(|_| node.kind == Kind::Ftp);
        let mut stream = None;
        let ssh = match node.kind {
            Kind::Ssh | Kind::Sftp => {
                if node.opt.x11
                    && let Err(e) = x11::ensure(c.dir.clone()).await
                {
                    let _ = app.emit("notice", format!("X11: {e:#}"));
                }
                let s = login(&app, &c, &tab, &node, stored, hop.as_deref()).await?;
                if let Some(h) = hop {
                    keep(s.handle.clone(), h)
                }
                Some(s)
            }
            Kind::Telnet => {
                stream = Some((ssh::dial_via(hop.as_deref(), &node.host, node.port).await?, hop));
                None
            }
            Kind::Ftp => {
                let a = asker(&app, &tab);
                let anon = node.user.eq_ignore_ascii_case("anonymous");
                let (mut tries, mut title) = (0, t!("Enter the FTP password"));
                let conn = loop {
                    let password = if anon {
                        "guest".into()
                    } else {
                        password(&app, &a, &node, &title, stored, tries > 0).await?
                    };
                    let l = ftp::Login {
                        host: node.host.clone(),
                        port: node.port,
                        user: node.user.clone(),
                        password,
                        tls: node.opt.tls,
                        via: hop.clone(),
                    };
                    tries += 1;
                    match ftp::Ftp::open(l, c.trust.clone(), a.clone()).await {
                        // 530 is the refusal; a full server (421) is not a reason to ask for the password again
                        Err(e) if e.is::<ftp::Refused>() && !anon && tries < 4 && !e.to_string().contains("421") => {
                            title = e.to_string()
                        }
                        r => break r?,
                    }
                };
                *fs.lock().await = Some(Fs::Ftp(Arc::new(tokio::sync::Mutex::new(conn))));
                None
            }
            _ => None,
        };
        let shell = match &ssh {
            Some(s) if node.kind == Kind::Ssh => {
                *s.back.x11.lock().unwrap() = node.opt.x11;
                let cookie = node.opt.x11.then(x11::cookie);
                Some(ssh::open_shell(&s.handle, cookie, &node.opt.startup, cols, rows).await?)
            }
            _ => None,
        };
        anyhow::Ok((ssh, stream, shell, ftp_hop))
    };
    let (ssh, stream, shell, hop) =
        tokio::select! { r = work => r.map_err(text)?, _ = stop.cancelled() => return Err(t!("Cancelled.")) };
    let tunnels = Arc::default();
    c.terminals.lock().unwrap().insert(
        tab.clone(),
        Terminal { tx, flow: flow.clone(), ssh: ssh.clone(), fs, tunnels, stop: stop.clone(), place: place_of(&node) },
    );
    c.queue.retry_tab(&tab);
    if ssh.is_some() {
        for t in node.opt.tunnels.iter().filter(|t| t.auto).cloned() {
            // A second tab of the same session finds the port taken by the first one, and can use it
            let taken = c
                .terminals
                .lock()
                .unwrap()
                .iter()
                .any(|(k, x)| *k != tab && x.tunnels.lock().unwrap().contains_key(&t.id));
            if taken || c.lines.lock().unwrap().contains_key(&t.id) {
                continue;
            }
            let what = t.port;
            if let Err(e) = tunnel_start(&app, &c, &tab, t).await {
                let _ = app.emit("notice", format!("Tunnel port {what}: {e}"));
            }
        }
    }
    tokio::spawn(async move {
        let mut rx = rx;
        let probe = ssh.as_ref().map(|s| s.handle.clone());
        let run = async {
            if let Some(ch) = shell {
                // `ssh` stays here so the connection lives as long as the shell
                let _ssh = ssh;
                return ssh::shell(ch, rx, flow).await;
            }
            match (node.kind, ssh, stream) {
                (Kind::Sftp, Some(s), _) => {
                    while !s.handle.is_closed() {
                        tokio::select! { x = rx.recv() => if matches!(x, None | Some(TermCmd::Close)) { break }, _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => {} }
                    }
                    Ok(())
                }
                (Kind::Ftp, ..) => loop {
                    tokio::select! {
                        x = rx.recv() => if matches!(x, None | Some(TermCmd::Close)) { break Ok(()) },
                        _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => {
                            if hop.as_ref().is_some_and(|h| h.is_closed()) {
                                break Err(anyhow::anyhow!(t!("The jump host closed the connection.")))
                            }
                        }
                    }
                },
                (Kind::Telnet, _, Some((s, _hop))) => net::telnet(s, cols, rows, rx, flow).await,
                (Kind::Serial, ..) => term::serial(node.host, node.opt.baud, rx, flow).await,
                _ => term::local(node.opt.cmd, cols, rows, rx, flow).await,
            }
        };
        let r = tokio::select! { r = run => r, _ = stop.cancelled() => return };
        // An SSH shell that simply exits leaves the connection open
        let clean = probe.is_none_or(|h| !h.is_closed());
        if let Some(t) = app.state::<Core>().terminals.lock().unwrap().remove(&tab) {
            for (_, s) in t.tunnels.lock().unwrap().drain() {
                s.cancel()
            }
        }
        tunnels_changed(&app);
        let lost = r.is_err() || !clean;
        closed(
            &app,
            &tab,
            r.map_or_else(
                |e| t!("Connection lost: {0}", format!("{e:#}")),
                |_| if lost { t!("Connection lost.") } else { t!("The session has ended.") },
            ),
            lost,
        );
    });
    Ok(())
}

fn ssh_of(c: &Core, tab: &str) -> R<Ssh> {
    c.terminals.lock().unwrap().get(tab).and_then(|t| t.ssh.clone()).ok_or(t!("The SSH session is not connected."))
}

/// Starts a tunnel inside the connection of a tab. It ends with the tab.
async fn tunnel_start(app: &AppHandle, c: &Core, tab: &str, tunnel: Tunnel) -> R<()> {
    let s = ssh_of(c, tab)?;
    let map =
        c.terminals.lock().unwrap().get(tab).map(|t| t.tunnels.clone()).ok_or(t!("The session is not connected."))?;
    if map.lock().unwrap().contains_key(&tunnel.id) {
        return Err(t!("This tunnel is already running."));
    }
    let (stop, id) = (CancellationToken::new(), tunnel.id.clone());
    tunnel::start(s.handle, s.back, tunnel, stop.clone()).await.map_err(text)?;
    map.lock().unwrap().insert(id, stop);
    tunnels_changed(app);
    Ok(())
}
fn tunnels_changed(app: &AppHandle) {
    let _ = app.emit("tunnels", ());
}

/// Answers typed the first time are used again when a lost connection is restored, so nobody has to sit next to it.
#[derive(Clone, Default)]
struct Typed(Arc<Mutex<HashMap<String, String>>>);
impl Typed {
    fn first(&self, real: AskFn) -> AskFn {
        let all = self.0.clone();
        Arc::new(move |kind, title, text, save| {
            let r = real(kind, title, text, save);
            if let (AskKind::Password, Some(r)) = (kind, &r) {
                all.lock().unwrap().insert(text.into(), r.text.clone());
            }
            r
        })
    }
    /// Gives each answer once per attempt. Anything new, such as a changed server key, counts as a no.
    fn again(&self) -> AskFn {
        let left = Mutex::new(self.0.lock().unwrap().clone());
        Arc::new(move |kind, _, text, _| {
            matches!(kind, AskKind::Password)
                .then(|| left.lock().unwrap().remove(text))
                .flatten()
                .map(|text| Reply { text, save: false })
        })
    }
}

/// Opens a tunnel on a connection of its own. Returns once it works, then keeps it up until `tunnel_stop`.
#[tauri::command]
async fn tunnel_open(
    app: AppHandle,
    c: State<'_, Core>,
    node: Node,
    via: Vec<Node>,
    stored: bool,
    tunnel: Tunnel,
) -> R<()> {
    let id = tunnel.id.clone();
    if tunnel_list(app.state()).iter().any(|r| r.id == id) {
        return Err(t!("This tunnel is already running."));
    }
    let stop = CancellationToken::new();
    let line = Line { state: "connecting", error: String::new(), stop: stop.clone() };
    c.lines.lock().unwrap().insert(id.clone(), line);
    tunnels_changed(&app);
    let key = format!("tunnel-{id}");
    let typed = Typed::default();
    let app2 = app.clone();
    let connect = move |ask: AskFn, on: CancellationToken| {
        let (app, node, via, tunnel) = (app2.clone(), node.clone(), via.clone(), tunnel.clone());
        async move {
            let c = app.state::<Core>();
            let hop = hops_with(&app, &c, ask.clone(), via).await?;
            let s = login_with(&app, &c, ask, &node, stored, hop.as_deref()).await?;
            if let Some(h) = hop {
                keep(s.handle.clone(), h)
            }
            tunnel::start(s.handle.clone(), s.back, tunnel, on).await?;
            anyhow::Ok(s.handle)
        }
    };
    let on = stop.child_token();
    let first = tokio::select! {
        r = connect(typed.first(asker(&app, &key)), on.clone()) => r.map_err(text),
        _ = stop.cancelled() => Err(t!("Cancelled.")),
    };
    let handle = match first {
        Ok(h) => h,
        Err(e) => {
            on.cancel();
            app.state::<Asks>().cancel_tab(&key);
            c.lines.lock().unwrap().remove(&id);
            tunnels_changed(&app);
            return Err(e);
        }
    };
    let state = move |app: &AppHandle, state, error| {
        if let Some(l) = app.state::<Core>().lines.lock().unwrap().get_mut(&id) {
            (l.state, l.error) = (state, error)
        }
        tunnels_changed(app);
    };
    state(&app, "on", String::new());
    tokio::spawn(async move {
        let work = async {
            let (mut handle, mut on) = (handle, on);
            loop {
                while !handle.is_closed() {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await
                }
                on.cancel();
                state(&app, "waiting", t!("Connection lost."));
                let mut pause = 3;
                handle = loop {
                    tokio::time::sleep(std::time::Duration::from_secs(pause)).await;
                    pause = (pause * 2).min(60);
                    on = stop.child_token();
                    match connect(typed.again(), on.clone()).await {
                        Ok(h) => break h,
                        Err(e) => {
                            on.cancel();
                            state(&app, "waiting", text(e))
                        }
                    }
                };
                state(&app, "on", String::new());
            }
        };
        // `tunnel_stop` has already taken it off the list. Dropping the connection closes it
        tokio::select! { _ = work => {}, _ = stop.cancelled() => {} }
    });
    Ok(())
}
#[tauri::command]
fn tunnel_stop(app: AppHandle, c: State<Core>, id: String) {
    if let Some(l) = c.lines.lock().unwrap().remove(&id) {
        l.stop.cancel()
    }
    for t in c.terminals.lock().unwrap().values() {
        if let Some(s) = t.tunnels.lock().unwrap().remove(&id) {
            s.cancel()
        }
    }
    tunnels_changed(&app);
}
#[derive(Serialize)]
struct Running {
    id: String,
    /// "connecting", "on", or "waiting" to connect again.
    state: &'static str,
    error: String,
}
/// All tunnels that run, in tabs or on their own.
#[tauri::command]
fn tunnel_list(c: State<Core>) -> Vec<Running> {
    let mut all: Vec<Running> = c
        .lines
        .lock()
        .unwrap()
        .iter()
        .map(|(id, l)| Running { id: id.clone(), state: l.state, error: l.error.clone() })
        .collect();
    for t in c.terminals.lock().unwrap().values() {
        all.extend(t.tunnels.lock().unwrap().keys().map(|id| Running {
            id: id.clone(),
            state: "on",
            error: String::new(),
        }))
    }
    all
}

#[derive(Serialize)]
struct Ran {
    output: String,
    code: Option<u32>,
}
/// Runs one command on a saved session without opening a tab.
#[tauri::command]
async fn run_command(
    app: AppHandle,
    c: State<'_, Core>,
    tab: String,
    node: Node,
    via: Vec<Node>,
    command: String,
) -> R<Ran> {
    let work = async {
        let hop = hops(&app, &c, &tab, via).await?;
        let s = login(&app, &c, &tab, &node, true, hop.as_deref()).await?;
        ssh::exec_status(&s.handle, &format!("{{ {command}\n}} 2>&1"), std::time::Duration::from_secs(120)).await
    };
    let (output, code) = work.await.map_err(text)?;
    Ok(Ran { output, code })
}

#[tauri::command]
async fn ssh_stats(c: State<'_, Core>, tab: String) -> R<String> {
    ssh::exec(&ssh_of(&c, &tab)?.handle, ssh::STATS).await.map_err(text)
}
#[tauri::command]
async fn ssh_cwd(c: State<'_, Core>, tab: String) -> R<String> {
    let p = ssh::exec(&ssh_of(&c, &tab)?.handle, ssh::CWD).await.map_err(text)?.trim().to_string();
    if p.starts_with('/') { Ok(p) } else { Err(t!("Could not read the terminal's current folder.")) }
}

/// Sends keystrokes to one or more tabs (broadcast typing).
#[tauri::command]
fn term_input(c: State<Core>, tabs: Vec<String>, data: String) {
    let t = c.terminals.lock().unwrap();
    for x in tabs {
        if let Some(t) = t.get(&x) {
            let _ = t.tx.send(TermCmd::Data(data.clone().into_bytes()));
        }
    }
}
#[tauri::command]
fn term_resize(c: State<Core>, tab: String, cols: u16, rows: u16) {
    if let Some(t) = c.terminals.lock().unwrap().get(&tab) {
        let _ = t.tx.send(TermCmd::Resize(cols.max(2), rows.max(1)));
    }
}
#[tauri::command]
fn term_ack(c: State<Core>, tab: String, n: usize) {
    if let Some(t) = c.terminals.lock().unwrap().get(&tab) {
        t.flow.ack(n)
    }
}

/// Ends what a page that is gone has left open, or the server would keep counting it as signed in.
#[tauri::command]
fn close_leftovers(app: AppHandle, c: State<Core>) {
    let mut tabs: Vec<String> = c.terminals.lock().unwrap().keys().cloned().collect();
    tabs.extend(c.screens.lock().unwrap().keys().cloned());
    tabs.extend(c.relays.lock().unwrap().keys().cloned());
    tabs.extend(c.opening.lock().unwrap().keys().cloned());
    for t in tabs {
        close_tab(app.clone(), app.state(), app.state(), t, false)
    }
}

/// With `keep`, the tab is about to reconnect and its transfers wait for it.
#[tauri::command]
fn close_tab(app: AppHandle, a: State<Asks>, c: State<Core>, tab: String, keep: bool) {
    let _ = &app;
    if let Some(t) = c.opening.lock().unwrap().remove(&tab) {
        t.cancel()
    }
    a.cancel_tab(&tab);
    if let Some(t) = c.terminals.lock().unwrap().remove(&tab) {
        let _ = t.tx.send(TermCmd::Close);
        for (_, s) in t.tunnels.lock().unwrap().drain() {
            s.cancel()
        }
        t.stop.cancel();
        tunnels_changed(&app);
    }
    if !keep {
        watch_stop(app.state(), tab.clone());
        c.queue.drop_tab(&tab);
    }
    c.relays.lock().unwrap().remove(&tab);
    c.typed.lock().unwrap().remove(&tab);
    if let Some(s) = c.screens.lock().unwrap().remove(&tab) {
        s.close()
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let _ = app.run_on_main_thread(move || clip::drop_tab(&tab));
    }
}

// ---- RDP ----
#[cfg(any(windows, target_os = "macos"))]
pub mod clip {
    use ironrdp_client::rdp::{RdpClient, RdpInputSender};
    use ironrdp_cliprdr::backend::{ClipboardMessage, ClipboardMessageProxy};
    #[cfg(target_os = "macos")]
    use ironrdp_cliprdr_native::MacClipboard as Native;
    #[cfg(windows)]
    use ironrdp_cliprdr_native::WinClipboard as Native;
    use std::{
        cell::RefCell,
        collections::HashMap,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    /// The second part counts how often files were offered to the server.
    #[derive(Clone, Debug)]
    struct Proxy(RdpInputSender, Arc<AtomicUsize>);
    impl ClipboardMessageProxy for Proxy {
        fn send_clipboard_message(&self, m: ClipboardMessage) {
            let files = matches!(m, ClipboardMessage::SendInitiateFileCopy(_));
            if self.0.send_clipboard(m).is_ok() && files {
                self.1.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    // The clipboard must be created and dropped on the main thread
    thread_local! { static LIVE: RefCell<HashMap<String, (Native, Arc<AtomicUsize>)>> = RefCell::default(); }

    pub fn attach(tab: &str, client: RdpClient) -> RdpClient {
        let offers = Arc::new(AtomicUsize::new(0));
        let proxy = Proxy(client.input_sender(), offers.clone());
        #[cfg(windows)]
        let made = Native::with_file_transfer(proxy, true);
        #[cfg(target_os = "macos")]
        let made = Native::new(proxy);
        match made {
            Ok(c) => {
                // Otherwise text copied in a terminal of this app would not reach the server
                #[cfg(windows)]
                c.set_announce_while_active(true);
                let client = client.with_cliprdr_backend_factory(c.backend_factory());
                LIVE.with_borrow_mut(|m| m.insert(tab.into(), (c, offers)));
                client
            }
            Err(e) => {
                crate::rdp::log(format!("clipboard: {e:?}"));
                client
            }
        }
    }
    /// How often files were offered to the server of this tab. None without a clipboard.
    #[cfg(windows)]
    pub fn offers(tab: &str) -> Option<Arc<AtomicUsize>> {
        LIVE.with_borrow(|m| m.get(tab).map(|c| c.1.clone()))
    }
    /// Copies files, like Ctrl+C in Explorer.
    #[cfg(windows)]
    pub fn copy_files(
        window: windows::Win32::Foundation::HWND,
        paths: &[std::path::PathBuf],
    ) -> windows::core::Result<()> {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::{
            Foundation::{GlobalFree, HANDLE},
            System::{
                DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
                Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
                Ole::CF_HDROP,
            },
            UI::Shell::DROPFILES,
        };
        let head = size_of::<DROPFILES>();
        let mut names: Vec<u16> = vec![];
        for p in paths {
            names.extend(p.as_os_str().encode_wide().chain([0]))
        }
        names.push(0);
        // SAFETY: the block has room for the header and all names, and belongs to Windows once SetClipboardData took it
        unsafe {
            let block = GlobalAlloc(GMEM_MOVEABLE, head + names.len() * 2)?;
            let to = GlobalLock(block).cast::<u8>();
            to.cast::<DROPFILES>().write_unaligned(DROPFILES {
                pFiles: head as u32,
                fWide: true.into(),
                ..Default::default()
            });
            to.add(head).cast::<u16>().copy_from_nonoverlapping(names.as_ptr(), names.len());
            let _ = GlobalUnlock(block);
            let done = OpenClipboard(Some(window)).and_then(|_| {
                let r = EmptyClipboard().and_then(|_| SetClipboardData(CF_HDROP.0.into(), Some(HANDLE(block.0))));
                let _ = CloseClipboard();
                r
            });
            if done.is_err() {
                let _ = GlobalFree(Some(block));
            }
            done.map(drop)
        }
    }
    pub fn drop_tab(tab: &str) {
        LIVE.with_borrow_mut(|m| m.remove(tab));
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn clipboard(app: &AppHandle, tab: &str) -> Option<rdp::Attach> {
    let (app, tab) = (app.clone(), tab.to_string());
    Some(Box::new(move |client| {
        let (tx, rx) = std::sync::mpsc::channel();
        let cell = Arc::new(Mutex::new(Some(client)));
        let c2 = cell.clone();
        let _ = app.run_on_main_thread(move || {
            let c = c2.lock().unwrap().take();
            if let Some(c) = c {
                let _ = tx.send(clip::attach(&tab, c));
            }
        });
        rx.recv().expect("the main thread has stopped")
    }))
}
#[cfg(not(any(windows, target_os = "macos")))]
fn clipboard(_: &AppHandle, _: &str) -> Option<rdp::Attach> {
    None
}

#[derive(Clone, Serialize)]
struct Screen {
    tab: String,
    event: &'static str,
}

#[derive(Clone, Copy, Deserialize)]
struct Area {
    width: i32,
    height: i32,
    scale: u32,
}
/// Opens RDP. The app draws the screen itself.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn open_rdp(
    app: AppHandle,
    c: State<'_, Core>,
    tab: String,
    node: Node,
    via: Vec<Node>,
    stored: bool,
    retry: bool,
    area: Area,
    out: Channel<InvokeResponseBody>,
) -> R<()> {
    let stop = begin(&c, &tab);
    let ask_fn = asker(&app, &tab);
    let work = async {
        let known = c.typed.lock().unwrap().get(&tab).filter(|_| !retry).cloned();
        let password = match known {
            Some(p) => p,
            None => password(&app, &ask_fn, &node, &t!("Enter the Windows password"), stored, retry).await?,
        };
        c.typed.lock().unwrap().insert(tab.clone(), password.clone());
        let (mut host, mut port) = (node.host.clone(), node.port);
        if let Some(h) = hops(&app, &c, &tab, via).await? {
            let t = Tunnel { kind: "L".into(), host: node.host.clone(), host_port: node.port, ..Default::default() };
            port = tunnel::start(h, Default::default(), t, stop.clone()).await?;
            host = "127.0.0.1".into();
        }
        anyhow::Ok((password, host, port))
    };
    let (password, host, port) =
        tokio::select! { r = work => r.map_err(text)?, _ = stop.cancelled() => return Err(t!("Cancelled.")) };
    let (a, t) = (app.clone(), tab.clone());
    let events = Arc::new(move |e| match e {
        rdp::Event::Connected => {
            let _ = a.emit("screen", Screen { tab: t.clone(), event: "connected" });
        }
        rdp::Event::Ready => {
            let _ = a.emit("screen", Screen { tab: t.clone(), event: "ready" });
        }
        rdp::Event::Cursor(e) => {
            let _ = a.emit("screen", Screen { tab: t.clone(), event: e });
        }
        rdp::Event::Pointer(p) => {
            let _ = a.emit("pointer", (t.clone(), base64::prelude::BASE64_STANDARD.encode(p)));
        }
        rdp::Event::Closed(why) => {
            // A session that was replaced must not clean up after its successor
            #[cfg(any(windows, target_os = "macos"))]
            if !stop.is_cancelled() {
                let (a, t) = (a.clone(), t.clone());
                std::thread::spawn(move || {
                    let _ = a.run_on_main_thread(move || clip::drop_tab(&t));
                });
            }
            // An old session must stay silent once its tab was reopened or closed
            if !stop.is_cancelled() {
                rdp::log("closed");
                a.state::<Core>().screens.lock().unwrap().remove(&t);
                stop.cancel();
                closed(&a, &t, why, false);
            }
        }
    });
    #[cfg(any(windows, target_os = "macos"))]
    {
        let t = tab.clone();
        let _ = app.run_on_main_thread(move || clip::drop_tab(&t));
    }
    if let Some(old) = c.screens.lock().unwrap().remove(&tab) {
        old.close()
    }
    rdp::log("rdp: connecting");
    let o = rdp::Options {
        host,
        port,
        user: node.user,
        password,
        width: area.width.clamp(200, 8192) as u16,
        height: area.height.clamp(200, 8192) as u16,
        scale: area.scale,
        admin: node.opt.admin,
        mute: node.opt.mute,
    };
    let (trust, attach) = (c.trust.clone(), clipboard(&app, &tab));
    let s = tokio::task::spawn_blocking(move || rdp::start(o, trust, ask_fn, sink(out), events, attach))
        .await
        .map_err(text)?
        .map_err(text)?;
    c.screens.lock().unwrap().insert(tab, s);
    Ok(())
}
// ---- VNC: the interface speaks RFB, this side only relays bytes ----
#[tauri::command]
async fn open_vnc(
    app: AppHandle,
    c: State<'_, Core>,
    tab: String,
    node: Node,
    via: Vec<Node>,
    out: Channel<InvokeResponseBody>,
) -> R<()> {
    let stop = begin(&c, &tab);
    let work = async {
        let h = hops(&app, &c, &tab, via).await?;
        anyhow::Ok((ssh::dial_via(h.as_deref(), &node.host, node.port).await?, h))
    };
    let (s, hop) =
        tokio::select! { r = work => r.map_err(text)?, _ = stop.cancelled() => return Err(t!("Cancelled.")) };
    let (mut r, mut w) = tokio::io::split(s);
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    c.relays.lock().unwrap().insert(tab.clone(), tx);
    tokio::spawn(async move {
        let up = async {
            while let Some(d) = rx.recv().await {
                if w.write_all(&d).await.is_err() {
                    break;
                }
            }
        };
        let down = async {
            let mut b = vec![0; 64 * 1024];
            while let Ok(n @ 1..) = r.read(&mut b).await {
                if out.send(InvokeResponseBody::Raw(b[..n].to_vec())).is_err() {
                    break;
                }
            }
        };
        tokio::select! { _ = up => {}, _ = down => {}, _ = stop.cancelled() => return }
        drop(hop);
        app.state::<Core>().relays.lock().unwrap().remove(&tab);
        closed(&app, &tab, t!("The VNC session has ended."), false);
    });
    Ok(())
}
#[tauri::command]
fn vnc_send(c: State<Core>, request: Request) {
    let (Some(tab), InvokeBody::Raw(d)) = (request.headers().get("tab").and_then(|t| t.to_str().ok()), request.body())
    else {
        return;
    };
    if let Some(t) = c.relays.lock().unwrap().get(tab) {
        let _ = t.send(d.clone());
    }
}
/// The page speaks VNC itself, so it needs this password. It never gets those of other kinds of sessions.
#[tauri::command(async)]
fn vnc_password(c: State<Core>, id: String) -> Option<String> {
    let mut vnc = false;
    for n in c.store.lock().unwrap().load().ok()?.0 {
        n.walk(&mut |x| vnc |= x.id == id && x.kind == Kind::Vnc)
    }
    vnc.then(|| vault::get(&id)).flatten()
}

// ---- Tools ----
#[tauri::command]
fn list_shells() -> Vec<(String, Vec<String>)> {
    term::shells()
}
#[tauri::command(async)]
fn list_serial() -> Vec<String> {
    term::serial_ports()
}
#[tauri::command]
async fn scan_ports(host: String, ports: String) -> R<Vec<u16>> {
    net::scan(host.trim(), net::ports(&ports).map_err(text)?).await.map_err(text)
}
#[tauri::command]
async fn dns_lookup(host: String) -> R<Vec<String>> {
    net::resolve(host.trim()).await.map_err(text)
}
/// Shares a folder over "http", "ftp" or "tftp" until stopped.
#[tauri::command]
async fn serve_start(
    app: AppHandle,
    c: State<'_, Core>,
    kind: String,
    dir: PathBuf,
    port: u16,
    write: bool,
    password: String,
) -> R<()> {
    if let Some(old) = c.servers.lock().unwrap().remove(&kind) {
        old.stop.cancel()
    }
    if kind == "ftp" && write && password.is_empty() {
        return Err(t!("Set a password before you allow uploads."));
    }
    let log = move |line: String| {
        let _ = app.emit("served", line);
    };
    let share = serve::Share::new(&dir, write, password, log).map_err(text)?;
    let stop = CancellationToken::new();
    let port = serve::start(&kind, port, share, stop.clone()).await.map_err(text)?;
    let urls = serve::addresses().iter().map(|a| format!("{kind}://{a}:{port}/")).collect();
    c.servers.lock().unwrap().insert(kind.clone(), Server { kind, dir, write, urls, stop });
    Ok(())
}
#[tauri::command]
fn serve_stop(c: State<Core>, kind: String) {
    if let Some(s) = c.servers.lock().unwrap().remove(&kind) {
        s.stop.cancel()
    }
}
#[tauri::command]
fn serve_list(c: State<Core>) -> Vec<Server> {
    c.servers.lock().unwrap().values().cloned().collect()
}
#[tauri::command]
async fn wake_on_lan(mac: String) -> R<()> {
    net::wake(&mac).await.map_err(text)
}

/// Creates an Ed25519 key pair and returns the public key. Never overwrites a file.
#[tauri::command(async)]
fn make_key(path: PathBuf, comment: String, passphrase: String) -> R<String> {
    new_key(&path, &comment, &passphrase).map_err(text)
}
pub fn new_key(path: &std::path::Path, comment: &str, passphrase: &str) -> anyhow::Result<String> {
    use russh::keys::{Algorithm, PrivateKey, ssh_key::LineEnding};
    let mut k = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    k.set_comment(comment);
    let public = k.public_key().to_openssh()?;
    if !passphrase.is_empty() {
        k = k.encrypt(&mut rand::rng(), passphrase)?
    }
    let mut o = std::fs::File::options();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)
        .with_context(|| t!("Cannot create {0}", path.display()))?
        .write_all(k.to_openssh(LineEnding::LF)?.as_bytes())?;
    std::fs::write(path.with_added_extension("pub"), format!("{public}\n"))?;
    Ok(public)
}
/// Adds a public key to the server of a connected tab.
#[tauri::command]
async fn install_key(c: State<'_, Core>, tab: String, public: String) -> R<()> {
    let k = russh::keys::PublicKey::from_openssh(public.trim()).map_err(|_| t!("This is not a public key."))?;
    let mut k = k;
    k.set_comment("");
    let line = k.to_openssh().map_err(text)?;
    let cmd = format!(
        "umask 077; mkdir -p ~/.ssh && touch ~/.ssh/authorized_keys && {{ grep -qF '{line}' ~/.ssh/authorized_keys || printf '\\n%s\\n' '{line}' >> ~/.ssh/authorized_keys; }} && echo DA-XONG"
    );
    if ssh::exec(&ssh_of(&c, &tab)?.handle, &cmd).await.map_err(text)?.contains("DA-XONG") {
        Ok(())
    } else {
        Err(t!("The server did not allow writing to ~/.ssh/authorized_keys."))
    }
}

#[tauri::command]
fn set_language(table: HashMap<String, String>) {
    i18n::set(table)
}
#[tauri::command]
fn load_settings(c: State<Core>) -> serde_json::Value {
    std::fs::read(c.dir.join("settings.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(serde_json::Value::Null)
}
#[tauri::command]
fn save_settings(c: State<Core>, settings: serde_json::Value) -> R<()> {
    store::write_atomic(&c.dir.join("settings.json"), &serde_json::to_vec_pretty(&settings).map_err(text)?)
        .map_err(text)
}
#[tauri::command]
fn data_path(c: State<Core>) -> String {
    c.dir.display().to_string()
}
/// Exports the session list, without passwords.
#[tauri::command]
fn export_sessions(path: PathBuf, sessions: Vec<Node>) -> R<()> {
    store::write_atomic(&path, &serde_json::to_vec_pretty(&store::Document { version: 1, sessions }).map_err(text)?)
        .map_err(text)
}

#[tauri::command]
fn rdp_input(c: State<Core>, tab: String, list: Vec<rdp::Input>) {
    if let Some(s) = c.screens.lock().unwrap().get(&tab) {
        s.input(list);
    }
}
/// Sends the whole keyboard to this session, or gives it back. False if only the page can read keys here.
#[tauri::command]
#[cfg_attr(not(windows), allow(unused_variables))]
async fn rdp_keys(window: tauri::WebviewWindow, tab: String, on: bool) -> R<bool> {
    #[cfg(windows)]
    {
        static HOOK: Mutex<Option<(String, keyboard::Hook)>> = Mutex::new(None);
        let mut hook = HOOK.lock().unwrap();
        if !on {
            // Another tab may have it by now
            if hook.as_ref().is_some_and(|h| h.0 == tab) {
                *hook = None
            }
            return Ok(false);
        }
        *hook = None;
        let session = window.state::<Core>().screens.lock().unwrap().get(&tab).cloned();
        let Some(session) = session else { return Ok(false) };
        let (app, t) = (window.app_handle().clone(), tab.clone());
        let full = move || {
            let (app, t) = (app.clone(), t.clone());
            std::thread::spawn(move || app.emit("screen", Screen { tab: t, event: "full" }));
        };
        let new = keyboard::Hook::start(window.hwnd().map_err(text)?.0 as isize, session, full);
        if new.is_none() {
            rdp::log("keyboard: no hook")
        }
        *hook = new.map(|h| (tab, h));
        Ok(hook.is_some())
    }
    #[cfg(not(windows))]
    Ok(false)
}
/// The log of today, or its folder if there is none yet.
#[tauri::command]
fn rdp_log(c: State<Core>) -> PathBuf {
    rdp::log_path().filter(|p| p.exists()).unwrap_or_else(|| c.dir.join("logs"))
}
/// The page got a key that the hook should have taken.
#[tauri::command]
fn rdp_keys_missed() {
    rdp::log("keyboard: the hook was not called, using the page")
}
/// Files were dropped on the screen: copy them, and paste them where the pointer is.
#[tauri::command]
#[cfg_attr(not(windows), allow(unused_variables))]
async fn rdp_drop(window: tauri::WebviewWindow, tab: String, paths: Vec<PathBuf>, x: u16, y: u16) -> R<()> {
    #[cfg(windows)]
    {
        use std::{sync::atomic::Ordering, time::Duration};
        let (tx, rx) = tokio::sync::oneshot::channel();
        let t = tab.clone();
        let app = window.app_handle().clone();
        app.run_on_main_thread(move || {
            let offers = clip::offers(&t).map(|n| (n.load(Ordering::SeqCst), n));
            let _ = tx.send(
                window.hwnd().map_err(text).and_then(|h| clip::copy_files(h, &paths).map_err(text)).map(|_| offers),
            );
        })
        .map_err(text)?;
        let failed = || t!("The server did not take the files. Check that it allows copying files over the clipboard.");
        let (before, offers) = rx.await.map_err(text)??.ok_or_else(failed)?;
        // Reading a large folder takes a while
        for _ in 0..200 {
            if offers.load(Ordering::SeqCst) != before {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await
        }
        if offers.load(Ordering::SeqCst) == before {
            return Err(failed());
        }
        let session = app.state::<Core>().screens.lock().unwrap().get(&tab).cloned().ok_or_else(failed)?;
        let click = |down| rdp::Input::Button { b: 0, down, x, y };
        session.input(vec![click(true), click(false)]);
        // The offer is on its way before these keys; give the server a moment to take it
        tokio::time::sleep(Duration::from_millis(500)).await;
        for (code, down) in [(0x1D, true), (0x2F, true), (0x2F, false), (0x1D, false)] {
            session.input(vec![rdp::Input::Key { code, down }]);
            tokio::time::sleep(Duration::from_millis(20)).await
        }
        Ok(())
    }
    #[cfg(not(windows))]
    Err(t!("Dropping files on a remote screen works on Windows only."))
}
#[tauri::command]
fn rdp_resize(c: State<Core>, tab: String, area: Area) {
    if let Some(s) = c.screens.lock().unwrap().get(&tab) {
        s.resize(area.width.clamp(200, 8192) as u16, area.height.clamp(200, 8192) as u16, area.scale)
    }
}
#[tauri::command]
fn rdp_ack(c: State<Core>, tab: String) {
    if let Some(s) = c.screens.lock().unwrap().get(&tab) {
        s.ack()
    }
}

// ---- File ----
/// The files of a tab. An empty id is this computer.
async fn fs_of(c: &Core, tab: &str) -> R<Fs> {
    if tab.is_empty() {
        return Ok(Fs::Local);
    }
    let (ssh, slot) = c
        .terminals
        .lock()
        .unwrap()
        .get(tab)
        .map(|t| (t.ssh.clone(), t.fs.clone()))
        .ok_or(t!("The session is not connected."))?;
    let mut g = slot.lock().await;
    match &*g {
        Some(f @ Fs::Ftp(_)) => return Ok(f.clone()),
        Some(f) if f.real(".").await.is_ok() => return Ok(f.clone()),
        _ => {}
    }
    let h = ssh.ok_or(t!("This session has no files."))?.handle;
    let f = Fs::Sftp(Arc::new(
        ssh::sftp(&h).await.map_err(|e| t!("The server could not start SFTP: {0}", format!("{e:#}")))?,
    ));
    *g = Some(f.clone());
    Ok(f)
}

#[tauri::command]
async fn fs_list(c: State<'_, Core>, tab: String, path: String) -> R<Listing> {
    fs_of(&c, &tab).await?.open(&path).await.map_err(text)
}

/// Where a session goes. SSH and SFTP see the same files.
fn place_of(n: &Node) -> (String, String) {
    let kind = if n.kind == Kind::Ftp { "ftp" } else { "ssh" };
    (format!("{kind}:{}@{}:{}", n.user, n.host.to_lowercase(), n.port), n.name.clone())
}
fn place_at(c: &Core, tab: &str) -> Option<(String, String)> {
    c.terminals.lock().unwrap().get(tab).map(|t| t.place.clone())
}
/// Changes one file on a server and keeps the old one.
async fn keeping(
    c: &Core,
    tab: &str,
    fs: &Fs,
    path: &str,
    change: impl AsyncFnOnce(&Fs) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let Some((place, name)) = place_at(c, tab).filter(|_| c.history.is_on()) else { return change(fs).await };
    let set = c.history.begin(Action::Edit, &place, &name, None);
    let m = c.history.before(set, fs, path).await?;
    change(fs).await?;
    // The content shows later whether somebody else changed the file
    let sum = fs.read_bytes(path, history::MAX_FILE).await.ok().map(|b| history::hash(&b));
    c.history.after(m, fs, path, sum).await
}

/// Runs something that `cancel_job` can stop.
async fn job<T>(c: &Core, id: &str, f: impl AsyncFnOnce(CancellationToken) -> anyhow::Result<T>) -> R<T> {
    let stop = CancellationToken::new();
    c.jobs.lock().unwrap().insert(id.into(), stop.clone());
    let r = f(stop).await;
    c.jobs.lock().unwrap().remove(id);
    r.map_err(text)
}
#[tauri::command]
fn cancel_job(c: State<Core>, job: String) {
    if let Some(t) = c.jobs.lock().unwrap().get(&job) {
        t.cancel()
    }
}

#[derive(Clone, Serialize)]
struct Found {
    job: String,
    entries: Vec<Entry>,
}
/// Searches a folder and everything below it. Results arrive as "found" events.
#[tauri::command]
async fn fs_find(app: AppHandle, c: State<'_, Core>, tab: String, id: String, dir: String, pattern: String) -> R<()> {
    let s = fs_of(&c, &tab).await?;
    let found = |entries| {
        let _ = app.emit("found", Found { job: id.clone(), entries });
    };
    job(&c, &id, async |stop| files::find(&s, &dir, &pattern, &stop, found).await).await
}
/// What has to be copied to make `target` equal to `source`.
#[tauri::command]
async fn fs_compare(
    c: State<'_, Core>,
    id: String,
    from: String,
    to: String,
    source: String,
    target: String,
) -> R<Vec<transfer::Change>> {
    let (a, b) = (fs_of(&c, &from).await?, fs_of(&c, &to).await?);
    job(&c, &id, async |stop| transfer::compare(&a, &source, &b, &target, &stop).await).await
}
/// Things on a server are kept in the history. If some cannot be kept, nothing is deleted without `force`, and their
/// paths are returned.
#[tauri::command]
async fn fs_delete(c: State<'_, Core>, tab: String, picks: Vec<Pick>, force: bool) -> R<Vec<String>> {
    let s = fs_of(&c, &tab).await?;
    if let Some((place, name)) = place_at(&c, &tab).filter(|_| c.history.is_on()) {
        let picks: Vec<_> = picks.into_iter().map(|p| (p.path, p.dir)).collect();
        return c.history.delete(&s, &place, &name, &picks, force).await.map_err(text);
    }
    for p in picks {
        s.remove(&p.path, p.dir).await.map_err(text)?
    }
    Ok(vec![])
}
/// Creates a folder and returns its path.
#[tauri::command]
async fn fs_mkdir(c: State<'_, Core>, tab: String, dir: String, name: String) -> R<String> {
    let s = fs_of(&c, &tab).await?;
    let p = s.join(&dir, &name);
    s.mkdir(&p).await.map_err(text)?;
    Ok(p)
}
/// Renames or moves something into `dir`.
#[tauri::command]
async fn fs_rename(c: State<'_, Core>, tab: String, from: String, dir: String, name: String) -> R<()> {
    let s = fs_of(&c, &tab).await?;
    let to = s.join(&dir, &name);
    // Changing only upper and lower case is the same file on Windows and macOS
    if to.to_lowercase() != from.to_lowercase() && s.exists(&to).await.map_err(text)? {
        return Err(t!("{0} already exists.", name));
    }
    s.rename(&from, &to).await.map_err(text)?;
    if let Some((place, name)) = place_at(&c, &tab).filter(|_| c.history.is_on())
        && let Ok(Some(is)) = s.stat(&to).await
    {
        let set = c.history.begin(Action::Rename, &place, &name, None);
        c.history.created(set, &to, Some(&from), Was::from(is)).map_err(text)?
    }
    Ok(())
}
#[tauri::command]
async fn fs_read(c: State<'_, Core>, tab: String, path: String) -> R<Response> {
    Ok(Response::new(fs_of(&c, &tab).await?.read_text(&path).await.map_err(text)?.into_bytes()))
}
#[tauri::command]
async fn fs_write(c: State<'_, Core>, tab: String, path: String, content: String) -> R<()> {
    let s = fs_of(&c, &tab).await?;
    keeping(&c, &tab, &s, &path, async |s| s.write_text(&path, &content).await).await.map_err(text)
}
/// `files` and `dirs` also change what is inside the picked folders.
#[tauri::command]
async fn fs_chmod(c: State<'_, Core>, tab: String, picks: Vec<Pick>, mode: u32, files: bool, dirs: bool) -> R<()> {
    let (s, mode) = (fs_of(&c, &tab).await?, mode & 0o7777);
    for p in picks {
        if p.dir && (files || dirs) {
            s.chmod_all(&p.path, mode, files, dirs).await.map_err(text)?
        }
        // "Files only" leaves the folder itself alone, or it could no longer be opened
        if !(p.dir && files && !dirs) {
            s.chmod(&p.path, mode).await.map_err(text)?
        }
    }
    Ok(())
}
#[tauri::command(async)]
fn open_local(path: String) -> R<()> {
    tauri_plugin_opener::open_path(path, None::<&str>).map_err(text)
}
/// Opens a file of this computer in the editor chosen in Settings.
#[tauri::command(async)]
fn edit_local(path: String, editor: String) -> R<()> {
    edit::start(&editor, std::path::Path::new(&path)).map_err(text)
}
#[tauri::command(async)]
fn reveal_local(path: String) -> R<()> {
    tauri_plugin_opener::reveal_item_in_dir(path).map_err(text)
}
/// Opens a server file in a program of this computer and uploads it again whenever it is saved.
#[tauri::command]
async fn edit_outside(app: AppHandle, c: State<'_, Core>, tab: String, path: String, editor: String) -> R<()> {
    let s = fs_of(&c, &tab).await?;
    edit::open(app, c.dir.join("edit"), tab, s, path, editor).await.map_err(text)
}

// ---- Transfers. An empty tab id is this computer ----
#[tauri::command]
async fn transfer_add(
    c: State<'_, Core>,
    from: String,
    to: String,
    picks: Vec<Pick>,
    dir: String,
    rule: transfer::Rule,
) -> R<usize> {
    c.queue.add(&from, &to, picks, &dir, rule).await.map_err(text)
}

// ---- History ----
#[derive(Serialize)]
struct Shown {
    #[serde(flatten)]
    set: history::Set,
    /// A tab is connected to this place, so it can be undone right away.
    online: bool,
}
#[tauri::command]
fn history_list(c: State<Core>) -> Vec<Shown> {
    let here: std::collections::HashSet<String> =
        c.terminals.lock().unwrap().values().map(|t| t.place.0.clone()).collect();
    c.history.sets().into_iter().map(|set| Shown { online: here.contains(&set.head.place), set }).collect()
}
/// The present content of an item, empty if it is gone.
#[tauri::command]
async fn history_now(c: State<'_, Core>, id: u64, item: usize) -> R<Response> {
    let (_, fs) = fs_for(&c, id).await?;
    let set = c.history.set(id).map_err(text)?;
    let path = &set.items.get(item).ok_or(t!("This entry is no longer in the history."))?.path;
    let there = fs.stat(path).await.map_err(text)?.is_some_and(|s| !s.dir);
    let b = if there { fs.read_bytes(path, history::MAX_FILE).await.map_err(text)? } else { vec![] };
    Ok(Response::new(b))
}
/// Whether an FTP session is encrypted. True for everything else that has files.
#[tauri::command]
async fn files_encrypted(c: State<'_, Core>, tab: String) -> R<bool> {
    Ok(match fs_of(&c, &tab).await? {
        Fs::Ftp(f) => f.lock().await.encrypted(),
        _ => true,
    })
}
#[tauri::command]
fn history_place(c: State<Core>, tab: String) -> Option<String> {
    place_at(&c, &tab).map(|p| p.0)
}
/// The files of any tab that is connected to the place of a set.
async fn fs_for(c: &Core, id: u64) -> R<(String, Fs)> {
    let head = c.history.set(id).map_err(text)?.head;
    let tab = c.terminals.lock().unwrap().iter().find(|(_, t)| t.place.0 == head.place).map(|(k, _)| k.clone());
    let tab = tab.ok_or(t!("Connect to {0} first.", head.name))?;
    let fs = fs_of(c, &tab).await?;
    Ok((tab, fs))
}
#[tauri::command]
async fn history_check(c: State<'_, Core>, id: u64) -> R<Vec<Check>> {
    let (_, fs) = fs_for(&c, id).await?;
    c.history.check(id, &fs).await.map_err(text)
}
#[tauri::command]
async fn history_undo(c: State<'_, Core>, id: u64, picks: Vec<usize>, force: Vec<usize>) -> R<Report> {
    let (tab, fs) = fs_for(&c, id).await?;
    let set = c.history.set(id).map_err(text)?;
    if picks.iter().filter_map(|n| set.items.get(*n)).any(|i| c.queue.busy_with(&tab, &i.path)) {
        return Err(t!("Files of this entry are still being transferred. Wait for them, or stop them."));
    }
    c.history.undo(id, &picks, &force, &fs).await.map_err(text)
}
/// The kept content of an item, for the comparison.
#[tauri::command]
async fn history_read(c: State<'_, Core>, id: u64, item: usize) -> R<Response> {
    c.history.ready().await;
    Ok(Response::new(kept(&c, id, item).map_err(text)?))
}
#[tauri::command]
async fn history_save(c: State<'_, Core>, id: u64, item: usize, path: PathBuf) -> R<()> {
    c.history.ready().await;
    let b = kept(&c, id, item).map_err(text)?;
    tokio::fs::write(path, b).await.map_err(text)
}
fn kept(c: &Core, id: u64, item: usize) -> anyhow::Result<Vec<u8>> {
    let set = c.history.set(id)?;
    let was = set.items.get(item).and_then(|i| i.before.as_ref()).and_then(|b| b.hash.as_deref());
    c.history.content(was.context(t!("The kept copy is missing."))?)
}
/// Without ids, everything goes.
#[tauri::command(async)]
fn history_forget(c: State<Core>, ids: Vec<u64>) {
    let ids = if ids.is_empty() { c.history.sets().iter().map(|s| s.head.id).collect() } else { ids };
    c.history.forget(&ids);
    c.history.prune()
}
/// Bytes in use, and whether they are encrypted.
#[tauri::command(async)]
fn history_size(c: State<Core>) -> (u64, bool) {
    (c.history.size(), c.history.sealed())
}
#[tauri::command]
fn history_setup(c: State<Core>, on: bool, max_mb: u64, days: u64) {
    c.history.configure(on, max_mb.clamp(50, 1 << 20) << 20, days.clamp(1, 3650))
}
#[tauri::command]
async fn transfer_do(c: State<'_, Core>, action: String, ids: Vec<u64>) -> R<()> {
    match action.as_str() {
        "stop" => c.queue.stop(&ids),
        "start" => c.queue.start(&ids),
        "remove" => c.queue.remove(&ids).await,
        "pause" => c.queue.pause(true),
        _ => c.queue.pause(false),
    }
    Ok(())
}
#[tauri::command]
async fn transfer_resolve(c: State<'_, Core>, ids: Vec<u64>, rule: transfer::Rule) -> R<()> {
    c.queue.resolve(&ids, rule);
    Ok(())
}
#[derive(Clone, Serialize)]
struct Watched {
    tab: String,
    error: String,
}
/// Uploads what changes in `root` to `target` until stopped or the tab is closed.
#[tauri::command]
async fn watch_start(app: AppHandle, c: State<'_, Core>, tab: String, root: PathBuf, target: String) -> R<()> {
    let stop = CancellationToken::new();
    let job = watch::Job { root: root.clone(), tab: tab.clone(), target: target.clone() };
    let t = tab.clone();
    let tell = move |error| {
        let _ = app.emit("watched", Watched { tab: t.clone(), error });
    };
    watch::start(c.queue.clone(), job, stop.clone(), tell).await.map_err(text)?;
    if let Some(old) = c.watches.lock().unwrap().insert(tab, Watch { root, target, stop }) {
        old.stop.cancel()
    }
    Ok(())
}
#[tauri::command]
fn watch_stop(c: State<Core>, tab: String) {
    if let Some(w) = c.watches.lock().unwrap().remove(&tab) {
        w.stop.cancel()
    }
}
#[tauri::command]
fn watch_get(c: State<Core>, tab: String) -> Option<Watch> {
    c.watches.lock().unwrap().get(&tab).cloned()
}
/// `limit` is in KB per second, 0 for none.
#[tauri::command]
async fn transfer_setup(c: State<'_, Core>, max: usize, limit: u64, keep_time: bool) -> R<()> {
    c.queue.configure(max, limit * 1024, keep_time);
    Ok(())
}

/// Uses a "data" folder next to the executable if there is one (portable mode).
fn data_dir() -> PathBuf {
    let near = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("data"))).filter(|p| p.is_dir());
    near.or_else(|| dirs::config_dir().map(|d| d.join("DevQNTerm"))).unwrap_or_else(|| "data".into())
}

pub fn run() {
    let dir = data_dir();
    // Host names and user names are nobody else's business on a shared computer. On Windows the profile is private
    #[cfg(unix)]
    {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700));
    }
    edit::clean(&dir.join("edit"));
    vault::setup(&dir);
    rdp::log_to(dir.join("logs"));
    let handle: Arc<std::sync::OnceLock<AppHandle>> = Arc::default();
    let h = handle.clone();
    let connect: transfer::Connect = Arc::new(move |tab| {
        let app = h.get().cloned();
        Box::pin(async move { fs_of(&app?.state::<Core>(), &tab).await.ok() })
    });
    let queue = Queue::new(connect);
    let history = History::open(&dir);
    let h = handle.clone();
    queue.remember_in(history.clone(), Arc::new(move |tab| place_at(&h.get()?.state::<Core>(), tab)));
    let kept = history.clone();
    std::thread::spawn(move || {
        kept.set_key(vault::history_key());
        loop {
            // Not right away: the settings with the limits come from the page
            std::thread::sleep(std::time::Duration::from_secs(120));
            kept.prune();
            std::thread::sleep(std::time::Duration::from_secs(3600))
        }
    });
    let core = Core {
        queue,
        history,
        store: Mutex::new(Store::new(&dir)),
        trust: Arc::new(TrustStore::new(&dir)),
        terminals: Default::default(),
        screens: Default::default(),
        typed: Default::default(),
        opening: Default::default(),
        jobs: Default::default(),
        servers: Default::default(),
        watches: Default::default(),
        lines: Default::default(),
        relays: Default::default(),
        dir,
    };
    tauri::Builder::default()
        // Windows does not call the keyboard hook of a program that also listens to raw input, which Tauri does by default
        .device_event_filter(tauri::DeviceEventFilter::Always)
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(core)
        .manage(Asks::default())
        .setup(move |app| {
            let app = app.handle().clone();
            let _ = handle.set(app.clone());
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                    if let Some(u) = app.state::<Core>().queue.changes() {
                        let _ = app.emit("transfers", u);
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            load_sessions,
            save_sessions,
            find_imports,
            import_sessions,
            set_language,
            has_password,
            set_password,
            delete_password,
            copy_password,
            master_status,
            master_unlock,
            master_lock,
            master_set,
            serve_start,
            serve_stop,
            serve_list,
            answer,
            open_terminal,
            tunnel_open,
            tunnel_stop,
            tunnel_list,
            run_command,
            ssh_stats,
            ssh_cwd,
            open_vnc,
            vnc_send,
            vnc_password,
            list_shells,
            list_serial,
            scan_ports,
            dns_lookup,
            wake_on_lan,
            make_key,
            install_key,
            load_settings,
            save_settings,
            data_path,
            export_sessions,
            term_input,
            term_resize,
            term_ack,
            close_tab,
            close_leftovers,
            open_rdp,
            rdp_input,
            rdp_resize,
            rdp_keys,
            rdp_keys_missed,
            rdp_log,
            rdp_drop,
            rdp_ack,
            fs_list,
            fs_find,
            fs_compare,
            fs_delete,
            fs_mkdir,
            fs_rename,
            fs_read,
            fs_write,
            fs_chmod,
            cancel_job,
            open_local,
            edit_local,
            reveal_local,
            edit_outside,
            transfer_add,
            history_list,
            history_place,
            history_now,
            files_encrypted,
            history_check,
            history_undo,
            history_read,
            history_save,
            history_forget,
            history_size,
            history_setup,
            transfer_do,
            transfer_resolve,
            transfer_setup,
            watch_start,
            watch_stop,
            watch_get
        ])
        .run(tauri::generate_context!())
        .expect("could not start DevQN Term");
}
