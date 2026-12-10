//! Actions offered for an entry (DESIGN.md §9, Klipper's "actions"): a few
//! built-in ones plus `[[actions]]` from config.toml. Lua actions come in M4.

use std::time::Duration;

use qlip_proto::{ActionInfo, Kind};
use regex::Regex;
use tokio::io::AsyncWriteExt;

use crate::config::{ActionConfig, ActionOutput};

/// How long an action with `output = "copy"` may run.
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub struct Action {
    pub id: String,
    pub name: String,
    regex: Option<Regex>,
    kinds: Vec<Kind>,
    pub run: Run,
}

#[derive(Debug)]
pub enum Run {
    /// Open the URL or the first file with the desktop's default app.
    Open,
    /// Replace the text with `f(text)` as a new entry, and copy it.
    Transform(fn(&str) -> String),
    Command { command: String, output: ActionOutput },
}

/// What running an action asks the daemon to do next.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Nothing,
    /// Store this text as a new entry and copy it.
    Copy(String),
}

#[derive(Debug, thiserror::Error)]
pub enum ActionError {
    #[error("{0}")]
    Spawn(String),
    #[error("the command failed: {0}")]
    Failed(String),
    #[error("the command did not finish within {}s", COMMAND_TIMEOUT.as_secs())]
    Timeout,
    #[error("the command printed nothing")]
    NoOutput,
}

fn join_lines(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Build the action list: built-ins first, then the configured ones.
pub fn build(configured: &[ActionConfig]) -> Result<Vec<Action>, String> {
    let text_kinds = vec![Kind::Text, Kind::Code, Kind::Url, Kind::Color, Kind::Other];
    let builtin = |id: &str, name: &str, kinds: Vec<Kind>, run: Run| Action {
        id: format!("builtin:{id}"),
        name: name.into(),
        regex: None,
        kinds,
        run,
    };
    let mut actions = vec![
        builtin("open", "Open", vec![Kind::Url, Kind::Files], Run::Open),
        builtin("trim", "Trim whitespace", text_kinds.clone(), Run::Transform(|t| t.trim().to_owned())),
        builtin("join-lines", "Join lines", text_kinds.clone(), Run::Transform(join_lines)),
        builtin("upper", "UPPER CASE", text_kinds.clone(), Run::Transform(str::to_uppercase)),
        builtin("lower", "lower case", text_kinds, Run::Transform(str::to_lowercase)),
    ];
    for (i, a) in configured.iter().enumerate() {
        let regex = a
            .regex
            .as_deref()
            .map(Regex::new)
            .transpose()
            .map_err(|e| format!("[[actions]] {:?}: {e}", a.name))?;
        actions.push(Action {
            id: format!("config:{i}"),
            name: a.name.clone(),
            regex,
            kinds: a.kinds.clone(),
            run: Run::Command { command: a.command.clone(), output: a.output.clone() },
        });
    }
    Ok(actions)
}

impl Action {
    pub fn info(&self) -> ActionInfo {
        ActionInfo { id: self.id.clone(), name: self.name.clone() }
    }

    /// Whether this action is offered for an entry of `kind` with `text`.
    pub fn applies(&self, kind: Kind, text: Option<&str>) -> bool {
        if !self.kinds.is_empty() && !self.kinds.contains(&kind) {
            return false;
        }
        match (&self.run, text) {
            (Run::Open, Some(_)) => true,
            (Run::Transform(f), Some(t)) => f(t) != t,
            (Run::Command { .. }, Some(t)) => self.regex.as_ref().is_none_or(|r| r.is_match(t)),
            // Without text only kind-filtered commands without a regex apply (images).
            (Run::Command { .. }, None) => self.regex.is_none() && !self.kinds.is_empty(),
            _ => false,
        }
    }

    /// Run for entry `id` (exported to commands as `$QLIP_ID`, so they can
    /// fetch other representations with `qlip get`).
    pub async fn run(&self, id: i64, text: &str) -> Result<Outcome, ActionError> {
        match &self.run {
            Run::Transform(f) => Ok(Outcome::Copy(f(text))),
            Run::Open => {
                let target = open_target(text).ok_or_else(|| ActionError::Spawn("nothing to open".into()))?;
                spawn_detached(tokio::process::Command::new("xdg-open").arg(target))?;
                Ok(Outcome::Nothing)
            }
            Run::Command { command, output } => {
                let mut cmd = tokio::process::Command::new("sh");
                cmd.arg("-c")
                    .arg(expand(command, text))
                    .env("QLIP_TEXT", text)
                    .env("QLIP_ID", id.to_string())
                    .stdin(std::process::Stdio::piped());
                match output {
                    ActionOutput::Ignore => {
                        let mut child = cmd
                            .stdout(std::process::Stdio::null())
                            .spawn()
                            .map_err(|e| ActionError::Spawn(format!("sh: {e}")))?;
                        feed_stdin(&mut child, text.to_owned());
                        tokio::spawn(async move { child.wait().await });
                        Ok(Outcome::Nothing)
                    }
                    ActionOutput::Copy => {
                        let mut child = cmd
                            .stdout(std::process::Stdio::piped())
                            .stderr(std::process::Stdio::piped())
                            .kill_on_drop(true)
                            .spawn()
                            .map_err(|e| ActionError::Spawn(format!("sh: {e}")))?;
                        feed_stdin(&mut child, text.to_owned());
                        let out = tokio::time::timeout(COMMAND_TIMEOUT, child.wait_with_output())
                            .await
                            .map_err(|_| ActionError::Timeout)?
                            .map_err(|e| ActionError::Spawn(e.to_string()))?;
                        if !out.status.success() {
                            let err = String::from_utf8_lossy(&out.stderr);
                            let err = err.trim();
                            return Err(ActionError::Failed(if err.is_empty() {
                                out.status.to_string()
                            } else {
                                err.chars().take(300).collect()
                            }));
                        }
                        let text = String::from_utf8_lossy(&out.stdout);
                        let text = text.strip_suffix('\n').unwrap_or(&text);
                        if text.trim().is_empty() {
                            return Err(ActionError::NoOutput);
                        }
                        Ok(Outcome::Copy(text.to_owned()))
                    }
                }
            }
        }
    }
}

fn feed_stdin(child: &mut tokio::process::Child, text: String) {
    if let Some(mut stdin) = child.stdin.take() {
        // A command that ignores stdin closes it early; that is not an error.
        tokio::spawn(async move {
            let _ = stdin.write_all(text.as_bytes()).await;
        });
    }
}

fn spawn_detached(cmd: &mut tokio::process::Command) -> Result<(), ActionError> {
    let mut child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| ActionError::Spawn(e.to_string()))?;
    tokio::spawn(async move { child.wait().await });
    Ok(())
}

