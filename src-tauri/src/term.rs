//! Shared by SSH, local and serial terminals.
use anyhow::Result;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::{
    io::{Read, Write},
    sync::Arc,
};
use tokio::sync::{Semaphore, mpsc};

pub enum TermCmd {
    Data(Vec<u8>),
    Resize(u16, u16),
    Close,
}

const WINDOW: usize = 1024 * 1024;

/// Sends data to the screen and pauses while the terminal cannot keep up.
#[derive(Clone)]
pub struct Flow {
    credit: Arc<Semaphore>,
    out: Arc<dyn Fn(Vec<u8>) + Send + Sync>,
}

impl Flow {
    pub fn new(out: Arc<dyn Fn(Vec<u8>) + Send + Sync>) -> Self {
        Self { credit: Arc::new(Semaphore::new(WINDOW)), out }
    }
    pub async fn send(&self, data: &[u8]) {
        for part in data.chunks(32 * 1024) {
            if let Ok(p) = self.credit.acquire_many(part.len() as u32).await {
                p.forget()
            }
            (self.out)(part.to_vec());
        }
    }
    /// The terminal has drawn `n` bytes.
    pub fn ack(&self, n: usize) {
        if n <= WINDOW && self.credit.available_permits() + n <= WINDOW {
            self.credit.add_permits(n)
        }
    }
}

/// Shells found on this computer: display name and command.
pub fn shells() -> Vec<(String, Vec<String>)> {
    let mut v: Vec<(String, Vec<String>)> = vec![];
    if cfg!(windows) {
        let find = |exe: &str| {
            std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(exe)).find(|f| f.is_file()))
        };
        if let Some(p) = find("pwsh.exe") {
            v.push(("PowerShell 7".into(), vec![p.display().to_string()]))
        }
        v.push(("PowerShell".into(), vec!["powershell.exe".into(), "-NoLogo".into()]));
        v.push(("CMD".into(), vec!["cmd.exe".into()]));
        if let Some(p) = find("wsl.exe") {
            v.push(("WSL".into(), vec![p.display().to_string(), "~".into()]))
        }
        for d in ["ProgramFiles", "LocalAppData"] {
            if let Some(p) = std::env::var_os(d) {
                let g = std::path::PathBuf::from(p);
                for g in [g.join("Git/bin/bash.exe"), g.join("Programs/Git/bin/bash.exe")] {
                    if g.is_file() {
                        v.push(("Git Bash".into(), vec![g.display().to_string(), "--login".into(), "-i".into()]))
                    }
                }
            }
        }
    } else {
        v.push((t!("Default shell"), vec![]));
        for s in std::fs::read_to_string("/etc/shells")
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with('/') && std::path::Path::new(l).exists())
        {
            let name = s.rsplit('/').next().unwrap_or(s).to_string();
            if !v.iter().any(|x| x.0 == name) {
                v.push((name, vec![s.into()]))
            }
        }
    }
    v
}

/// Runs a local program in a terminal. An empty `cmd` means the default shell.
pub async fn local(
    cmd: Vec<String>,
    cols: u16,
    rows: u16,
    mut rx: mpsc::UnboundedReceiver<TermCmd>,
    flow: Flow,
) -> Result<()> {
    let pty = native_pty_system().openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;
    let mut cmd = match cmd.split_first() {
        Some((exe, args)) => {
            let mut c = CommandBuilder::new(exe);
            c.args(args);
            c
        }
        None if cfg!(windows) => CommandBuilder::new("powershell.exe"),
        None => CommandBuilder::new_default_prog(),
    };
    cmd.env("TERM", "xterm-256color");
    if let Some(h) = dirs::home_dir() {
        cmd.cwd(h)
    }
    let mut child = pty.slave.spawn_command(cmd)?;
    drop(pty.slave);
    let mut kill = child.clone_killer();
    let (mut reader, mut writer) = (pty.master.try_clone_reader()?, pty.master.take_writer()?);
    let master = pty.master;
    let rt = tokio::runtime::Handle::current();
    std::thread::spawn(move || {
        let mut b = vec![0; 32 * 1024];
        while let Ok(n @ 1..) = reader.read(&mut b) {
            rt.block_on(flow.send(&b[..n]))
        }
    });
    std::thread::spawn(move || {
        while let Some(c) = rx.blocking_recv() {
            match c {
                TermCmd::Data(d) => {
                    if writer.write_all(&d).and_then(|_| writer.flush()).is_err() {
                        break;
                    }
                }
                TermCmd::Resize(cols, rows) => {
                    let _ = master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
                }
                TermCmd::Close => break,
            }
        }
        let _ = kill.kill();
    });
    tokio::task::spawn_blocking(move || child.wait()).await??;
    Ok(())
}

pub fn serial_ports() -> Vec<String> {
    serialport::available_ports().unwrap_or_default().into_iter().map(|p| p.port_name).collect()
}

/// A COM port or tty, 8N1.
pub async fn serial(path: String, baud: u32, mut rx: mpsc::UnboundedReceiver<TermCmd>, flow: Flow) -> Result<()> {
    let mut r = serialport::new(&path, if baud == 0 { 9600 } else { baud })
        .timeout(std::time::Duration::from_millis(100))
        .open()
        .map_err(|e| anyhow::anyhow!(t!("Cannot open {0}: {1}", path, e)))?;
    let mut w = r.try_clone()?;
    let stop = tokio_util::sync::CancellationToken::new();
    let (s2, rt) = (stop.clone(), tokio::runtime::Handle::current());
    let reader = tokio::task::spawn_blocking(move || -> Result<()> {
        let mut b = vec![0; 4096];
        while !s2.is_cancelled() {
            match r.read(&mut b) {
                Ok(0) => {}
                Ok(n) => rt.block_on(flow.send(&b[..n])),
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    });
    let writer = tokio::task::spawn_blocking(move || {
        while let Some(c) = rx.blocking_recv() {
            match c {
                TermCmd::Data(d) => {
                    if w.write_all(&d).is_err() {
                        break;
                    }
                }
                TermCmd::Close => break,
                _ => {}
            }
        }
    });
    tokio::pin!(reader);
    tokio::select! { r = &mut reader => r?, _ = writer => { stop.cancel(); reader.await? } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Mutex, time::Duration};

    #[tokio::test]
    async fn flow_stops_until_terminal_acks() {
        let got = Arc::new(Mutex::new(0));
        let g = got.clone();
        let f = Flow::new(Arc::new(move |d| *g.lock().unwrap() += d.len()));
        let f2 = f.clone();
        let t = tokio::spawn(async move { f2.send(&vec![0; 3 * WINDOW]).await });
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(*got.lock().unwrap(), WINDOW);
        for _ in 0..200 {
            f.ack(32 * 1024);
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        t.await.unwrap();
        assert_eq!(*got.lock().unwrap(), 3 * WINDOW);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn local_shell_runs() {
        let got = Arc::new(Mutex::new(vec![]));
        let g = got.clone();
        let (tx, rx) = mpsc::unbounded_channel();
        tx.send(TermCmd::Data(b"echo a$((40+2))b; exit\n".to_vec())).ok();
        tokio::time::timeout(
            Duration::from_secs(10),
            local(vec![], 80, 24, rx, Flow::new(Arc::new(move |d| g.lock().unwrap().extend(d)))),
        )
        .await
        .unwrap()
        .unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(String::from_utf8_lossy(&got.lock().unwrap()).contains("a42b"));
    }
}
