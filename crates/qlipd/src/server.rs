//! JSON-RPC over a Unix socket: one task per connection, newline-delimited.

use std::path::Path;
use std::sync::Arc;

use qlip_proto::{Notification, Request, Response, RpcError, method};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc};

use crate::daemon::Daemon;

/// Largest request line accepted (requests are small; this bounds memory).
const MAX_LINE: usize = 1 << 20;

pub fn bind(path: &Path) -> std::io::Result<UnixListener> {
    use std::os::unix::fs::PermissionsExt;
    // The single-instance lock is held by the caller, so a leftover socket is stale.
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub async fn serve(listener: UnixListener, daemon: Arc<Daemon>) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let d = Arc::clone(&daemon);
                tokio::spawn(async move {
                    if let Err(e) = connection(stream, d).await {
                        tracing::debug!("client connection ended: {e}");
                    }
                });
            }
            Err(e) => {
                tracing::warn!("accept failed: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }
    }
}

async fn connection(stream: UnixStream, daemon: Arc<Daemon>) -> std::io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read);
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();

    // Single writer: responses and notifications interleave line by line.
    let writer = tokio::spawn(async move {
        while let Some(mut line) = out_rx.recv().await {
            line.push('\n');
            if write.write_all(line.as_bytes()).await.is_err() {
                break;
            }
        }
    });

    let mut subscribed = false;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = (&mut lines).take(MAX_LINE as u64 + 1).read_until(b'\n', &mut buf).await?;
        if n == 0 {
            break;
        }
        if buf.len() > MAX_LINE {
            send(&out_tx, &Response::err(Value::Null, RpcError::new(RpcError::INVALID_REQUEST, "request too large")));
            break;
        }
        let line = String::from_utf8_lossy(&buf);
        if line.trim().is_empty() {
            continue;
        }
        let req: Request = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                send(&out_tx, &Response::err(Value::Null, RpcError::new(RpcError::PARSE, e.to_string())));
                continue;
            }
        };
        let result = if req.method == method::SUBSCRIBE {
            if !subscribed {
                subscribed = true;
                tokio::spawn(forward(daemon.subscribe(), out_tx.clone()));
            }
            Ok(json!({ "subscribed": true }))
        } else {
            daemon.handle(&req.method, req.params).await
        };
        // Requests without an id are notifications: no response.
        if let Some(id) = req.id {
            let resp = match result {
                Ok(v) => Response::ok(id, v),
                Err(e) => Response::err(id, e),
            };
            send(&out_tx, &resp);
        }
    }
    drop(out_tx);
    let _ = writer.await;
    Ok(())
}

async fn forward(mut rx: broadcast::Receiver<qlip_proto::DaemonEvent>, out: mpsc::UnboundedSender<String>) {
    loop {
        match rx.recv().await {
            Ok(ev) => {
                if !send(&out, &Notification::new(&ev)) {
                    return;
                }
            }
            Err(broadcast::error::RecvError::Lagged(n)) => {
                tracing::warn!(n, "subscriber lagged; events dropped");
            }
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}

fn send(out: &mpsc::UnboundedSender<String>, msg: &impl serde::Serialize) -> bool {
    match serde_json::to_string(msg) {
        Ok(s) => out.send(s).is_ok(),
        Err(_) => true,
    }
}
