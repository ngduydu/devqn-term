#[macro_use]
pub mod i18n;
pub mod ask;
#[cfg(windows)]
pub mod axhost;
pub mod edit;
pub mod files;
pub mod ftp;
pub mod import;
pub mod net;
pub mod rdp;
#[cfg(windows)]
pub mod rdpwin;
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
    /// RDP passwords of open tabs, so that changing the engine does not ask again.
    typed: Mutex<HashMap<String, String>>,
    /// Cancels tabs that are still connecting.
    opening: Mutex<HashMap<String, CancellationToken>>,
    jobs: Mutex<HashMap<String, CancellationToken>>,
    queue: Arc<Queue>,
    /// The small file servers, by kind.
    servers: Mutex<HashMap<String, Server>>,
    /// Watched folders, by tab.
    watches: Mutex<HashMap<String, Watch>>,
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
    let mut last: Option<Arc<Handle>> = None;
    for n in via {
        let r = login(app, c, tab, &n, true, last.as_deref()).await.with_context(|| t!("Jump host {0}", n.name))?;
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
    let target = ssh::Target { host: n.host.clone(), port: n.port, user: n.user.clone(), key_path: n.key_path.clone() };
    let pass = if stored { saved(&n.id).await } else { None };
    let r = ssh::connect(&target, pass, stored, c.trust.clone(), asker(app, tab), via).await?;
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
        anyhow::Ok((ssh, stream, shell))
    };
    let (ssh, stream, shell) =
        tokio::select! { r = work => r.map_err(text)?, _ = stop.cancelled() => return Err(t!("Cancelled.")) };
    let tunnels = Arc::default();
    c.terminals
        .lock()
        .unwrap()
        .insert(tab.clone(), Terminal { tx, flow: flow.clone(), ssh: ssh.clone(), fs, tunnels, stop: stop.clone() });
    c.queue.retry_tab(&tab);
    if ssh.is_some() {
        for t in node.opt.tunnels.iter().filter(|t| t.auto).cloned() {
            let what = t.port;
            if let Err(e) = tunnel_start(app.clone(), app.state(), tab.clone(), t).await {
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
                (Kind::Ftp, ..) => {
                    while !matches!(rx.recv().await, None | Some(TermCmd::Close)) {}
                    Ok(())
                }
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

#[tauri::command]
async fn tunnel_start(_app: AppHandle, c: State<'_, Core>, tab: String, tunnel: Tunnel) -> R<u16> {
    let s = ssh_of(&c, &tab)?;
    let map =
        c.terminals.lock().unwrap().get(&tab).map(|t| t.tunnels.clone()).ok_or(t!("The session is not connected."))?;
    if map.lock().unwrap().contains_key(&tunnel.id) {
        return Err(t!("This tunnel is already running."));
    }
    let (stop, id) = (CancellationToken::new(), tunnel.id.clone());
    let port = tunnel::start(s.handle, s.back, tunnel, stop.clone()).await.map_err(text)?;
    map.lock().unwrap().insert(id, stop);
    Ok(port)
}
#[tauri::command]
fn tunnel_stop(c: State<Core>, tab: String, id: String) {
    if let Some(t) = c.terminals.lock().unwrap().get(&tab)
        && let Some(s) = t.tunnels.lock().unwrap().remove(&id)
    {
        s.cancel()
    }
}
#[tauri::command]
fn tunnel_list(c: State<Core>, tab: String) -> Vec<String> {
    c.terminals
        .lock()
        .unwrap()
        .get(&tab)
        .map(|t| t.tunnels.lock().unwrap().keys().cloned().collect())
        .unwrap_or_default()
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
        let _ = app.run_on_main_thread(move || {
            #[cfg(windows)]
            rdpwin::close(&tab);
            clip::drop_tab(&tab)
        });
    }
}

// ---- RDP ----
#[cfg(any(windows, target_os = "macos"))]
mod clip {
    use ironrdp_client::rdp::{RdpClient, RdpInputSender};
    use ironrdp_cliprdr::backend::{ClipboardMessage, ClipboardMessageProxy};
    #[cfg(target_os = "macos")]
    use ironrdp_cliprdr_native::MacClipboard as Native;
    #[cfg(windows)]
    use ironrdp_cliprdr_native::WinClipboard as Native;
    use std::{cell::RefCell, collections::HashMap};

    #[derive(Clone, Debug)]
    struct Proxy(RdpInputSender);
    impl ClipboardMessageProxy for Proxy {
        fn send_clipboard_message(&self, m: ClipboardMessage) {
            let _ = self.0.send_clipboard(m);
        }
    }

    // The clipboard must be created and dropped on the main thread
    thread_local! { static LIVE: RefCell<HashMap<String, Native>> = RefCell::default(); }

    pub fn attach(tab: &str, client: RdpClient) -> RdpClient {
        match Native::new(Proxy(client.input_sender())) {
            Ok(c) => {
                let client = client.with_cliprdr_backend_factory(c.backend_factory());
                LIVE.with_borrow_mut(|m| m.insert(tab.into(), c));
                client
            }
            Err(_) => client,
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
#[cfg_attr(not(windows), allow(dead_code))]
struct Area {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    scale: u32,
}
#[cfg(windows)]
impl From<Area> for rdpwin::Rect {
    fn from(a: Area) -> Self {
        Self { x: a.x, y: a.y, width: a.width, height: a.height, scale: a.scale }
    }
}

/// Opens RDP. Returns "native" when the Windows control is used, "rust" when the app draws the screen itself.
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
    engine: String,
    out: Channel<InvokeResponseBody>,
) -> R<&'static str> {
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
        rdp::Event::FullScreen => {
            let _ = a.emit("screen", Screen { tab: t.clone(), event: "fullscreen" });
        }
        rdp::Event::Closed(why) => {
            // A session that was replaced must not clean up after its successor
            #[cfg(any(windows, target_os = "macos"))]
            if !stop.is_cancelled() {
                // Do not destroy the control inside its own event
                let (a, t) = (a.clone(), t.clone());
                std::thread::spawn(move || {
                    let _ = a.run_on_main_thread(move || {
                        clip::drop_tab(&t);
                        #[cfg(windows)]
                        rdpwin::close(&t);
                    });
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
    #[cfg(windows)]
    if (engine == "windows" || engine == "hardware") && rdpwin::available() {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let (a, t, events) = (app.clone(), tab.clone(), events.clone());
        let o = rdpwin::Options {
            host: host.clone(),
            port,
            user: node.user.clone(),
            password: password.clone(),
            opt: node.opt.clone(),
            hardware: engine == "hardware",
        };
        app.run_on_main_thread(move || {
            rdpwin::close(&t);
            clip::drop_tab(&t);
            let _ = tx.send(rdpwin::open(&a, &t, o, area.into(), move |e| events(e)));
        })
        .map_err(text)?;
        // If Windows cannot embed its control, go on with the built-in engine
        if rx.await.map_err(text)?.is_ok() {
            return Ok("native");
        }
    } else {
        let t = tab.clone();
        let _ = app.run_on_main_thread(move || {
            rdpwin::close(&t);
            clip::drop_tab(&t)
        });
    }
    #[cfg(not(windows))]
    let _ = engine;
    if let Some(old) = c.screens.lock().unwrap().remove(&tab) {
        old.close()
    }
    rdp::log("built-in engine: connecting");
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
    Ok("rust")
}
/// Moves the Windows RDP window over its empty area in the interface.
#[tauri::command]
fn rdp_place(app: AppHandle, tab: String, area: Area, show: bool, resize: bool) {
    #[cfg(windows)]
    {
        let _ = app.run_on_main_thread(move || rdpwin::place(&tab, area.into(), show, resize));
    }
    #[cfg(not(windows))]
    let _ = (app, tab, area, show, resize);
}
/// What the Windows RDP control shows right now: "picture", "black", "outside" or "unknown".
#[tauri::command]
async fn rdp_check(app: AppHandle, tab: String) -> R<&'static str> {
    #[cfg(windows)]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(rdpwin::spot(&tab));
        })
        .map_err(text)?;
        let area = match rx.await.map_err(text)? {
            Ok(r) => r,
            Err(why) => return Ok(why),
        };
        let lit = tokio::task::spawn_blocking(move || axhost::capture(area)).await.map_err(text)?;
        rdp::log(format!("native: shows {}", lit.map_or("?".into(), |n| format!("{n}% picture"))));
        Ok(match lit {
            Some(0) => "black",
            Some(_) => "picture",
            None => "unknown",
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (app, tab);
        Ok("unknown")
    }
}
#[tauri::command]
fn rdp_focus(app: AppHandle, tab: String) {
    #[cfg(windows)]
    {
        let _ = app.run_on_main_thread(move || rdpwin::focus(&tab));
    }
    #[cfg(not(windows))]
    let _ = (app, tab);
}
/// Opens the Windows Remote Desktop app. The password never goes on the command line; mstsc asks for it.
#[tauri::command]
fn open_mstsc(host: String, port: u16) -> R<()> {
    if !cfg!(windows) {
        return Err(t!("Only available on Windows."));
    }
    std::process::Command::new("mstsc.exe").arg(format!("/v:{host}:{port}")).spawn().map(|_| ()).map_err(text)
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
#[tauri::command(async)]
fn vnc_password(id: String) -> Option<String> {
    vault::get(&id)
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
        s.input(list)
    }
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
#[tauri::command]
async fn fs_delete(c: State<'_, Core>, tab: String, picks: Vec<Pick>) -> R<()> {
    let s = fs_of(&c, &tab).await?;
    for p in picks {
        s.remove(&p.path, p.dir).await.map_err(text)?
    }
    Ok(())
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
    s.rename(&from, &to).await.map_err(text)
}
#[tauri::command]
async fn fs_read(c: State<'_, Core>, tab: String, path: String) -> R<Response> {
    Ok(Response::new(fs_of(&c, &tab).await?.read_text(&path).await.map_err(text)?.into_bytes()))
}
#[tauri::command]
async fn fs_write(c: State<'_, Core>, tab: String, path: String, content: String) -> R<()> {
    fs_of(&c, &tab).await?.write_text(&path, &content).await.map_err(text)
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
    edit::clean(&dir.join("edit"));
    vault::setup(&dir);
    rdp::log_to(dir.join("logs").join("rdp.log"));
    let handle: Arc<std::sync::OnceLock<AppHandle>> = Arc::default();
    let h = handle.clone();
    let connect: transfer::Connect = Arc::new(move |tab| {
        let app = h.get().cloned();
        Box::pin(async move { fs_of(&app?.state::<Core>(), &tab).await.ok() })
    });
    let core = Core {
        queue: Queue::new(connect),
        store: Mutex::new(Store::new(&dir)),
        trust: Arc::new(TrustStore::new(&dir)),
        terminals: Default::default(),
        screens: Default::default(),
        typed: Default::default(),
        opening: Default::default(),
        jobs: Default::default(),
        servers: Default::default(),
        watches: Default::default(),
        relays: Default::default(),
        dir,
    };
    tauri::Builder::default()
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
            tunnel_start,
            tunnel_stop,
            tunnel_list,
            run_command,
            ssh_stats,
            ssh_cwd,
            rdp_place,
            rdp_check,
            rdp_focus,
            open_mstsc,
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
            open_rdp,
            rdp_input,
            rdp_resize,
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
            reveal_local,
            edit_outside,
            transfer_add,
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
