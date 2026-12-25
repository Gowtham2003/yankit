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
    /// Save this text as a new entry and copy it.
    Copy(String),
    /// Tag a stored entry.
    Tag { id: i64, tag: String },
    /// Show a desktop notification.
    Notify { title: String, body: String },
    /// Run a program (capability `exec`). Without `reply` nobody reads its output.
    Spawn { argv: Vec<String>, input: Option<String>, reply: Option<Reply> },
    /// Send an HTTP request (capability `net`).
    Http { post: bool, url: String, headers: Vec<(String, String)>, body: String, reply: Reply },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Response {
    Exit { code: Option<i32>, stdout: String, stderr: String },
    Http { status: u16, body: String },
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
