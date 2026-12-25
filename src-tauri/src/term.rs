//! Phần chung của terminal SSH và terminal trên máy.
use std::{io::{Read, Write}, sync::Arc};
use anyhow::Result;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use tokio::sync::{Semaphore, mpsc};

pub enum TermCmd { Data(Vec<u8>), Resize(u16, u16), Close }

const WINDOW: usize = 1024 * 1024;

/// Gửi dữ liệu ra màn hình, dừng lại khi terminal vẽ không kịp.
#[derive(Clone)]
pub struct Flow { credit: Arc<Semaphore>, out: Arc<dyn Fn(Vec<u8>) + Send + Sync> }

impl Flow {
    pub fn new(out: Arc<dyn Fn(Vec<u8>) + Send + Sync>) -> Self { Self { credit: Arc::new(Semaphore::new(WINDOW)), out } }
    pub async fn send(&self, data: &[u8]) {
        for part in data.chunks(32 * 1024) {
            if let Ok(p) = self.credit.acquire_many(part.len() as u32).await { p.forget() }
            (self.out)(part.to_vec());
        }
    }
    /// Terminal báo đã vẽ xong `n` byte.
    pub fn ack(&self, n: usize) { if n <= WINDOW && self.credit.available_permits() + n <= WINDOW { self.credit.add_permits(n) } }
}

/// Mở shell mặc định của máy. Trả về khi shell thoát.
pub async fn local(cols: u16, rows: u16, mut rx: mpsc::UnboundedReceiver<TermCmd>, flow: Flow) -> Result<()> {
    let pty = native_pty_system().openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;
    let mut cmd = if cfg!(windows) { CommandBuilder::new("powershell.exe") } else { CommandBuilder::new_default_prog() };
    cmd.env("TERM", "xterm-256color");
    if let Some(h) = dirs::home_dir() { cmd.cwd(h) }
    let mut child = pty.slave.spawn_command(cmd)?;
    drop(pty.slave);
    let mut kill = child.clone_killer();
    let (mut reader, mut writer) = (pty.master.try_clone_reader()?, pty.master.take_writer()?);
    let master = pty.master;
    let rt = tokio::runtime::Handle::current();
    std::thread::spawn(move || {
        let mut b = vec![0; 32 * 1024];
        while let Ok(n @ 1..) = reader.read(&mut b) { rt.block_on(flow.send(&b[..n])) }
    });
    std::thread::spawn(move || {
        while let Some(c) = rx.blocking_recv() {
            match c {
                TermCmd::Data(d) => if writer.write_all(&d).and_then(|_| writer.flush()).is_err() { break },
                TermCmd::Resize(cols, rows) => { let _ = master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }); }
                TermCmd::Close => break,
            }
        }
        let _ = kill.kill();
    });
    tokio::task::spawn_blocking(move || child.wait()).await??;
    Ok(())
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
        for _ in 0..200 { f.ack(32 * 1024); tokio::time::sleep(Duration::from_millis(1)).await; }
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
        tokio::time::timeout(Duration::from_secs(10), local(80, 24, rx, Flow::new(Arc::new(move |d| g.lock().unwrap().extend(d))))).await.unwrap().unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(String::from_utf8_lossy(&got.lock().unwrap()).contains("a42b"));
    }
}
