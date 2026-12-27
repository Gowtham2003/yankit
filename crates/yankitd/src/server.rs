//! JSON-RPC over a Unix socket: one task per connection, newline-delimited.

use std::path::Path;
use std::sync::Arc;

use yankit_proto::{Notification, Request, Response, RpcError, SubscribeParams, method};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc};

use crate::daemon::Daemon;

/// Largest request line accepted (requests are small; this bounds memory).
/// Room for an `edit` of `max_text_size` text even if JSON escaping grows it.
const MAX_LINE: usize = 64 << 20;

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

    let mut forwarder: Option<tokio::task::JoinHandle<()>> = None;
    let mut ui_guard: Option<UiGuard> = None;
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
            let p: SubscribeParams = serde_json::from_value(req.params).unwrap_or_default();
            if forwarder.is_none() {
                forwarder = Some(tokio::spawn(forward(daemon.subscribe(), out_tx.clone())));
            }
            if p.ui && ui_guard.is_none() {
                ui_guard = Some(UiGuard::new(Arc::clone(&daemon)));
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
    // The client hung up: stop forwarding events (the forwarder holds a sender,
    // which would otherwise keep the writer alive until the next event).
    drop(ui_guard);
    if let Some(f) = forwarder {
        f.abort();
    }
    drop(out_tx);
    let _ = writer.await;
    Ok(())
}

/// Counts a connected popup UI for as long as its connection lives.
struct UiGuard(Arc<Daemon>);

impl UiGuard {
    fn new(d: Arc<Daemon>) -> Self {
        d.ui_clients.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self(d)
    }
}

impl Drop for UiGuard {
    fn drop(&mut self) {
        self.0.ui_clients.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

async fn forward(mut rx: broadcast::Receiver<yankit_proto::DaemonEvent>, out: mpsc::UnboundedSender<String>) {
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
