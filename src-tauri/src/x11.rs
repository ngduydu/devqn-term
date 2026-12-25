//! Shows graphical programs of the server on this computer. On Windows this uses VcXsrv if installed.
use anyhow::{Result, bail};
use rand::Rng;
use std::{path::PathBuf, sync::OnceLock};

pub const PROTOCOL: &str = "MIT-MAGIC-COOKIE-1";

/// The X server cookie. We set it ourselves on Windows and read it from xauth elsewhere.
pub fn cookie() -> String {
    static C: OnceLock<String> = OnceLock::new();
    C.get_or_init(|| {
        #[cfg(unix)]
        if let Ok(d) = std::env::var("DISPLAY")
            && let Ok(o) = std::process::Command::new("xauth").args(["list", &d]).output()
        {
            let t = String::from_utf8_lossy(&o.stdout);
            if let Some(c) = t.lines().find(|l| l.contains(PROTOCOL)).and_then(|l| l.split_whitespace().last()) {
                return c.into();
            }
        }
        let mut b = [0u8; 16];
        rand::rng().fill_bytes(&mut b);
        b.iter().map(|x| format!("{x:02x}")).collect()
    })
    .clone()
}

#[cfg(unix)]
pub async fn connect() -> Result<Box<dyn crate::ssh::Stream>> {
    let d = std::env::var("DISPLAY").unwrap_or_default();
    if d.starts_with('/') {
        return Ok(Box::new(tokio::net::UnixStream::connect(d).await?));
    }
    let Some((host, n)) = d.rsplit_once(':') else { bail!(t!("No X server is running on this computer")) };
    let n: u16 = n.split('.').next().unwrap_or("0").parse()?;
    if host.is_empty() || host == "unix" {
        return Ok(Box::new(tokio::net::UnixStream::connect(format!("/tmp/.X11-unix/X{n}")).await?));
    }
    Ok(Box::new(tokio::net::TcpStream::connect((host, 6000 + n)).await?))
}
#[cfg(windows)]
pub async fn connect() -> Result<Box<dyn crate::ssh::Stream>> {
    Ok(Box::new(tokio::net::TcpStream::connect(("127.0.0.1", 6000)).await?))
}

/// Starts the X server if it is not running.
pub async fn ensure(dir: PathBuf) -> Result<()> {
    if connect().await.is_ok() {
        return Ok(());
    }
    if !cfg!(windows) {
        bail!(t!("No X server is running on this computer (macOS needs XQuartz)."))
    }
    let exe = ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(|v| std::env::var_os(v))
        .map(|p| PathBuf::from(p).join("VcXsrv").join("vcxsrv.exe"))
        .find(|p| p.exists());
    let Some(exe) = exe else { bail!(t!("No X server found. Install VcXsrv (free), then reopen the session.")) };
    // Only holders of this cookie may draw on the screen; never use -ac, which lets everyone in
    let auth = dir.join("xauth");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(&auth, xauthority(&cookie()))?;
    std::process::Command::new(exe).args([":0", "-multiwindow", "-clipboard", "-wgl", "-auth"]).arg(&auth).spawn()?;
    for _ in 0..30 {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        if connect().await.is_ok() {
            return Ok(());
        }
    }
    bail!(t!("VcXsrv did not start."))
}

/// One .Xauthority entry that matches any address (FamilyWild).
fn xauthority(cookie: &str) -> Vec<u8> {
    let key: Vec<u8> =
        (0..cookie.len() / 2).filter_map(|i| u8::from_str_radix(&cookie[i * 2..i * 2 + 2], 16).ok()).collect();
    let mut v = vec![0xFF, 0xFF];
    for part in [&b""[..], b"0", PROTOCOL.as_bytes(), &key] {
        v.extend((part.len() as u16).to_be_bytes());
        v.extend(part)
    }
    v
}

#[test]
fn xauthority_layout() {
    let v = xauthority("00ff10");
    assert_eq!(v[..7], [0xFF, 0xFF, 0, 0, 0, 1, b'0']);
    assert_eq!(v[v.len() - 5..], [0, 3, 0x00, 0xFF, 0x10]);
}
