pub mod ask;
pub mod files;
pub mod moba;
pub mod rdp;
pub mod ssh;
pub mod store;
pub mod term;
pub mod trust;
pub mod vault;

use std::{collections::HashMap, path::PathBuf, sync::{Arc, Mutex}};
use ask::{Asks, AskKind, Reply, asker};
use russh_sftp::client::SftpSession;
use serde::Serialize;
use store::{Node, Store};
use tauri::{AppHandle, Emitter, Manager, State, ipc::{Channel, InvokeResponseBody, Response}};
use term::{Flow, TermCmd};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use trust::TrustStore;

type R<T> = Result<T, String>;
fn text(e: impl Into<anyhow::Error>) -> String { format!("{:#}", e.into()) }

struct Terminal { tx: mpsc::UnboundedSender<TermCmd>, flow: Flow, ssh: Option<Ssh>, stop: CancellationToken }
struct Ssh { handle: Arc<russh::client::Handle<ssh::Verifier>>, sftp: Arc<tokio::sync::Mutex<Option<Arc<SftpSession>>>> }

struct Core {
    store: Mutex<Store>,
    trust: Arc<TrustStore>,
    terminals: Mutex<HashMap<String, Terminal>>,
    screens: Mutex<HashMap<String, rdp::Session>>,
    /// Hủy tab đang kết nối dở.
    opening: Mutex<HashMap<String, CancellationToken>>,
    jobs: Mutex<HashMap<String, CancellationToken>>,
}

#[derive(Serialize)]
struct Loaded { sessions: Vec<Node>, from_backup: bool }

#[tauri::command]
fn load_sessions(c: State<Core>) -> R<Loaded> {
    let (sessions, from_backup) = c.store.lock().unwrap().load().map_err(text)?;
    Ok(Loaded { sessions, from_backup })
}
#[tauri::command]
fn save_sessions(c: State<Core>, sessions: Vec<Node>) -> R<()> { c.store.lock().unwrap().save(sessions).map_err(text) }

#[tauri::command]
fn find_moba() -> Option<moba::Candidate> {
    let dirs: Vec<PathBuf> = [dirs::config_dir(), dirs::document_dir()].into_iter().flatten().map(|d| d.join("MobaXterm")).collect();
    moba::find(&dirs)
}
#[derive(Serialize)]
struct Merged { sessions: Vec<Node>, added: usize, existing: usize, skipped: usize }
#[tauri::command]
fn import_moba(path: PathBuf, mut sessions: Vec<Node>) -> R<Merged> {
    let i = moba::import_file(&path).map_err(text)?;
    if i.count == 0 { return Err("Không tìm thấy phiên SSH hay RDP nào trong file này.".into()) }
    let (added, existing) = store::merge(&mut sessions, i.nodes);
    Ok(Merged { sessions, added, existing, skipped: i.skipped })
}

#[tauri::command(async)]
fn has_password(id: String) -> bool { vault::get(&id).is_some() }
#[tauri::command(async)]
fn set_password(id: String, password: String) -> R<()> { vault::set(&id, &password) }
#[tauri::command(async)]
fn delete_password(id: String) -> R<()> { vault::delete(&id) }

#[tauri::command(async)]
fn copy_password(from: String, to: String) -> R<()> { vault::get(&from).map_or(Ok(()), |p| vault::set(&to, &p)) }

#[tauri::command]
fn answer(a: State<Asks>, id: u64, reply: Option<Reply>) { a.answer(id, reply) }

#[derive(Clone, Serialize)]
struct Closed { tab: String, reason: String }
fn closed(app: &AppHandle, tab: &str, reason: String) { let _ = app.emit("closed", Closed { tab: tab.into(), reason }); }

fn begin(c: &Core, tab: &str) -> CancellationToken {
    let t = CancellationToken::new();
    if let Some(old) = c.opening.lock().unwrap().insert(tab.into(), t.clone()) { old.cancel() }
    t
}

fn sink(out: Channel<InvokeResponseBody>) -> Arc<dyn Fn(Vec<u8>) + Send + Sync> { Arc::new(move |d| { let _ = out.send(InvokeResponseBody::Raw(d)); }) }

