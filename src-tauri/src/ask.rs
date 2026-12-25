//! Lets Rust code ask the user: the interface shows a dialog and replies with the `answer` command.
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AskKind {
    Confirm,
    Danger,
    Text,
    Password,
}

#[derive(Clone, Serialize)]
struct Question<'a> {
    id: u64,
    tab: &'a str,
    kind: AskKind,
    title: &'a str,
    text: &'a str,
    save: bool,
}

#[derive(Deserialize)]
pub struct Reply {
    pub text: String,
    #[serde(default)]
    pub save: bool,
}

type Sender = mpsc::Sender<Option<Reply>>;
#[derive(Default)]
pub struct Asks {
    next: AtomicU64,
    open: Mutex<HashMap<u64, (String, Sender)>>,
}

impl Asks {
    pub fn answer(&self, id: u64, reply: Option<Reply>) {
        if let Some((_, tx)) = self.open.lock().unwrap().remove(&id) {
            let _ = tx.send(reply);
        }
    }
    /// Closing a tab cancels its open questions.
    pub fn cancel_tab(&self, tab: &str) {
        self.open.lock().unwrap().retain(|_, (t, _)| t != tab);
    }
}

/// Blocks the current thread. Call it from background threads only.
pub fn ask_blocking(app: &AppHandle, tab: &str, kind: AskKind, title: &str, text: &str, save: bool) -> Option<Reply> {
    let asks = app.state::<Asks>();
    let (tx, rx) = mpsc::channel();
    let id = asks.next.fetch_add(1, Ordering::Relaxed);
    asks.open.lock().unwrap().insert(id, (tab.into(), tx));
    if app.emit("ask", Question { id, tab, kind, title, text, save }).is_err() {
        return None;
    }
    rx.recv().ok().flatten()
}

/// The ask function, independent of Tauri so connections can be tested on their own.
pub type AskFn = Arc<dyn Fn(AskKind, &str, &str, bool) -> Option<Reply> + Send + Sync>;

pub fn asker(app: &AppHandle, tab: &str) -> AskFn {
    let (app, tab) = (app.clone(), tab.to_string());
    Arc::new(move |kind, title, text, save| ask_blocking(&app, &tab, kind, title, text, save))
}

pub async fn ask(
    f: &AskFn,
    kind: AskKind,
    title: impl Into<String>,
    text: impl Into<String>,
    save: bool,
) -> Option<Reply> {
    let (f, title, text) = (f.clone(), title.into(), text.into());
    tokio::task::spawn_blocking(move || f(kind, &title, &text, save)).await.ok().flatten()
}
