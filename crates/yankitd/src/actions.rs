//! Actions offered for an entry (Klipper's "actions"): a few
//! built-in ones plus `[[actions]]` from config.toml. Lua actions are
//! separate (`yankit-lua`); the daemon lists them after these.

use std::time::Duration;

use yankit_proto::{ActionInfo, FileFormat, Kind};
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
    /// Replace the text with `apply(text)` as a new entry, and copy it.
    /// `changes` is a cheap test for whether `apply` would change anything.
    Transform { apply: fn(&str) -> String, changes: fn(&str) -> bool },
    Command { command: String, output: ActionOutput },
    /// The entry's HTML as Markdown.
    Markdown,
    /// Tables, XML and INI as JSON; or JSON itself, indented.
    Json,
    /// Copy the entry as such a file.
    File(FileFormat),
}

/// What running an action asks the daemon to do next.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Nothing,
    /// Store this text as a new entry and copy it.
    Copy(String),
    /// Copy the entry as a file.
    File(FileFormat),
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
    #[error("the command printed more than {0} bytes")]
    TooMuchOutput(usize),
    #[error("the text is too large for %s or $YANKIT_TEXT ({} KiB at most); read it from stdin", ENV_TEXT_LIMIT >> 10)]
    TextTooLarge,
}

/// Larger texts are not put in `$YANKIT_TEXT`: Linux limits one environment
/// string (and one argument) to 128 KiB.
pub const ENV_TEXT_LIMIT: usize = 100 << 10;

