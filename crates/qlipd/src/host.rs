//! Carries out what Lua scripts ask for: programs, HTTP, notifications.

use std::process::Stdio;
use std::time::Duration;

use qlip_lua::{Request, Response};
use tokio::process::Command;

use crate::actions;

const HTTP_TIMEOUT: Duration = Duration::from_secs(20);

/// Start `r` in the background. `max` caps output and response bodies.
pub fn perform(r: Request, max: usize) {
    match r {
        Request::Copy(_) | Request::Tag { .. } | Request::StatusChanged => unreachable!("handled by the daemon"),
        Request::Notify { title, body } => {
            let mut cmd = Command::new("notify-send");
            // Bodies may contain markup; scripts pass plain text.
            cmd.args(["--app-name=qlip", "--icon=edit-paste", "--"]).arg(title).arg(escape(&body));
            detach(cmd, None);
        }
        Request::Spawn { argv, input, reply } => {
            let mut cmd = Command::new(&argv[0]);
            cmd.args(&argv[1..]);
            let Some(reply) = reply else { return detach(cmd, input) };
            tokio::spawn(async move {
                let result = actions::run_captured(cmd, input.unwrap_or_default(), max).await;
                reply.send(match result {
                    Ok((status, out, err)) => Ok(Response::Exit {
                        code: status.code(),
                        stdout: String::from_utf8_lossy(&out).into_owned(),
                        stderr: String::from_utf8_lossy(&err).into_owned(),
                    }),
                    Err(e) => Err(e.to_string()),
                });
            });
        }
        Request::Http { post, url, headers, body, reply } => {
            tokio::task::spawn_blocking(move || reply.send(http(post, &url, &headers, &body, max)));
        }
    }
}

/// Run a program nobody waits for; it may keep running, like a video player.
fn detach(mut cmd: Command, input: Option<String>) {
    let program = cmd.as_std().get_program().to_string_lossy().into_owned();
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::null()).stderr(Stdio::null());
    match cmd.spawn() {
        Ok(mut child) => {
            if let Some(input) = input {
                actions::feed_stdin(&mut child, input);
            }
            tokio::spawn(async move { child.wait().await });
        }
        Err(e) => tracing::warn!("cannot run {program}: {e}"),
    }
}

fn http(post: bool, url: &str, headers: &[(String, String)], body: &str, max: usize) -> Result<Response, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(HTTP_TIMEOUT))
        .http_status_as_error(false) // scripts see the status
        .user_agent(concat!("qlip/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let result = if post {
        headers.iter().fold(agent.post(url), |r, (k, v)| r.header(k, v)).send(body)
    } else {
        headers.iter().fold(agent.get(url), |r, (k, v)| r.header(k, v)).call()
    };
    let mut response = result.map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let body = response.body_mut().with_config().limit(max as u64).read_to_vec().map_err(|e| e.to_string())?;
    Ok(Response::Http { status, body: String::from_utf8_lossy(&body).into_owned() })
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// Answers one request with `response` and returns what it received.
    fn server(response: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut got = Vec::new();
            let mut buf = [0; 4096];
            while !(got.ends_with(b"ping") || got.starts_with(b"GET") && got.ends_with(b"\r\n\r\n")) {
                let n = s.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
            }
            s.write_all(response.as_bytes()).unwrap();
            String::from_utf8(got).unwrap()
        });
        (url, t)
    }

    #[test]
    fn http_get_and_post() {
        let (url, t) = server("HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\nConnection: close\r\n\r\ngone");
        assert_eq!(http(false, &url, &[], "", 100), Ok(Response::Http { status: 404, body: "gone".into() }));
        t.join().unwrap();
        let (url, t) = server("HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\npong");
        let headers = [("X-Test".to_owned(), "yes".to_owned())];
        assert_eq!(http(true, &url, &headers, "ping", 100), Ok(Response::Http { status: 200, body: "pong".into() }));
        let got = t.join().unwrap().to_lowercase();
        assert!(got.starts_with("post /x") && got.contains("x-test: yes"), "{got}");
        let (url, t) = server("HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nlong");
        assert!(http(false, &url, &[], "", 3).is_err(), "bodies are limited");
        t.join().unwrap();
    }
}