/// The URL in a URL entry, or the first URI of a file list.
fn open_target(text: &str) -> Option<&str> {
    text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#'))
}

/// Replace `%s` with the quoted text and `%%` with `%` (Klipper's syntax).
pub fn expand(command: &str, text: &str) -> String {
    let mut out = String::with_capacity(command.len());
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push_str(&shell_quote(text)),
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    out
}

/// Quote for `sh`: `'…'`, with embedded quotes as `'\''`.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(name: &str, regex: Option<&str>, kinds: Vec<Kind>, command: &str, output: ActionOutput) -> ActionConfig {
        ActionConfig { name: name.into(), regex: regex.map(Into::into), kinds, command: command.into(), output }
    }

    fn ids(actions: &[Action], kind: Kind, text: Option<&str>) -> Vec<String> {
        actions.iter().filter(|a| a.applies(kind, text)).map(|a| a.id.clone()).collect()
    }

    #[test]
    fn applicability() {
        let a = build(&[
            cfg("bug", Some(r"^#\d+$"), vec![], "true", ActionOutput::Ignore),
            cfg("img", None, vec![Kind::Image], "true", ActionOutput::Ignore),
        ])
        .unwrap();
        assert_eq!(ids(&a, Kind::Text, Some("#42")), ["config:0"]);
        assert_eq!(ids(&a, Kind::Text, Some(" Hi\nthere ")), ["builtin:trim", "builtin:join-lines", "builtin:upper", "builtin:lower"]);
        assert_eq!(ids(&a, Kind::Url, Some("https://kde.org")), ["builtin:open", "builtin:upper"]);
        assert_eq!(ids(&a, Kind::Image, None), ["config:1"]);
        assert!(build(&[cfg("bad", Some("("), vec![], "true", ActionOutput::Ignore)]).is_err());
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(expand("echo %s %%s 100% %", "a b"), "echo 'a b' %s 100% %");
    }

    #[tokio::test]
    async fn commands_and_transforms() {
        let a = build(&[
            cfg("rev", None, vec![], "printf %s \"$QLIP_TEXT\" | rev", ActionOutput::Copy),
            cfg("arg", None, vec![], "printf '[%%s]' %s", ActionOutput::Copy),
            cfg("stdin", None, vec![], "tr a-z A-Z", ActionOutput::Copy),
            cfg("fail", None, vec![], "echo nope >&2; exit 3", ActionOutput::Copy),
        ])
        .unwrap();
        let by = |id: &str| a.iter().find(|x| x.id == id).unwrap();
        assert_eq!(by("builtin:join-lines").run(1, " a\n b ").await.unwrap(), Outcome::Copy("a b".into()));
        assert_eq!(by("config:0").run(1, "abc").await.unwrap(), Outcome::Copy("cba".into()));
        assert_eq!(by("config:1").run(1, "it's $HOME").await.unwrap(), Outcome::Copy("[it's $HOME]".into()));
        assert_eq!(by("config:2").run(1, "abc").await.unwrap(), Outcome::Copy("ABC".into()));
        let e = by("config:3").run(1, "x").await.unwrap_err();
        assert_eq!(e.to_string(), "the command failed: nope");
    }
}
