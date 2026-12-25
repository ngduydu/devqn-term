//! Edits a server file with a program of this computer: download, open, and upload after every save.
use crate::files::{self, Fs, Progress};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone, Serialize)]
struct Edited {
    tab: String,
    name: String,
    /// Empty when the upload worked.
    error: String,
}

/// Opening these would run them.
const PROGRAMS: [&str; 24] = [
    "exe", "com", "bat", "cmd", "scr", "pif", "msi", "msp", "lnk", "url", "hta", "js", "jse", "vbs", "vbe", "wsf",
    "wsh", "ps1", "reg", "jar", "app", "command", "desktop", "cpl",
];

pub async fn open(app: AppHandle, dir: PathBuf, tab: String, fs: Fs, path: String, editor: String) -> Result<()> {
    let name = files::safe_name(path.rsplit('/').next().unwrap_or(&path));
    let ext = Path::new(&name).extension().unwrap_or_default().to_string_lossy().to_lowercase();
    if editor.is_empty() && PROGRAMS.contains(&ext.as_str()) {
        bail!(t!("This kind of file would run as a program. Choose an editor in Settings, or use the built-in one."))
    }
    let dir = dir.join(uuid::Uuid::new_v4().to_string());
    tokio::fs::create_dir_all(&dir).await?;
    let file = dir.join(&name);
    let here = file.to_string_lossy().into_owned();
    files::copy(&fs, &path, &Fs::Local, &here, 0, &Progress::silent()).await?;
    let mut last = changed(&file).await.context(t!("The file could not be downloaded."))?;
    if editor.is_empty() {
        tauri_plugin_opener::open_path(&file, None::<&str>)?
    } else {
        start(&editor, &file)?;
    }
    tokio::spawn(async move {
        // Watch until the app quits: the editor may stay open longer than the connection
        let mut told = None;
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let Some(now) = changed(&file).await else { continue };
            if now == last {
                continue;
            }
            // Some editors write in several steps
            tokio::time::sleep(Duration::from_millis(400)).await;
            if changed(&file).await != Some(now) {
                continue;
            }
            let r = match crate::fs_of(&app.state(), &tab).await {
                Ok(fs) => {
                    crate::keeping(&app.state(), &tab, &fs, &path, async |fs| {
                        files::copy(&Fs::Local, &here, fs, &path, 0, &Progress::silent()).await
                    })
                    .await
                }
                Err(e) => Err(anyhow::anyhow!(e)),
            };
            let error = r.err().map(|e| format!("{e:#}")).unwrap_or_default();
            if error.is_empty() {
                last = now
            } else if told.replace(now) == Some(now) {
                continue; // keep trying, but complain only once
            }
            let _ = app.emit("edited", Edited { tab: tab.clone(), name: name.clone(), error });
        }
    });
    Ok(())
}

/// Opens a file of this computer in the chosen editor.
pub fn start(editor: &str, file: &Path) -> Result<()> {
    std::process::Command::new(editor).arg(file).spawn().with_context(|| t!("Cannot start {0}", editor))?;
    Ok(())
}

/// Deletes copies nobody has touched for a week.
pub fn clean(dir: &Path) {
    let week = Duration::from_secs(7 * 24 * 3600);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = |p: &Path| {
            p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t > week)
        };
        let mut files = std::fs::read_dir(e.path()).into_iter().flatten().flatten();
        if old(&e.path()) && files.all(|f| old(&f.path())) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

async fn changed(p: &Path) -> Option<(std::time::SystemTime, u64)> {
    let m = tokio::fs::metadata(p).await.ok()?;
    Some((m.modified().ok()?, m.len()))
}
