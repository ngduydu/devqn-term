//! SSH tunnels: local (L), remote (R) and SOCKS5 (D).
use crate::ssh::Verifier;
use anyhow::{Context, Result, bail};
use russh::client::Handle;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Tunnel {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub bind: String,
    pub port: u16,
    pub host: String,
    pub host_port: u16,
    /// Start together with the session.
    pub auto: bool,
    /// Start together with the app.
    pub launch: bool,
}

/// Where channels opened by the server are forwarded to.
#[derive(Default)]
pub struct Backward {
    pub remote: Mutex<HashMap<u32, (String, u16)>>,
    pub x11: Mutex<bool>,
}

/// Starts a tunnel and returns once the port is open. Runs until `stop`.
pub async fn start(h: Arc<Handle<Verifier>>, back: Arc<Backward>, t: Tunnel, stop: CancellationToken) -> Result<u16> {
    let bind = if t.bind.trim().is_empty() { "127.0.0.1".to_string() } else { t.bind.trim().to_string() };
    if t.kind == "R" {
        let got = h
            .tcpip_forward(&bind, t.port.into())
            .await
            .context(t!("The server did not allow this port (see AllowTcpForwarding and GatewayPorts)"))?;
        let port = if got == 0 { t.port.into() } else { got };
        back.remote.lock().unwrap().insert(port, (t.host.clone(), t.host_port));
        tokio::spawn(async move {
            stop.cancelled().await;
            back.remote.lock().unwrap().remove(&port);
            let _ = h.cancel_tcpip_forward(bind, port).await;
        });
        return Ok(port as u16);
    }
    if t.kind != "L" && t.kind != "D" {
        bail!(t!("Invalid tunnel type"))
    }
    // A tunnel that was just stopped needs a moment to give its port back
    let mut l = TcpListener::bind((bind.as_str(), t.port)).await;
    for _ in 0..5 {
        if !l.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::AddrInUse) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        l = TcpListener::bind((bind.as_str(), t.port)).await
    }
    let l = l.with_context(|| t!("Cannot open port {0} on this computer", t.port))?;
    let port = l.local_addr()?.port();
    tokio::spawn(async move {
        loop {
            let s = tokio::select! { _ = stop.cancelled() => break, r = l.accept() => match r { Ok((s, _)) => s, Err(_) => { tokio::time::sleep(std::time::Duration::from_millis(100)).await; continue } } };
            let (h, t, stop) = (h.clone(), t.clone(), stop.clone());
            tokio::spawn(async move {
                tokio::select! { _ = stop.cancelled() => {}, _ = forward(h, t, s) => {} }
            });
        }
    });
    Ok(port)
}

async fn forward(h: Arc<Handle<Verifier>>, t: Tunnel, mut s: TcpStream) -> Result<()> {
    s.set_nodelay(true)?;
    let from = s.peer_addr()?;
    let (host, port) = if t.kind == "D" { socks(&mut s).await? } else { (t.host, t.host_port) };
    let ch = h.channel_open_direct_tcpip(host, port.into(), from.ip().to_string(), from.port().into()).await;
    let ch = match ch {
        Ok(c) => {
            if t.kind == "D" {
                s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?
            }
            c
        }
        Err(e) => {
            if t.kind == "D" {
                s.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await?
            }
            return Err(e.into());
        }
    };
    copy_bidirectional(&mut s, &mut ch.into_stream()).await?;
    Ok(())
}

/// SOCKS5 without a password, CONNECT only.
async fn socks(s: &mut TcpStream) -> Result<(String, u16)> {
    let mut h = [0; 2];
    s.read_exact(&mut h).await?;
    if h[0] != 5 {
        bail!(t!("not SOCKS5"))
    }
    let mut m = vec![0; h[1].into()];
    s.read_exact(&mut m).await?;
    if !m.contains(&0) {
        s.write_all(&[5, 0xFF]).await?;
        bail!(t!("the client requires authentication"))
    }
    s.write_all(&[5, 0]).await?;
    let mut r = [0; 4];
    s.read_exact(&mut r).await?;
    if r[1] != 1 {
        s.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        bail!(t!("unsupported SOCKS command"))
    }
    let host = match r[3] {
        1 => {
            let mut a = [0; 4];
            s.read_exact(&mut a).await?;
            std::net::Ipv4Addr::from(a).to_string()
        }
        4 => {
            let mut a = [0; 16];
            s.read_exact(&mut a).await?;
            std::net::Ipv6Addr::from(a).to_string()
        }
        3 => {
            let n = s.read_u8().await?;
            let mut a = vec![0; n.into()];
            s.read_exact(&mut a).await?;
            String::from_utf8(a)?
        }
        _ => bail!(t!("invalid SOCKS address")),
    };
    Ok((host, s.read_u16().await?))
}
