//! Read the text in images, so that search finds them (docs/FUTURE.md §12).
//!
//! A program does the reading, Tesseract by default. It is optional: without
//! it everything else works, and images wait until it is there. Images go to
//! it through a pipe, one at a time and with the lowest priority.

use std::collections::HashSet;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use qlip_proto::{DaemonEvent, Kind, OcrState, OcrStatus, RpcError};
use tokio::process::Command;
use tokio::sync::broadcast::Receiver;
use tokio::sync::broadcast::error::RecvError;

use crate::actions::{collect, feed_stdin};
use crate::config::Ocr;
use crate::daemon::{Daemon, now_ms};
use crate::rules::Rules;

const TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 5 } else { 30 });
const MAX_OUTPUT: usize = 1 << 20;
/// At most this long a rest after each image, so that a long backlog does not
/// keep a processor busy all the time.
const MAX_REST: Duration = Duration::from_secs(1);

/// Tesseract twice: its normal way keeps the order of the text, and the other
/// one also finds light text on dark next to dark on light, as on a desktop
/// with several windows. Neither finds everything the other does.
const PASSES: [&[&str]; 2] = [&["--psm", "3"], &["--psm", "11", "-c", "thresholding_method=1"]];

/// The commands to run on each image.
fn commands(cfg: &Ocr) -> Vec<Vec<String>> {
    let languages = cfg.languages.join("+");
    if !cfg.command.is_empty() {
        return vec![cfg.command.iter().map(|a| a.replace("{languages}", &languages)).collect()];
    }
    let base = ["tesseract", "-", "-", "-l", &languages];
    PASSES.iter().map(|p| base.iter().chain(p.iter()).map(|a| a.to_string()).collect()).collect()
}

/// Images that were read with other commands are read again.
fn engine(cfg: &Ocr) -> String {
    commands(cfg).iter().map(|c| c.join(" ")).collect::<Vec<_>>().join(" | ")
}

fn program(cfg: &Ocr) -> &str {
    cfg.command.first().map_or("tesseract", String::as_str)
}

/// Settings that cannot work.
pub fn check(cfg: &Ocr) -> Result<(), String> {
    if cfg.command.first().is_some_and(|c| c.trim().is_empty()) {
        return Err("ocr.command needs a program".into());
    }
    let fine = |l: &String| {
        l.starts_with(|c: char| c.is_ascii_alphanumeric()) && l.chars().all(|c| c.is_ascii_alphanumeric() || "_-/".contains(c))
    };
    match cfg.languages.iter().find(|l| !fine(l)) {
        Some(l) => Err(format!("ocr.languages: {l:?} is not a language, such as \"eng\"")),
        None if cfg.languages.is_empty() => Err("ocr.languages needs at least one language, such as \"eng\"".into()),
        None => Ok(()),
    }
}

fn is_program(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let runs = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if name.contains('/') {
        return runs(Path::new(name));
    }
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| runs(&dir.join(name))))
}

/// Whether images can be read now, and the installed languages if known.
async fn state(cfg: &Ocr) -> (OcrState, Vec<String>) {
    let program = program(cfg);
    if !is_program(program) {
        return (OcrState::NoProgram, Vec::new());
    }
    if Path::new(program).file_name().is_none_or(|n| n != "tesseract") {
        return (OcrState::Ready, Vec::new());
    }
    let list = Command::new(program).arg("--list-langs").stdin(Stdio::null()).kill_on_drop(true).output();
    let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(5), list).await else {
        return (OcrState::NoProgram, Vec::new());
    };
    // A headline, then one name per line.
    let installed: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .skip(1)
        .map(str::trim)
        .filter(|l| !l.is_empty() && *l != "osd") // osd finds the orientation, no text
        .map(str::to_owned)
        .collect();
    let ready = cfg.languages.iter().all(|l| installed.contains(l));
    (if ready { OcrState::Ready } else { OcrState::MissingLanguages }, installed)
}

