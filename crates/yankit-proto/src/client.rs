//! A small blocking client (std only), used by the CLI and tests.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::{Notification, Request, RpcError, ServerMessage};

#[derive(Debug)]
pub enum ClientError {
    /// The daemon is not reachable at this socket.
    Connect(PathBuf, std::io::Error),
    Io(std::io::Error),
    Rpc(RpcError),
    Protocol(String),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Connect(p, e) => write!(f, "cannot reach yankitd at {} ({e}); is it running?", p.display()),
            ClientError::Io(e) => write!(f, "connection to yankitd failed: {e}"),
            ClientError::Rpc(e) => write!(f, "{}", e.message),
            ClientError::Protocol(e) => write!(f, "unexpected reply from yankitd: {e}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<std::io::Error> for ClientError {
    fn from(e: std::io::Error) -> Self {
        ClientError::Io(e)
    }
}

pub struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: u64,
    queued: VecDeque<Notification>,
}

impl Client {
    /// Connect to [`socket_path`](crate::socket_path).
    pub fn connect() -> Result<Self, ClientError> {
        Self::connect_to(&crate::socket_path())
    }

    pub fn connect_to(path: &Path) -> Result<Self, ClientError> {
        let stream = UnixStream::connect(path).map_err(|e| ClientError::Connect(path.to_path_buf(), e))?;
        Ok(Self {
            reader: BufReader::new(stream.try_clone()?),
            writer: stream,
            next_id: 1,
            queued: VecDeque::new(),
        })
    }

    pub fn call<R: DeserializeOwned>(&mut self, method: &str, params: impl Serialize) -> Result<R, ClientError> {
        let id = self.next_id;
        self.next_id += 1;
        let mut line = serde_json::to_string(&Request::new(id, method, params))
            .map_err(|e| ClientError::Protocol(e.to_string()))?;
        line.push('\n');
        self.writer.write_all(line.as_bytes())?;

        loop {
            match self.read_message()? {
                ServerMessage::Notification(n) => self.queued.push_back(n),
                ServerMessage::Response(r) if r.id == id => {
                    if let Some(e) = r.error {
                        return Err(ClientError::Rpc(e));
                    }
                    let v = r.result.unwrap_or(serde_json::Value::Null);
                    return serde_json::from_value(v).map_err(|e| ClientError::Protocol(e.to_string()));
                }
                ServerMessage::Response(r) => {
                    return Err(ClientError::Protocol(format!("response for unknown request {}", r.id)));
                }
            }
        }
    }

    /// Block until the next pushed event (after `subscribe`).
    pub fn next_notification(&mut self) -> Result<Notification, ClientError> {
        if let Some(n) = self.queued.pop_front() {
            return Ok(n);
        }
        loop {
            match self.read_message()? {
                ServerMessage::Notification(n) => return Ok(n),
                ServerMessage::Response(_) => continue,
            }
        }
    }

    fn read_message(&mut self) -> Result<ServerMessage, ClientError> {
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            return Err(ClientError::Io(std::io::ErrorKind::UnexpectedEof.into()));
        }
        serde_json::from_str(&line).map_err(|e| ClientError::Protocol(e.to_string()))
    }
}

/// Save entry `id` at `path`; its extension says as what. Refuses to replace a
/// file unless `replace`.
pub fn save_as(c: &mut Client, id: i64, path: &Path, replace: bool) -> Result<(), String> {
    let extension = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase().replace("jpeg", "jpg"));
    let format = extension.as_deref().and_then(crate::FileFormat::parse);
    let made: crate::FileResult = c.call(crate::method::FILE, crate::FileParams { id, format }).map_err(|e| e.to_string())?;
    let is = made.path.rsplit('.').next().unwrap_or_default();
    if format.is_none() && is != "txt" && extension.is_some_and(|e| e != is) {
        return Err(format!("this image is a .{is} file; it can be saved as that or as .png"));
    }
    let error = |e: std::io::Error| format!("{}: {e}", path.display());
    let data = std::fs::read(&made.path).map_err(|e| format!("{}: {e}", made.path))?;
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(replace).create_new(!replace).open(path).map_err(error)?;
    file.write_all(&data).map_err(error)
}