/// Mở terminal. Có `node` là SSH, không có là shell trên máy này. Lệnh trả về khi đã kết nối xong.
#[tauri::command]
async fn open_terminal(app: AppHandle, c: State<'_, Core>, tab: String, node: Option<Node>, stored: bool, cols: u16, rows: u16, out: Channel<InvokeResponseBody>) -> R<()> {
    let stop = begin(&c, &tab);
    let (tx, rx) = mpsc::unbounded_channel();
    let flow = Flow::new(sink(out));
    let ssh = match &node {
        None => None,
        Some(n) => {
            let id = n.id.clone();
            let saved = if stored { tokio::task::spawn_blocking(move || vault::get(&id)).await.ok().flatten() } else { None };
            let target = ssh::Target { host: n.host.clone(), port: n.port, user: n.user.clone(), key_path: n.key_path.clone() };
            let r = tokio::select! {
                r = ssh::connect(&target, saved, stored, c.trust.clone(), asker(&app, &tab)) => r.map_err(text)?,
                _ = stop.cancelled() => return Err("Đã hủy.".into()),
            };
            if let Some(p) = r.save {
                let id = n.id.clone();
                if let Ok(Err(e)) = tokio::task::spawn_blocking(move || vault::set(&id, &p)).await { let _ = app.emit("notice", e); }
            }
            Some(Ssh { handle: Arc::new(r.handle), sftp: Default::default() })
        }
    };
    let handle = ssh.as_ref().map(|s| s.handle.clone());
    c.terminals.lock().unwrap().insert(tab.clone(), Terminal { tx, flow: flow.clone(), ssh, stop: stop.clone() });
    tokio::spawn(async move {
        let run = async { match handle { Some(h) => ssh::shell(&h, cols, rows, rx, flow).await, None => term::local(cols, rows, rx, flow).await } };
        let r = tokio::select! { r = run => r, _ = stop.cancelled() => return };
        app.state::<Core>().terminals.lock().unwrap().remove(&tab);
        closed(&app, &tab, r.map_or_else(|e| format!("Mất kết nối: {e:#}"), |_| "Phiên đã kết thúc.".into()));
    });
    Ok(())
}

/// Gửi phím tới một hoặc nhiều tab ("Gõ nhiều máy").
#[tauri::command]
fn term_input(c: State<Core>, tabs: Vec<String>, data: String) {
    let t = c.terminals.lock().unwrap();
    for x in tabs { if let Some(t) = t.get(&x) { let _ = t.tx.send(TermCmd::Data(data.clone().into_bytes())); } }
}
#[tauri::command]
fn term_resize(c: State<Core>, tab: String, cols: u16, rows: u16) {
    if let Some(t) = c.terminals.lock().unwrap().get(&tab) { let _ = t.tx.send(TermCmd::Resize(cols.max(2), rows.max(1))); }
}
#[tauri::command]
fn term_ack(c: State<Core>, tab: String, n: usize) { if let Some(t) = c.terminals.lock().unwrap().get(&tab) { t.flow.ack(n) } }

#[tauri::command]
fn close_tab(a: State<Asks>, c: State<Core>, tab: String) {
    if let Some(t) = c.opening.lock().unwrap().remove(&tab) { t.cancel() }
    a.cancel_tab(&tab);
    if let Some(t) = c.terminals.lock().unwrap().remove(&tab) { let _ = t.tx.send(TermCmd::Close); t.stop.cancel(); }
    if let Some(s) = c.screens.lock().unwrap().remove(&tab) { s.close() }
}

// ---- RDP ----
#[cfg(any(windows, target_os = "macos"))]
mod clip {
    use std::{cell::RefCell, collections::HashMap};
    use ironrdp_cliprdr::backend::{ClipboardMessage, ClipboardMessageProxy};
    use ironrdp_client::rdp::{RdpClient, RdpInputSender};
    #[cfg(windows)]
    use ironrdp_cliprdr_native::WinClipboard as Native;
    #[cfg(target_os = "macos")]
    use ironrdp_cliprdr_native::MacClipboard as Native;

    #[derive(Clone, Debug)]
    struct Proxy(RdpInputSender);
    impl ClipboardMessageProxy for Proxy { fn send_clipboard_message(&self, m: ClipboardMessage) { let _ = self.0.send_clipboard(m); } }

    // Clipboard chỉ được tạo và hủy ở luồng chính
    thread_local! { static LIVE: RefCell<HashMap<String, Native>> = RefCell::default(); }

    pub fn attach(tab: &str, client: RdpClient) -> RdpClient {
        match Native::new(Proxy(client.input_sender())) {
            Ok(c) => { let client = client.with_cliprdr_backend_factory(c.backend_factory()); LIVE.with_borrow_mut(|m| m.insert(tab.into(), c)); client }
            Err(_) => client,
        }
    }
    pub fn drop_tab(tab: &str) { LIVE.with_borrow_mut(|m| m.remove(tab)); }
}