fn join_lines(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn joinable(t: &str) -> bool {
    let mut prev_space = true; // leading whitespace counts as a change
    for c in t.chars() {
        let space = c.is_whitespace();
        if space && (c != ' ' || prev_space) {
            return true;
        }
        prev_space = space;
    }
    prev_space && !t.is_empty()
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
        builtin(
            "trim",
            "Trim whitespace",
            text_kinds.clone(),
            Run::Transform { apply: |t| t.trim().to_owned(), changes: |t| t.trim().len() != t.len() },
        ),
        builtin("join-lines", "Join lines", text_kinds.clone(), Run::Transform { apply: join_lines, changes: joinable }),
        builtin(
            "upper",
            "UPPER CASE",
            text_kinds.clone(),
            Run::Transform { apply: str::to_uppercase, changes: |t| t.chars().any(char::is_lowercase) },
        ),
        builtin(
            "lower",
            "lower case",
            text_kinds.clone(),
            Run::Transform { apply: str::to_lowercase, changes: |t| t.chars().any(char::is_uppercase) },
        ),
        builtin("markdown", "As Markdown", text_kinds.clone(), Run::Markdown),
        builtin("json", "As JSON", text_kinds.clone(), Run::Json),
        builtin("file-md", "As a Markdown file", text_kinds.clone(), Run::File(FileFormat::Md)),
        builtin("file-html", "As an HTML file", text_kinds.clone(), Run::File(FileFormat::Html)),
        builtin("file-txt", "As a text file", text_kinds, Run::File(FileFormat::Txt)),
        builtin("file-png", "As a PNG file", vec![Kind::Image], Run::File(FileFormat::Png)),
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

    /// Whether this action is offered for an entry of `kind` with `text`,
    /// and with `html` if it is formatted.
    pub fn applies(&self, kind: Kind, text: Option<&str>, html: bool) -> bool {
        if !self.kinds.is_empty() && !self.kinds.contains(&kind) {
            return false;
        }
        match (&self.run, text) {
            (Run::Open, Some(_)) => true,
            (Run::Transform { changes, .. }, Some(t)) => changes(t),
            (Run::Markdown | Run::File(FileFormat::Md | FileFormat::Html), _) => html,
            (Run::Json, Some(t)) => crate::convert::json(t).is_some_and(|j| j != t),
            (Run::File(FileFormat::Txt), text) => html || text.is_some(),
            (Run::File(FileFormat::Png), _) => true,
            (Run::Command { .. }, Some(t)) => self.regex.as_ref().is_none_or(|r| r.is_match(t)),
            // Without text only kind-filtered commands without a regex apply (images).
            (Run::Command { .. }, None) => self.regex.is_none() && !self.kinds.is_empty(),
            _ => false,
        }
    }

    /// Run for entry `id` (exported to commands as `$YANKIT_ID`, so they can
    /// fetch other representations with `yankit get`). `max_output` caps what
    /// an `output = "copy"` command may print.
    pub async fn run(&self, id: i64, text: &str, html: Option<String>, max_output: usize) -> Result<Outcome, ActionError> {
        match &self.run {
            Run::Markdown => {
                let html = html.unwrap_or_default();
                let md = tokio::task::spawn_blocking(move || crate::convert::markdown(&html)).await;
                match md.unwrap_or_else(|e| Err(e.to_string())).map_err(ActionError::Failed)? {
                    t if t.is_empty() => Err(ActionError::NoOutput),
                    t => Ok(Outcome::Copy(t)),
                }
            }
            Run::Json => crate::convert::json(text).map(Outcome::Copy).ok_or(ActionError::NoOutput),
            Run::File(format) => Ok(Outcome::File(*format)),
            Run::Transform { apply, .. } => Ok(Outcome::Copy(apply(text))),
            Run::Open => {
                let target = open_target(text).ok_or_else(|| ActionError::Spawn("nothing to open".into()))?;
                spawn_detached(tokio::process::Command::new("xdg-open").arg(target))?;
                Ok(Outcome::Nothing)
            }
            Run::Command { command, output } => {
                let env_ok = text.len() <= ENV_TEXT_LIMIT && !text.contains('\0');
                let script = expand(command);
                if !env_ok && script.contains("$YANKIT_TEXT") {
                    return Err(ActionError::TextTooLarge);
                }
                let mut cmd = tokio::process::Command::new("sh");
                cmd.arg("-c").arg(&script).env("YANKIT_ID", id.to_string()).stdin(std::process::Stdio::piped());
                if env_ok {
                    cmd.env("YANKIT_TEXT", text);
                } else {
                    cmd.env_remove("YANKIT_TEXT");
                }
                match output {
                    ActionOutput::Ignore => {
                        let mut child = cmd
                            .stdout(std::process::Stdio::null())
                            .spawn()
                            .map_err(|e| ActionError::Spawn(format!("sh: {e}")))?;
                        feed_stdin(&mut child, text.into());
                        tokio::spawn(async move { child.wait().await });
                        Ok(Outcome::Nothing)
                    }
                    ActionOutput::Copy => {
                        let (status, stdout, stderr) = run_captured(cmd, text.into(), max_output).await?;
                        if !status.success() {
                            let err = String::from_utf8_lossy(&stderr);
                            let err = err.trim();
                            return Err(ActionError::Failed(if err.is_empty() {
                                status.to_string()
                            } else {
                                err.chars().take(300).collect()
                            }));
                        }
                        let text = String::from_utf8_lossy(&stdout);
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

/// Run `cmd` with `input` on stdin and collect its output, for at most
/// [`COMMAND_TIMEOUT`].
pub async fn run_captured(
    mut cmd: tokio::process::Command,
    input: Vec<u8>,
    max_output: usize,
) -> Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>), ActionError> {
    // Its own process group, so a timeout kills pipelines too.
    let mut child = cmd
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| ActionError::Spawn(format!("{}: {e}", cmd.as_std().get_program().to_string_lossy())))?;
    feed_stdin(&mut child, input);
    let pgid = child.id();
    let result = match tokio::time::timeout(COMMAND_TIMEOUT, collect(&mut child, max_output)).await {
        Ok(r) => r,
        Err(_) => Err(ActionError::Timeout),
    };
    if result.is_err()
        && let Some(pgid) = pgid.and_then(|p| rustix::process::Pid::from_raw(p as i32))
    {
        let _ = rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL);
    }
    result
}

/// Wait for the command to exit while reading at most `max` bytes of stdout
/// (and a little stderr). Output still open after the exit (a background
/// grandchild holding the pipe) gets a short grace period, not the timeout.
pub(crate) async fn collect(
    child: &mut tokio::process::Child,
    max: usize,
) -> Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>), ActionError> {
    use tokio::io::AsyncReadExt;
    let mut stdout = child.stdout.take().expect("piped").take(max as u64 + 1);
    let mut stderr = child.stderr.take().expect("piped").take(4096);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = {
        let read_out = stdout.read_to_end(&mut out);
        let read_err = stderr.read_to_end(&mut err);
        tokio::pin!(read_out, read_err);
        let (mut out_done, mut err_done) = (false, false);
        let status = loop {
            tokio::select! {
                r = &mut read_out, if !out_done => {
                    out_done = true;
                    if r.unwrap_or(0) > max {
                        return Err(ActionError::TooMuchOutput(max));
                    }
                }
                _ = &mut read_err, if !err_done => err_done = true,
                s = child.wait() => break s.map_err(|e| ActionError::Spawn(e.to_string()))?,
            }
        };
        let _ = tokio::time::timeout(Duration::from_millis(200), async {
            if !out_done {
                let _ = (&mut read_out).await;
            }
            if !err_done {
                let _ = (&mut read_err).await;
            }
        })
        .await;
        status
    };
    if out.len() > max {
        return Err(ActionError::TooMuchOutput(max));
    }
    Ok((status, out, err))
}

pub fn feed_stdin(child: &mut tokio::process::Child, input: Vec<u8>) {
    if let Some(mut stdin) = child.stdin.take() {
        // A command that ignores stdin closes it early; that is not an error.
        // A grandchild that keeps stdin open must not pin this task forever.
        tokio::spawn(async move {
            let _ = tokio::time::timeout(COMMAND_TIMEOUT, stdin.write_all(&input)).await;
        });
    }
}

pub(crate) fn spawn_detached(cmd: &mut tokio::process::Command) -> Result<(), ActionError> {
    let mut child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| ActionError::Spawn(e.to_string()))?;
    tokio::spawn(async move { child.wait().await });
    Ok(())
}

/// The URL in a URL entry, or the first URI of a file list. `www.` links get
/// a scheme, or xdg-open would take them for file names.
fn open_target(text: &str) -> Option<String> {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#'))?;
    Some(if first.starts_with("www.") { format!("https://{first}") } else { first.to_owned() })
}

/// Klipper's placeholders: `%s` becomes the text and `%%` becomes `%`. The
/// text itself is never spliced into the script, only a reference to
/// `$YANKIT_TEXT`, quoted for where `%s` sits (bare, in `"…"` or in `'…'`), so
/// it is one word and cannot inject shell code.
pub fn expand(command: &str) -> String {
    #[derive(PartialEq)]
    enum Quote {
        None,
        Single,
        Double,
    }
    let mut out = String::with_capacity(command.len() + 16);
    let mut quote = Quote::None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            '%' => match chars.next() {
                Some('s') => out.push_str(match quote {
                    Quote::None => "\"$YANKIT_TEXT\"",
                    Quote::Double => "$YANKIT_TEXT",
                    Quote::Single => "'\"$YANKIT_TEXT\"'",
                }),
                Some('%') => out.push('%'),
                Some(other) => {
                    out.push('%');
                    out.push(other);
                }
                None => out.push('%'),
            },
            '\\' if quote != Quote::Single => {
                out.push(c);
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            '\'' if quote != Quote::Double => {
                quote = if quote == Quote::Single { Quote::None } else { Quote::Single };
                out.push(c);
            }
            '"' if quote != Quote::Single => {
                quote = if quote == Quote::Double { Quote::None } else { Quote::Double };
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(name: &str, regex: Option<&str>, kinds: Vec<Kind>, command: &str, output: ActionOutput) -> ActionConfig {
        ActionConfig { name: name.into(), regex: regex.map(Into::into), kinds, command: command.into(), output }
    }

    fn ids(actions: &[Action], kind: Kind, text: Option<&str>) -> Vec<String> {
        actions.iter().filter(|a| a.applies(kind, text, false)).map(|a| a.id.clone()).collect()
    }

    #[test]
    fn applicability() {
        let a = build(&[
            cfg("bug", Some(r"^#\d+$"), vec![], "true", ActionOutput::Ignore),
            cfg("img", None, vec![Kind::Image], "true", ActionOutput::Ignore),
        ])
        .unwrap();
        assert_eq!(ids(&a, Kind::Text, Some("#42")), ["builtin:file-txt", "config:0"]);
        assert_eq!(ids(&a, Kind::Text, Some(" Hi\nthere ")), ["builtin:trim", "builtin:join-lines", "builtin:upper", "builtin:lower", "builtin:file-txt"]);
        assert_eq!(ids(&a, Kind::Url, Some("https://kde.org")), ["builtin:open", "builtin:upper", "builtin:file-txt"]);
        assert_eq!(ids(&a, Kind::Image, None), ["builtin:file-png", "config:1"]);
        assert!(build(&[cfg("bad", Some("("), vec![], "true", ActionOutput::Ignore)]).is_err());
    }

    #[test]
    fn placeholders() {
        assert_eq!(expand("echo %s %%s 100% %"), "echo \"$YANKIT_TEXT\" %s 100% %");
        assert_eq!(expand("a \"x %s\" 'y %s' \\' %s"), "a \"x $YANKIT_TEXT\" 'y '\"$YANKIT_TEXT\"'' \\' \"$YANKIT_TEXT\"");
        assert_eq!(open_target("www.kde.org").as_deref(), Some("https://www.kde.org"));
        assert_eq!(open_target("# c\nfile:///a\nfile:///b").as_deref(), Some("file:///a"));
        assert!(joinable("a\nb") && joinable(" a") && joinable("a ") && joinable("a  b"));
        assert!(!joinable("a b c") && !joinable(""));
    }

    #[tokio::test]
    async fn commands_and_transforms() {
        let a = build(&[
            cfg("rev", None, vec![], "printf %%s \"$YANKIT_TEXT\" | rev", ActionOutput::Copy),
            cfg("arg", None, vec![], "printf '[%%s]' %s", ActionOutput::Copy),
            cfg("stdin", None, vec![], "tr a-z A-Z", ActionOutput::Copy),
            cfg("fail", None, vec![], "echo nope >&2; exit 3", ActionOutput::Copy),
        ])
        .unwrap();
        let by = |id: &str| a.iter().find(|x| x.id == id).unwrap();
        assert_eq!(by("builtin:join-lines").run(1, " a\n b ", None, 100).await.unwrap(), Outcome::Copy("a b".into()));
        assert_eq!(by("config:0").run(1, "abc", None, 100).await.unwrap(), Outcome::Copy("cba".into()));
        assert_eq!(by("config:1").run(1, "it's $HOME", None, 100).await.unwrap(), Outcome::Copy("[it's $HOME]".into()));
        assert_eq!(by("config:2").run(1, "abc", None, 100).await.unwrap(), Outcome::Copy("ABC".into()));
        let e = by("config:3").run(1, "x", None, 100).await.unwrap_err();
        assert_eq!(e.to_string(), "the command failed: nope");
    }

    #[tokio::test]
    async fn text_cannot_inject_code() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("pwned");
        let evil = format!("$(touch {m}) `touch {m}` '; touch {m}; '\" ; touch {m}; \"", m = marker.display());
        for command in ["printf '%%s' %s", "printf '%%s' '%s'", "printf '%%s' \"%s\""] {
            let a = build(&[cfg("x", None, vec![], command, ActionOutput::Copy)]).unwrap();
            let out = a.last().unwrap().run(1, &evil, None, 1 << 20).await;
            assert!(!marker.exists(), "{command} ran code from the text");
            assert_eq!(out.unwrap(), Outcome::Copy(evil.clone()), "{command}");
        }
    }

    #[tokio::test]
    async fn limits() {
        let a = build(&[
            cfg("yes", None, vec![], "yes", ActionOutput::Copy),
            cfg("bg", None, vec![], "sleep 60 & echo done", ActionOutput::Copy),
            cfg("count", None, vec![], "wc -c | tr -d ' '", ActionOutput::Copy),
            cfg("env", None, vec![], "printf %%s %s", ActionOutput::Copy),
        ])
        .unwrap();
        let by = |id: &str| a.iter().find(|x| x.id == id).unwrap();
        let e = by("config:0").run(1, "", None, 1000).await.unwrap_err();
        assert!(matches!(e, ActionError::TooMuchOutput(1000)), "{e}");

        // A background grandchild holding stdout must not turn success into a timeout.
        let t = std::time::Instant::now();
        assert_eq!(by("config:1").run(1, "", None, 100).await.unwrap(), Outcome::Copy("done".into()));
        assert!(t.elapsed() < Duration::from_secs(5));

        // Text over the environment limit still reaches stdin...
        let big = "x".repeat(ENV_TEXT_LIMIT * 3);
        assert_eq!(by("config:2").run(1, &big, None, 100).await.unwrap(), Outcome::Copy(big.len().to_string()));
        // ...but cannot be used through %s.
        assert!(matches!(by("config:3").run(1, &big, None, 1 << 20).await, Err(ActionError::TextTooLarge)));
    }
}
