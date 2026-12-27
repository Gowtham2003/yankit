//! What scripts ask the daemon to do. The script thread never runs programs
//! or waits for the network itself: it sends a [`Request`], and the answer
//! comes back as a job that calls the script's callback.

use std::sync::{Arc, mpsc};

use crate::Job;

/// Receives requests; must not block.
pub type Host = Arc<dyn Fn(Request) + Send + Sync>;

pub enum Request {
    /// Not from a script: what `Engine::status` returns has changed.
    StatusChanged,
    /// Save this as a new entry and copy it.
    Copy(Clip),
    /// Tag a stored entry.
    Tag { id: i64, tag: String },
    /// Show a desktop notification.
    Notify { title: String, body: String },
    /// Run a program (capability `exec`). Without `reply` nobody reads its output.
    Spawn { argv: Vec<String>, input: Option<Vec<u8>>, reply: Option<Reply> },
    /// Send an HTTP request (capability `net`).
    Http { post: bool, url: String, headers: Vec<(String, String)>, body: Vec<u8>, reply: Reply },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Response {
    Exit { code: Option<i32>, stdout: Vec<u8>, stderr: String },
    Http { status: u16, body: Vec<u8> },
}

/// Content to copy: `(MIME type, data)`, text first.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip(pub Vec<(String, Vec<u8>)>);

/// The type yankit stores plain text as.
pub(crate) const TEXT: &str = "text/plain;charset=utf-8";

impl From<&str> for Clip {
    fn from(text: &str) -> Self {
        Self(vec![(TEXT.into(), text.into())])
    }
}

/// Where the answer to a request goes. Dropping it unsent answers with an error.
pub struct Reply {
    pub(crate) tx: mpsc::Sender<Job>,
    pub(crate) script: String,
    pub(crate) id: u64,
    pub(crate) sent: bool,
}

impl Reply {
    pub fn send(mut self, result: Result<Response, String>) {
        self.deliver(result);
    }

    fn deliver(&mut self, result: Result<Response, String>) {
        self.sent = true;
        // The scripts may have been reloaded meanwhile: then nobody listens.
        let _ = self.tx.send(Job::Done { script: std::mem::take(&mut self.script), id: self.id, result });
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if !self.sent {
            self.deliver(Err("cancelled".into()));
        }
    }
}