/// Run the program on one image.
async fn read(command: &[String], image: Vec<u8>) -> Result<String, String> {
    let mut child = Command::new(&command[0])
        .args(&command[1..])
        .env("OMP_THREAD_LIMIT", "1") // more threads make Tesseract slower
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    let pid = child.id().and_then(|p| rustix::process::Pid::from_raw(p as i32));
    if let Some(pid) = pid {
        let _ = rustix::process::setpriority_process(Some(pid), 19);
    }
    feed_stdin(&mut child, image);
    let result = match tokio::time::timeout(TIMEOUT, collect(&mut child, MAX_OUTPUT)).await {
        Err(_) => Err("it took too long".to_owned()),
        Ok(Err(e)) => Err(e.to_string()),
        Ok(Ok((status, out, _))) if status.success() => Ok(tidy(&String::from_utf8_lossy(&out))),
        Ok(Ok((status, _, err))) => {
            Err(format!("{status}: {}", String::from_utf8_lossy(&err).lines().last().unwrap_or_default()))
        }
    };
    if result.is_err()
        && let Some(pid) = pid
    {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    result
}

/// What the commands found, each line once. The one that found the most words
/// comes first, then lines of the others that have a new word.
async fn read_all(commands: &[Vec<String>], image: Vec<u8>) -> Result<String, String> {
    let words = |t: &str| t.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 2).map(str::to_lowercase).collect::<HashSet<_>>();
    let (mut found, mut error) = (Vec::new(), String::new());
    for c in commands {
        match read(c, image.clone()).await {
            Ok(t) => found.push((words(&t), t)),
            Err(e) => error = e,
        }
    }
    found.sort_by_key(|(w, _)| std::cmp::Reverse(w.len())); // stable
    let mut found = found.into_iter();
    let (mut known, mut text) = found.next().ok_or(error)?;
    for line in found.flat_map(|(_, t)| t.lines().map(str::to_owned).collect::<Vec<_>>()) {
        let new = words(&line);
        if !new.is_subset(&known) {
            known.extend(new);
            text.push('\n');
            text.push_str(&line);
        }
    }
    Ok(text)
}

