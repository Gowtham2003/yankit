//! Turn a raw capture into a storable entry (DESIGN.md §6): size limits,
//! whitespace filter, kind classification, preview, dedupe hash, source URL.

use qlip_proto::{Kind, Origin};
use qlip_store::NewEntry;
use qlip_wayland::{Capture, Selection};

use crate::config::History;

/// Plain-text types, best first (same order as the Wayland crate reads them).
const TEXT_MIMES: &[&str] = &["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];

/// Klipper marks the selections it re-offers with this type.
pub const KLIPPER_REOFFER_MIME: &str = "application/x-kde-onlyReplaceEmpty";

#[derive(Debug, PartialEq)]
pub enum Skip {
    Whitespace,
    TooLarge,
    Nothing,
}

pub fn prepare(c: &Capture, cfg: &History) -> Result<NewEntry, Skip> {
    let had_reps = !c.reps.is_empty();
    let reps: Vec<(String, Vec<u8>)> = c
        .reps
        .iter()
        .filter(|r| !(cfg.ignore_images && r.mime.starts_with("image/")))
        .filter(|r| {
            let limit = if r.mime.starts_with("image/") {
                cfg.max_image_size
            } else {
                cfg.max_text_size
            };
            r.data.len() as u64 <= limit
        })
        .map(|r| (r.mime.clone(), r.data.clone()))
        .collect();
    if reps.is_empty() {
        return Err(if had_reps { Skip::TooLarge } else { Skip::Nothing });
    }

    let find = |m: &str| reps.iter().find(|(x, _)| x == m).map(|(_, d)| d.as_slice());
    let text = TEXT_MIMES
        .iter()
        .find_map(|m| find(m))
        .map(|d| String::from_utf8_lossy(d).into_owned());
    let uris: Vec<String> = find("text/uri-list")
        .map(|d| {
            String::from_utf8_lossy(d)
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let image = reps.iter().find(|(m, _)| m.starts_with("image/"));
    let source_url = source_url(&reps);
    let origin = match c.selection {
        Selection::Clipboard => Origin::Clipboard,
        Selection::Primary => Origin::Primary,
    };
    let entry = |kind, preview: String, search_text: String, key: &[u8]| NewEntry {
        kind,
        preview,
        search_text,
        hash: hash(kind, key),
        reps: reps.clone(),
        source_url: source_url.clone(),
        origin,
        tags: Vec::new(),
    };

    // File lists first: file managers may also offer the paths as text.
    if !uris.is_empty() && uris.iter().all(|u| u.starts_with("file://")) {
        let paths: Vec<String> = uris.iter().map(|u| percent_decode(&u["file://".len()..])).collect();
        let names: Vec<&str> = paths.iter().map(|p| p.rsplit('/').next().unwrap_or(p)).collect();
        let preview = match names.len() {
            1 => names[0].to_owned(),
            n => format!("{n} files: {}", names.join(", ")),
        };
        return Ok(entry(Kind::Files, clip(&preview, 200), paths.join("\n"), uris.join("\n").as_bytes()));
    }

    if let Some((mime, data)) = image
        && text.as_deref().is_none_or(|t| t.trim().is_empty()) {
            let format = mime.trim_start_matches("image/").to_ascii_uppercase();
            let dims = png_size(data).map(|(w, h)| format!("{w}×{h} ")).unwrap_or_default();
            let preview = format!("Image {dims}{format} · {}", human_size(data.len() as u64));
            let search = format!("image {} {}", format.to_lowercase(), source_url.as_deref().unwrap_or(""));
            return Ok(entry(Kind::Image, preview, search, data));
        }

    let text = match text {
        Some(t) => t,
        None if !uris.is_empty() => uris.join("\n"),
        None => match find("text/html") {
            Some(html) => strip_tags(&String::from_utf8_lossy(html)),
            None => return Err(Skip::Nothing),
        },
    };
    if text.trim().is_empty() {
        return Err(if cfg.skip_whitespace || text.is_empty() {
            Skip::Whitespace
        } else {
            Skip::Nothing
        });
    }
    let kind = classify_text(&text);
    Ok(entry(kind, preview(&text), text.clone(), text.as_bytes()))
}

/// The text of a capture whatever else it offers, for `Rules`.
pub fn plain_text(c: &Capture) -> Option<String> {
    let find = |m: &str| c.reps.iter().find(|r| r.mime == m).map(|r| String::from_utf8_lossy(&r.data));
    let text = TEXT_MIMES.iter().find_map(|m| find(m)).filter(|t| !t.trim().is_empty());
    text.or_else(|| find("text/uri-list"))
        .map(|t| t.into_owned())
        .or_else(|| find("text/html").map(|h| strip_tags(&h)))
}

fn hash(kind: Kind, key: &[u8]) -> [u8; 32] {
    // Images and text with the same bytes are different entries.
    let family: &[u8] = match kind {
        Kind::Image => b"image\0",
        Kind::Files => b"files\0",
        _ => b"text\0",
    };
    let mut h = blake3::Hasher::new();
    h.update(family);
    h.update(key);
    *h.finalize().as_bytes()
}

pub fn classify_text(text: &str) -> Kind {
    let t = text.trim();
    let single_line = !t.contains('\n');

    if single_line && is_color(t) {
        return Kind::Color;
    }
    if single_line && !t.contains(char::is_whitespace) {
        let lower = t.to_ascii_lowercase();
        if ["http://", "https://", "ftp://", "mailto:", "www."]
            .iter()
            .any(|p| lower.starts_with(p))
        {
            return Kind::Url;
        }
    }
    if (!single_line && looks_like_code(t)) || (single_line && looks_like_code_line(t)) {
        return Kind::Code;
    }
    Kind::Text
}

fn is_color(t: &str) -> bool {
    if let Some(hex) = t.strip_prefix('#') {
        return matches!(hex.len(), 3 | 4 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    let lower = t.to_ascii_lowercase();
    ["rgb(", "rgba(", "hsl(", "hsla(", "oklch("]
        .iter()
        .any(|p| lower.starts_with(p))
        && lower.ends_with(')')
        && t.len() <= 64
}

/// One line of code, judged on strong signals only, so a sentence that
/// happens to contain parentheses or start with "let" stays text.
fn looks_like_code_line(t: &str) -> bool {
    if t.len() > 1000 || t.len() < 4 {
        return false;
    }
    let syntax = |c: char| matches!(c, '(' | '=' | '{' | ';' | '[');
    // `fn main() { … }`, `if (x) { y(); }`, `{"a": 1}`
    let braces = t.contains('{') && t.ends_with('}') && t.contains(['(', ':', ';', '"']);
    // `let x = 5;`, `foo(bar);`, `SELECT * FROM t;` — prose rarely ends with ';'.
    let statement = t.ends_with(';') && t.contains(['=', '(', '*']);
    let lower = t.to_ascii_lowercase();
    let keyword = [
        "fn ", "pub fn ", "def ", "function ", "const ", "let ", "var ", "import ", "from ", "#include", "select ",
        "insert into ", "update ", "delete from ", "class ", "async fn ", "export ",
    ]
    .iter()
    .any(|k| lower.starts_with(k))
        && t.contains(syntax)
        && !t.ends_with(['.', '!', '?']);
    // `git log --oneline | head`, `make && make install` — a pipeline with flags.
    let shell = (t.contains(" | ") || t.contains(" && ")) && t.split_whitespace().any(|w| w.starts_with('-') && w.len() > 1);
    braces || statement || keyword || shell
}

fn looks_like_code(t: &str) -> bool {
    let lines: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.len() < 2 {
        return false;
    }
    let mut score = 0usize;
    for l in &lines {
        let s = l.trim_end();
        let trimmed = s.trim_start();
        if s.ends_with(['{', '}', ';', ')']) || trimmed.starts_with('}') {
            score += 2;
        }
        if s.starts_with("    ") || s.starts_with('\t') {
            score += 1;
        }
        for kw in [
            "fn ", "let ", "const ", "def ", "class ", "import ", "return ", "#include", "function ", "if (", "=>",
            "->", "pub ", "var ", "local ", "end",
        ] {
            if trimmed.starts_with(kw) || (kw.len() > 2 && trimmed.contains(kw)) {
                score += 1;
                break;
            }
        }
    }
    score * 2 >= lines.len() * 3
}

/// Single line, whitespace collapsed, at most 200 characters.
pub fn preview(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    clip(&collapsed, 200)
}

fn clip(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

fn source_url(reps: &[(String, Vec<u8>)]) -> Option<String> {
    for (mime, data) in reps {
        let url = match mime.as_str() {
            // UTF-16LE "url\ntitle".
            "text/x-moz-url" if data.len() >= 2 => {
                let units: Vec<u16> = data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&units)
            }
            "chromium/x-source-url" => String::from_utf8_lossy(data).into_owned(),
            _ => continue,
        };
        let url = url.lines().next().unwrap_or("").trim_matches(['\0', ' ']).to_owned();
        if url.contains("://") {
            return Some(url);
        }
    }
    None
}

fn png_size(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 24 || &data[..8] != b"\x89PNG\r\n\x1a\n" || &data[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(data[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(data[20..24].try_into().ok()?);
    Some((w, h))
}

pub fn human_size(n: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

/// A path for a `file://` URI.
pub(crate) fn percent_encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(crate) fn percent_decode(s: &str) -> String {
    fn hex(b: u8) -> Option<u8> {
        (b as char).to_digit(16).map(|d| d as u8)
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use qlip_wayland::Representation;
    use std::time::Duration;

    fn cap(sel: Selection, reps: &[(&str, &[u8])]) -> Capture {
        Capture {
            selection: sel,
            offered: reps.iter().map(|(m, _)| m.to_string()).collect(),
            reps: reps
                .iter()
                .map(|(m, d)| Representation { mime: m.to_string(), data: d.to_vec() })
                .collect(),
            skipped: vec![],
            read_time: Duration::ZERO,
        }
    }

    fn cfg() -> History {
        History::default()
    }

    #[test]
    fn text_kinds() {
        assert_eq!(classify_text("https://example.org/x?y=1"), Kind::Url);
        assert_eq!(classify_text("www.kde.org"), Kind::Url);
        assert_eq!(classify_text("see https://example.org"), Kind::Text);
        assert_eq!(classify_text("#7aa2f7"), Kind::Color);
        assert_eq!(classify_text("rgb(1, 2, 3)"), Kind::Color);
        assert_eq!(classify_text("#notacolor"), Kind::Text);
        assert_eq!(classify_text("fn main() {\n    println!(\"hi\");\n}"), Kind::Code);
        for code in [
            "fn main() { println!(\"hello qlip\"); }",
            "let x = foo(1);",
            "SELECT * FROM entries WHERE pinned = 1;",
            "git log --oneline | head -5",
            "const answer = 42",
            "import { useState } from 'react'",
            "{\"a\": 1, \"b\": [2, 3]}",
        ] {
            assert_eq!(classify_text(code), Kind::Code, "{code}");
        }
        for text in [
            "Meeting notes: ship M3 on Friday",
            "let me know (when you can).",
            "The quick brown fox jumps over the lazy dog",
            "Lunch = pizza (again)",
            "from here on, things get easier.",
            "select all the files you need",
            "cats | dogs",
        ] {
            assert_eq!(classify_text(text), Kind::Text, "{text}");
        }
        assert_eq!(classify_text("Dear Bob,\nthanks for the update.\nCheers"), Kind::Text);
    }

    #[test]
    fn whitespace_is_skipped() {
        let c = cap(Selection::Primary, &[("text/plain;charset=utf-8", b"\n\n\n")]);
        assert_eq!(prepare(&c, &cfg()).unwrap_err(), Skip::Whitespace);
    }

    #[test]
    fn text_preview_and_dedupe_ignore_html() {
        let a = cap(Selection::Clipboard, &[("text/plain;charset=utf-8", b"hello\n  world"), ("text/html", b"<b>x</b>")]);
        let b = cap(Selection::Primary, &[("UTF8_STRING", b"hello\n  world")]);
        let ea = prepare(&a, &cfg()).unwrap();
        let eb = prepare(&b, &cfg()).unwrap();
        assert_eq!(ea.preview, "hello world");
        assert_eq!(ea.hash, eb.hash);
        assert_eq!(ea.reps.len(), 2);
    }

    #[test]
    fn dolphin_files() {
        let c = cap(
            Selection::Clipboard,
            &[("text/uri-list", b"file:///home/a/My%20Pics/wall.jpg\r\nfile:///home/a/b.txt\r\n")],
        );
        let e = prepare(&c, &cfg()).unwrap();
        assert_eq!(e.kind, Kind::Files);
        assert_eq!(e.preview, "2 files: wall.jpg, b.txt");
        assert_eq!(e.search_text, "/home/a/My Pics/wall.jpg\n/home/a/b.txt");
    }

    #[test]
    fn browser_image_with_source() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&64u32.to_be_bytes());
        png.extend_from_slice(&32u32.to_be_bytes());
        let moz: Vec<u8> = "https://commons.wikimedia.org/x.png\nTitle"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        let c = cap(
            Selection::Clipboard,
            &[("text/html", b"<img src=\"x\"/>"), ("image/png", &png), ("text/x-moz-url", &moz)],
        );
        let e = prepare(&c, &cfg()).unwrap();
        assert_eq!(e.kind, Kind::Image);
        assert_eq!(e.preview, "Image 64×32 PNG · 24 B");
        assert_eq!(e.source_url.as_deref(), Some("https://commons.wikimedia.org/x.png"));
    }

    #[test]
    fn limits_and_ignore_images() {
        let mut c = cfg();
        c.max_text_size = 4;
        let big = cap(Selection::Clipboard, &[("text/plain", b"too long")]);
        assert_eq!(prepare(&big, &c).unwrap_err(), Skip::TooLarge);

        c.ignore_images = true;
        let img = cap(Selection::Clipboard, &[("image/png", b"png")]);
        assert_eq!(prepare(&img, &c).unwrap_err(), Skip::TooLarge);
    }

    #[test]
    fn html_only_falls_back_to_stripped_text() {
        let c = cap(Selection::Clipboard, &[("text/html", b"<p>Hi <b>there</b></p>")]);
        assert_eq!(prepare(&c, &cfg()).unwrap().preview, "Hi there");
    }

    #[test]
    fn preview_is_clipped() {
        let p = preview(&"x".repeat(500));
        assert_eq!(p.chars().count(), 200);
        assert!(p.ends_with('…'));
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("/a%20b/%E2%9C%93"), "/a b/✓");
        assert_eq!(percent_decode("/100%"), "/100%");
        assert_eq!(percent_encode("/a b/✓%"), "/a%20b/%E2%9C%93%25");
        assert_eq!(percent_decode("/x%2"), "/x%2");
        assert_eq!(percent_decode("/%✓"), "/%✓");
    }
}