#[cfg(any(windows, target_os = "macos"))]
fn clipboard(app: &AppHandle, tab: &str) -> Option<rdp::Attach> {
    let (app, tab) = (app.clone(), tab.to_string());
    Some(Box::new(move |client| {
        let (tx, rx) = std::sync::mpsc::channel();
        let cell = Arc::new(Mutex::new(Some(client)));
        let c2 = cell.clone();
        let _ = app.run_on_main_thread(move || { let c = c2.lock().unwrap().take(); if let Some(c) = c { let _ = tx.send(clip::attach(&tab, c)); } });
        rx.recv().expect("luồng chính đã dừng")
    }))
}
#[cfg(not(any(windows, target_os = "macos")))]
fn clipboard(_: &AppHandle, _: &str) -> Option<rdp::Attach> { None }

#[derive(Clone, Serialize)]
struct Screen { tab: String, event: &'static str }

#[tauri::command]
async fn open_rdp(app: AppHandle, c: State<'_, Core>, tab: String, node: Node, stored: bool, retry: bool, width: u16, height: u16, scale: u32, out: Channel<InvokeResponseBody>) -> R<()> {
    let stop = begin(&c, &tab);
    let id = node.id.clone();
    let saved = if stored && !retry { tokio::task::spawn_blocking(move || vault::get(&id)).await.ok().flatten() } else { None };
    let ask_fn = asker(&app, &tab);
    let password = match saved {
        Some(p) => p,
        None => {
            let r = ask::ask(&ask_fn, AskKind::Password, "Nhập mật khẩu Windows", format!("{}@{}", node.user, node.host), stored).await.ok_or("Đã hủy.")?;
            if r.save {
                let (id, p) = (node.id.clone(), r.text.clone());
                if let Ok(Err(e)) = tokio::task::spawn_blocking(move || vault::set(&id, &p)).await { let _ = app.emit("notice", e); }
            }
            r.text
        }
    };
    if stop.is_cancelled() { return Err("Đã hủy.".into()) }
    let o = rdp::Options { host: node.host, port: node.port, user: node.user, password, width, height, scale };
    let (a, t) = (app.clone(), tab.clone());
    let events = Arc::new(move |e| match e {
        rdp::Event::Connected => { let _ = a.emit("screen", Screen { tab: t.clone(), event: "connected" }); }
        rdp::Event::Cursor(e) => { let _ = a.emit("screen", Screen { tab: t.clone(), event: e }); }
        rdp::Event::Closed(why) => {
            #[cfg(any(windows, target_os = "macos"))]
            { let t = t.clone(); let _ = a.run_on_main_thread(move || clip::drop_tab(&t)); }
            // Tab đã mở lại hoặc đã đóng thì phiên cũ không được báo nữa
            if !stop.is_cancelled() { a.state::<Core>().screens.lock().unwrap().remove(&t); closed(&a, &t, why); }
        }
    });
    let (trust, attach) = (c.trust.clone(), clipboard(&app, &tab));
    let s = tokio::task::spawn_blocking(move || rdp::start(o, trust, ask_fn, sink(out), events, attach)).await.map_err(text)?.map_err(text)?;
    c.screens.lock().unwrap().insert(tab, s);
    Ok(())
}
#[tauri::command]
fn rdp_input(c: State<Core>, tab: String, list: Vec<rdp::Input>) { if let Some(s) = c.screens.lock().unwrap().get(&tab) { s.input(list) } }
#[tauri::command]
fn rdp_resize(c: State<Core>, tab: String, width: u16, height: u16, scale: u32) { if let Some(s) = c.screens.lock().unwrap().get(&tab) { s.resize(width, height, scale) } }
#[tauri::command]
fn rdp_ack(c: State<Core>, tab: String) { if let Some(s) = c.screens.lock().unwrap().get(&tab) { s.ack() } }

// ---- SFTP ----
async fn sftp(c: &Core, tab: &str) -> R<Arc<SftpSession>> {
    let (h, slot) = c.terminals.lock().unwrap().get(tab).and_then(|t| t.ssh.as_ref()).map(|s| (s.handle.clone(), s.sftp.clone())).ok_or("Phiên chưa kết nối.")?;
    let mut g = slot.lock().await;
    if let Some(s) = &*g { if s.canonicalize(".").await.is_ok() { return Ok(s.clone()) } }
    let s = Arc::new(ssh::sftp(&h).await.map_err(|e| format!("Server không mở được SFTP: {e:#}"))?);
    *g = Some(s.clone());
    Ok(s)
}

#[derive(Serialize)]
struct Listing { path: String, entries: Vec<files::Entry> }
#[tauri::command]
async fn fs_list(c: State<'_, Core>, tab: String, path: String) -> R<Listing> {
    let s = sftp(&c, &tab).await?;
    let path = s.canonicalize(path).await.map_err(text)?;
    Ok(Listing { entries: files::list(&s, &path).await.map_err(text)?, path })
}

#[derive(Clone, Serialize)]
struct Step { job: String, name: String, done: u64, total: u64 }

async fn job<T>(app: &AppHandle, id: &str, f: impl AsyncFnOnce(&mut files::Progress<'_>) -> anyhow::Result<T>) -> R<T> {
    let c = app.state::<Core>();
    let stop = CancellationToken::new();
    c.jobs.lock().unwrap().insert(id.into(), stop.clone());
    let report = |name: &str, done, total| { let _ = app.emit("progress", Step { job: id.into(), name: name.into(), done, total }); };
    let r = f(&mut files::Progress::new(&report, stop)).await;
    c.jobs.lock().unwrap().remove(id);
    r.map_err(text)
}
#[tauri::command]
fn cancel_job(c: State<Core>, job: String) { if let Some(t) = c.jobs.lock().unwrap().get(&job) { t.cancel() } }

#[tauri::command]
async fn fs_upload(app: AppHandle, c: State<'_, Core>, tab: String, id: String, files: Vec<PathBuf>, dir: String) -> R<()> {
    let s = sftp(&c, &tab).await?;
    job(&app, &id, async |p| { for f in &files { files::upload(&s, f, &dir, p).await? } Ok(()) }).await
}

#[derive(serde::Deserialize)]
struct Pick { path: String, name: String, dir: bool }
/// `overwrite` = false: có file trùng thì trả về tên các file đó và chưa tải gì.
#[tauri::command]
async fn fs_download(app: AppHandle, c: State<'_, Core>, tab: String, id: String, picks: Vec<Pick>, to: PathBuf, overwrite: bool) -> R<Vec<String>> {
    let plan: Vec<_> = picks.into_iter().map(|p| { let l = to.join(files::safe_name(&p.name)); (p, l) }).collect();
    let same: Vec<String> = plan.iter().filter(|(_, l)| l.exists()).map(|(p, _)| p.name.clone()).collect();
    if !overwrite && !same.is_empty() { return Ok(same) }
    let s = sftp(&c, &tab).await?;
    job(&app, &id, async |p| { for (x, l) in &plan { files::download(&s, &x.path, x.dir, l, p).await? } Ok(()) }).await?;
    Ok(vec![])
}
#[tauri::command]
async fn fs_delete(c: State<'_, Core>, tab: String, picks: Vec<Pick>) -> R<()> {
    let s = sftp(&c, &tab).await?;
    for p in picks { files::remove(&s, &p.path, p.dir).await.map_err(text)? }
    Ok(())
}
#[tauri::command]
async fn fs_mkdir(c: State<'_, Core>, tab: String, path: String) -> R<()> { sftp(&c, &tab).await?.create_dir(path).await.map_err(text) }
#[tauri::command]
async fn fs_rename(c: State<'_, Core>, tab: String, from: String, to: String) -> R<()> {
    let s = sftp(&c, &tab).await?;
    if s.try_exists(&to).await.map_err(text)? { return Err("Tên này đã có trên server.".into()) }
    s.rename(from, to).await.map_err(text)
}
#[tauri::command]
async fn fs_read(c: State<'_, Core>, tab: String, path: String) -> R<Response> { Ok(Response::new(files::read_text(&*sftp(&c, &tab).await?, &path).await.map_err(text)?.into_bytes())) }
#[tauri::command]
async fn fs_write(c: State<'_, Core>, tab: String, path: String, content: String) -> R<()> { files::write_text(&*sftp(&c, &tab).await?, &path, &content).await.map_err(text) }

/// Có thư mục "data" cạnh file chạy thì dùng nó (kiểu portable).
fn data_dir() -> PathBuf {
    let near = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("data"))).filter(|p| p.is_dir());
    near.or_else(|| dirs::config_dir().map(|d| d.join("DevQNTerm"))).unwrap_or_else(|| "data".into())
}

pub fn run() {
    let dir = data_dir();
    let core = Core { store: Mutex::new(Store::new(&dir)), trust: Arc::new(TrustStore::new(&dir)), terminals: Default::default(), screens: Default::default(), opening: Default::default(), jobs: Default::default() };
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(core).manage(Asks::default())
        .invoke_handler(tauri::generate_handler![load_sessions, save_sessions, find_moba, import_moba, has_password, set_password, delete_password, copy_password, answer,
            open_terminal, term_input, term_resize, term_ack, close_tab, open_rdp, rdp_input, rdp_resize, rdp_ack,
            fs_list, fs_upload, fs_download, fs_delete, fs_mkdir, fs_rename, fs_read, fs_write, cancel_job])
        .run(tauri::generate_context!())
        .expect("không khởi động được DevQN Term");
}