/// Without empty lines, control characters, and the invisible U+200C that
/// Tesseract puts at the end of Tamil words. Inside a word it has a meaning.
fn tidy(text: &str) -> String {
    let line = |l: &str| {
        let mut out = String::with_capacity(l.len());
        for c in l.chars().filter(|c| !c.is_control() || *c == '\t') {
            if !c.is_alphanumeric() && c != '\u{200c}' {
                out.truncate(out.trim_end_matches('\u{200c}').len());
            }
            out.push(c);
        }
        out.trim_end_matches('\u{200c}').trim().to_owned()
    };
    text.lines().map(line).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// A rule for a whole text also counts for a single line or word of an image,
/// where a token is rarely alone.
pub(crate) fn is_ignored(rules: &Rules, text: &str) -> bool {
    rules.matches(text) || text.lines().any(|l| rules.matches(l) || l.split_whitespace().any(|w| rules.matches(w)))
}

/// Wait until there may be images to read. False if qlipd ends.
pub(crate) async fn new_images(events: &mut Receiver<DaemonEvent>, wake: &tokio::sync::Notify) -> bool {
    loop {
        let event = tokio::select! {
            e = events.recv() => e,
            _ = wake.notified() => return true,
        };
        match event {
            Ok(DaemonEvent::EntryAdded { entry }) if entry.kind == Kind::Image => return true,
            Ok(DaemonEvent::HistoryChanged | DaemonEvent::ConfigChanged | DaemonEvent::EncryptionChanged) => return true,
            Ok(_) => {}
            Err(RecvError::Lagged(_)) => return true,
            Err(RecvError::Closed) => return false,
        }
    }
}

impl Daemon {
    pub(crate) async fn ocr_status(&self) -> OcrStatus {
        let cfg = self.settings().cfg.ocr.clone();
        let (state, installed) = state(&cfg).await;
        let engine = engine(&cfg);
        // Locked: nothing to count.
        let (read, failed, waiting) = self.db(move |s| s.image_text_counts(&engine)).await.unwrap_or_default();
        if cfg.enabled && state == OcrState::Ready && waiting > 0 {
            self.ocr_wake.notify_one(); // it may have been installed just now
        }
        OcrStatus { enabled: cfg.enabled, state, installed, read, failed, waiting }
    }

    /// Read images whenever there are some that were not read.
    pub async fn run_ocr(self: Arc<Self>) {
        let mut events = self.subscribe();
        loop {
            self.read_images().await;
            if !new_images(&mut events, &self.ocr_wake).await {
                return;
            }
        }
    }

    async fn read_images(&self) {
        let mut ready_for = None;
        loop {
            let st = self.settings();
            if !st.cfg.ocr.enabled {
                return;
            }
            let engine = engine(&st.cfg.ocr);
            // The newest first, so a new copy does not wait for the old ones.
            let e = engine.clone();
            let Ok(Some(id)) = self.db(move |s| s.next_unread_image(&e)).await else { return };
            if ready_for.as_ref() != Some(&engine) {
                let (state, _) = state(&st.cfg.ocr).await;
                if state != OcrState::Ready {
                    tracing::debug!(?state, "images are waiting to be read");
                    return;
                }
                ready_for = Some(engine.clone());
            }
            let started = Instant::now();
            let image = self.db(move |s| Ok(s.load_all(id)?.into_iter().find(|(m, _)| m.starts_with("image/")))).await;
            let text = match image {
                Ok(Some((_, data))) => read_all(&commands(&st.cfg.ocr), data).await,
                Ok(None) => Err("no image".into()),
                Err(e) if e.code == RpcError::LOCKED => return,
                Err(e) => Err(e.message),
            };
            let text = match text {
                Ok(t) if is_ignored(&st.ignore, &t) => {
                    tracing::debug!(id, "the text in an image matches privacy.ignore_text; not stored");
                    Some(String::new())
                }
                Ok(t) => Some(t),
                // Removed or updated just now: the image is not to blame.
                Err(_) if !is_program(program(&st.cfg.ocr)) => return,
                Err(e) => {
                    tracing::info!(id, "cannot read the text in an image: {e}");
                    None
                }
            };
            match self.db(move |s| s.set_image_text(id, &engine, text.as_deref(), now_ms())).await {
                Ok(Some(entry)) => self.emit(DaemonEvent::EntryUpdated { entry }),
                Ok(None) => {} // deleted meanwhile
                Err(e) => {
                    tracing::error!(id, "cannot store the text in an image: {}", e.message);
                    return;
                }
            }
            tokio::time::sleep(started.elapsed().min(MAX_REST)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings() {
        let cfg = Ocr::default();
        assert!(!cfg.enabled);
        assert!(check(&cfg).is_ok());
        let two = Ocr { languages: vec!["eng".into(), "tam".into()], ..cfg.clone() };
        assert!(commands(&two).iter().all(|c| c[0] == "tesseract" && c.contains(&"eng+tam".to_owned())));
        assert_ne!(engine(&two), engine(&cfg));
        let own = Ocr { command: vec!["x".into(), "-l={languages}".into()], ..two };
        assert_eq!(commands(&own), [["x", "-l=eng+tam"]]);
        for bad in ["", "-l", "eng+tam", "a b"] {
            assert!(check(&Ocr { languages: vec![bad.into()], ..cfg.clone() }).is_err(), "{bad:?}");
        }
        assert!(check(&Ocr { languages: vec![], ..cfg.clone() }).is_err());
        assert!(check(&Ocr { languages: vec!["chi_sim".into(), "script/Latin".into()], ..cfg.clone() }).is_ok());
        assert!(check(&Ocr { command: vec![" ".into()], ..cfg }).is_err());
    }

    #[test]
    fn text_is_tidied_and_checked() {
        assert_eq!(tidy(" a \n\n \u{c}\nb\tc\r\n"), "a\nb\tc");
        assert_eq!(tidy("எண்\u{200c} இல்\u{200c}, உள்\u{200c}"), "எண் இல், உள்");
        assert_eq!(tidy("می\u{200c}خواهم"), "می\u{200c}خواهم");
        let rules = Rules::new(&[r"^tok_\w+$".to_owned()]).unwrap();
        assert!(is_ignored(&rules, "Your key\nkey: tok_abc copy"));
        assert!(!is_ignored(&rules, "Your key\nxtok_abc"));
    }

    #[tokio::test]
    async fn programs() {
        let sh = |c: &str| vec!["sh".to_owned(), "-c".to_owned(), c.to_owned()];
        assert_eq!(read(&sh("tr a-z A-Z"), b"text\n\n".to_vec()).await.unwrap(), "TEXT");
        assert!(read(&sh("echo no >&2; exit 3"), vec![0; 1 << 20]).await.unwrap_err().contains("no"));
        assert!(read(&sh("yes"), vec![]).await.is_err());
        assert_eq!(read(&sh("nice"), vec![]).await.unwrap(), "19");
        let two = [sh("echo 'one two six'; echo same line"), sh("echo same; echo 'three more words'; echo two"), sh("exit 1")];
        assert_eq!(read_all(&two, vec![]).await.unwrap(), "one two six\nsame line\nthree more words");
        assert!(read_all(&two[2..], vec![]).await.is_err());
        let none = Ocr { command: vec!["/nonexistent/tesseract".into()], ..Ocr::default() };
        assert_eq!(state(&none).await.0, OcrState::NoProgram);
        assert_eq!(state(&Ocr { command: sh("x"), ..Ocr::default() }).await.0, OcrState::Ready);
    }

    #[tokio::test]
    async fn a_program_that_hangs_is_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pid");
        // The one it started must go, too.
        let c = format!("sleep 60 & echo $! > '{}'; wait", file.display());
        assert!(read(&["sh".into(), "-c".into(), c], vec![]).await.unwrap_err().contains("too long"));
        let pid = std::fs::read_to_string(file).unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", pid.trim())).unwrap_or_default();
        assert!(stat.is_empty() || stat.contains(") Z"), "{stat}");
    }

    /// Real images with the real program, if it is there.
    #[tokio::test]
    async fn tesseract_reads_screenshots() {
        let cfg = Ocr::default();
        if state(&cfg).await.0 != OcrState::Ready {
            eprintln!("skipped: Tesseract with English is not installed");
            return;
        }
        let image = include_bytes!("../tests/data/windows.png");
        let text = read_all(&commands(&cfg), image.to_vec()).await.unwrap();
        for word in ["Everest", "quarterly", "daemon", "allocated", "println", "Headphones"] {
            assert!(text.contains(word), "{word} is not in {text}");
        }
        assert!(read_all(&commands(&cfg), b"not an image".to_vec()).await.is_err());
    }
}
