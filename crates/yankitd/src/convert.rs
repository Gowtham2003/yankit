//! Entries in other forms: HTML as Markdown, tables and configuration as
//! JSON, and entries as files.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use yankit_proto::FileFormat;
use serde_json::{Map, Value};

/// Longer texts are not examined for whether they could become JSON.
const JSON_LIMIT: usize = 1 << 20;
const MAX_DEPTH: usize = 100;
/// The time to convert HTML grows with the square of this.
const MAX_HTML_DEPTH: usize = 1000;

/// HTML as programs offer it: Firefox uses UTF-16.
pub fn decode(data: &[u8]) -> String {
    let utf16 = |f: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = data[2..].chunks_exact(2).map(|c| f([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    match data {
        [0xFF, 0xFE, ..] => utf16(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => utf16(u16::from_be_bytes),
        _ => String::from_utf8_lossy(data).into_owned(),
    }
}

pub fn markdown(html: &str) -> Result<String, String> {
    if depth(html) > MAX_HTML_DEPTH {
        return Err("this HTML is nested too deeply".into());
    }
    let html = html.to_owned();
    // It calls itself for nested elements.
    let run = move || {
        let options = htmd::options::Options {
            bullet_list_marker: htmd::options::BulletListMarker::Dash,
            ul_bullet_spacing: 1,
            ol_number_spacing: 1,
            ..Default::default()
        };
        let converter = htmd::HtmlToMarkdown::builder()
            .skip_tags(vec!["head", "script", "style", "title", "template"])
            .options(options)
            .build();
        converter.convert(&html).map(|t| t.trim().to_owned()).map_err(|e| e.to_string())
    };
    let thread = std::thread::Builder::new().stack_size(64 << 20).spawn(run).map_err(|e| e.to_string())?;
    thread.join().map_err(|_| "this HTML cannot be converted".to_owned())?
}

/// About how deep the elements are nested. Those that may stay open, such as
/// `<p>` and `<br>`, do not count.
fn depth(html: &str) -> usize {
    const OPEN: [&str; 30] = [
        "p", "li", "td", "th", "tr", "dt", "dd", "thead", "tbody", "tfoot", "colgroup", "option", "optgroup", "rt", "rp", "br",
        "hr", "img", "input", "meta", "link", "area", "base", "col", "embed", "source", "track", "wbr", "param", "html",
    ];
    let (mut now, mut most) = (0usize, 0);
    for tag in html.split('<').skip(1) {
        let (close, tag) = tag.strip_prefix('/').map_or((false, tag), |t| (true, t));
        let name = &tag[..tag.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(tag.len())];
        if name.is_empty() || OPEN.iter().any(|o| o.eq_ignore_ascii_case(name)) {
            continue;
        }
        now = if close { now.saturating_sub(1) } else { now + 1 };
        most = most.max(now);
    }
    most
}

/// The text as indented JSON: JSON itself, a table (CSV, or as spreadsheets
/// copy it), XML, or INI. `None` if it is none of these.
pub fn json(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() || t.len() > JSON_LIMIT {
        return None;
    }
    let value = match t.as_bytes()[0] {
        b'{' => serde_json::from_str(t).ok()?,
        b'[' => serde_json::from_str(t).ok().or_else(|| ini(t))?,
        b'<' => xml(t)?,
        _ => ini(t).or_else(|| table(text))?,
    };
    serde_json::to_string_pretty(&value).ok()
}

fn same(v: &Value, s: &str) -> bool {
    let written = v.to_string();
    written == s
}

/// Numbers and true/false only if nothing is lost: `007` stays a text.
fn scalar(s: &str) -> Value {
    match serde_json::from_str(s) {
        Ok(v @ (Value::Number(_) | Value::Bool(_))) if same(&v, s) => v,
        _ => Value::String(s.to_owned()),
    }
}

fn table(text: &str) -> Option<Value> {
    let first = text.lines().next()?;
    let delimiter = ['\t', ';', ','].into_iter().find(|d| first.contains(*d))?;
    let mut rows = rows(text.trim_end_matches(['\n', '\r']), delimiter)?;
    let width = rows[0].len();
    if rows.len() < 2 || rows.iter().any(|r| r.len() != width) {
        return None;
    }
    let head = rows.remove(0);
    let unique: std::collections::HashSet<_> = head.iter().map(|h| h.trim()).collect();
    if unique.len() < width || unique.contains("") {
        return None; // the first row does not name the columns
    }
    let object = |r: Vec<String>| {
        Value::Object(head.iter().map(|h| h.trim().to_owned()).zip(r.iter().map(|c| scalar(c.trim()))).collect())
    };
    Some(Value::Array(rows.into_iter().map(object).collect()))
}

/// CSV: `"` quotes a cell, `""` inside is one `"`. `None` if a quote is left open.
fn rows(text: &str, delimiter: char) -> Option<Vec<Vec<String>>> {
    let (mut rows, mut row, mut cell) = (Vec::new(), Vec::new(), String::new());
    let (mut quoted, mut chars) = (false, text.chars().peekable());
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if cell.is_empty() => quoted = true,
            c if quoted => cell.push(c),
            c if c == delimiter => row.push(std::mem::take(&mut cell)),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    row.push(cell);
    rows.push(row);
    (!quoted).then_some(rows)
}

fn ini(text: &str) -> Option<Value> {
    let (mut all, mut section, mut sections, mut values) = (Map::new(), None::<String>, 0, 0);
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections += 1;
            all.entry(name).or_insert_with(|| Value::Object(Map::new())).as_object()?;
            section = Some(name.to_owned());
            continue;
        }
        let (key, value) = line.split_once('=')?;
        let (key, value) = (key.trim().to_owned(), value.trim());
        let value =
            value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).map_or_else(|| scalar(value), |v| Value::String(v.into()));
        values += 1;
        match &section {
            Some(s) => all.get_mut(s)?.as_object_mut()?.insert(key, value),
            None => all.insert(key, value),
        };
    }
    // Without a section it could be anything with `=` in it.
    (sections > 0 && values > 0).then_some(Value::Object(all))
}

/// Attributes become `@name`, text beside other content `#text`, and elements
/// of the same name a list.
fn xml(text: &str) -> Option<Value> {
    use quick_xml::events::{BytesStart, Event};
    fn open(e: &BytesStart) -> Option<(String, Map<String, Value>, String)> {
        let mut map = Map::new();
        for a in e.attributes() {
            let a = a.ok()?;
            let value = quick_xml::escape::unescape(std::str::from_utf8(&a.value).ok()?).ok()?.into_owned();
            map.insert(format!("@{}", std::str::from_utf8(a.key.as_ref()).ok()?), scalar(&value));
        }
        Some((std::str::from_utf8(e.name().as_ref()).ok()?.to_owned(), map, String::new()))
    }
    fn close(stack: &mut [(String, Map<String, Value>, String)], (name, mut map, text): (String, Map<String, Value>, String)) {
        let text = text.trim();
        let value = match (map.is_empty(), text.is_empty()) {
            (true, true) => Value::Null,
            (true, false) => scalar(text),
            (false, empty) => {
                if !empty {
                    map.insert("#text".into(), scalar(text));
                }
                Value::Object(map)
            }
        };
        let parent = &mut stack.last_mut().expect("the root").1;
        match parent.get_mut(&name) {
            Some(Value::Array(list)) => list.push(value),
            Some(other) => *other = Value::Array(vec![other.take(), value]),
            None => drop(parent.insert(name, value)),
        }
    }
    let mut reader = quick_xml::Reader::from_str(text);
    let mut stack = vec![(String::new(), Map::new(), String::new())];
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => {
                stack.push(open(&e)?);
                if stack.len() > MAX_DEPTH {
                    return None;
                }
            }
            Event::Empty(e) => {
                let e = open(&e)?;
                close(&mut stack, e);
            }
            Event::End(_) if stack.len() > 1 => {
                let e = stack.pop()?;
                close(&mut stack, e);
            }
            Event::End(_) => return None,
            Event::Text(t) => stack.last_mut()?.2.push_str(std::str::from_utf8(&t).ok()?),
            Event::CData(t) => stack.last_mut()?.2.push_str(std::str::from_utf8(&t).ok()?),
            Event::GeneralRef(r) => {
                let r = format!("&{};", std::str::from_utf8(&r).ok()?);
                stack.last_mut()?.2.push_str(&quick_xml::escape::unescape(&r).ok()?);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let (_, root, text) = stack.pop()?;
    let html = root.keys().any(|k| k.eq_ignore_ascii_case("html"));
    (stack.is_empty() && root.len() == 1 && text.trim().is_empty() && !html).then_some(Value::Object(root))
}

/// The bytes of an entry as a file, and the extension for its name.
pub fn file(
    reps: &[(String, Vec<u8>)],
    text: Option<&str>,
    format: Option<FileFormat>,
) -> Result<(Vec<u8>, &'static str), String> {
    let html = || reps.iter().find(|(m, _)| m == "text/html").map(|(_, d)| decode(d));
    let image = reps.iter().find(|(m, _)| m.starts_with("image/"));
    let text = || text.map(str::to_owned).ok_or_else(|| "this entry has no text".to_owned());
    match (format, image) {
        (None, Some((mime, data))) => Ok((data.clone(), extension(mime))),
        (Some(FileFormat::Png), Some((mime, data))) if mime == "image/png" => Ok((data.clone(), "png")),
        (Some(FileFormat::Png), Some((_, data))) => {
            let image = crate::qr::decode_image(data)?;
            let mut out = std::io::Cursor::new(Vec::new());
            image.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
            Ok((out.into_inner(), "png"))
        }
        (Some(FileFormat::Png), None) => Err("this entry is not an image".into()),
        (Some(FileFormat::Html), _) => {
            html().map(|h| (h.into_bytes(), "html")).ok_or_else(|| "this entry has no formatting".into())
        }
        (Some(FileFormat::Md), _) => match html() {
            Some(h) => markdown(&h).map(|m| (m.into_bytes(), "md")),
            None => text().map(|t| (t.into_bytes(), "md")),
        },
        (None | Some(FileFormat::Txt), _) => text().map(|t| (t.into_bytes(), "txt")),
    }
}

pub fn extension(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/svg+xml" => "svg",
        "image/tiff" => "tiff",
        _ => "png",
    }
}

/// Files made for other programs, in memory and private: they are there until
/// the end of the session, a day, or until many newer ones were made.
pub struct Files {
    dir: PathBuf,
}

const KEEP: usize = 20;
const KEEP_FOR: Duration = Duration::from_secs(24 * 3600);

impl Files {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Write entry `id` to a file with this name; it replaces an older one.
    pub fn write(&self, id: i64, name: &str, data: &[u8]) -> std::io::Result<PathBuf> {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.dir)?;
        std::fs::set_permissions(&self.dir, std::fs::Permissions::from_mode(0o700))?;
        self.clean(KEEP - 1);
        let dir = self.dir.join(id.to_string());
        std::fs::create_dir_all(&dir)?;
        let (path, tmp) = (dir.join(name), dir.join(".tmp"));
        std::fs::write(&tmp, data).and_then(|()| std::fs::rename(&tmp, &path)).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })?;
        Ok(path)
    }

    pub fn remove(&self, ids: &[i64]) {
        for id in ids {
            let _ = std::fs::remove_dir_all(self.dir.join(id.to_string()));
        }
    }

    fn clean(&self, keep: usize) {
        let age = |p: &Path| p.metadata().and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok());
        let mut dirs: Vec<(Duration, PathBuf)> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| (age(&e.path()).unwrap_or_default(), e.path()))
            .collect();
        dirs.sort();
        for (i, (age, dir)) in dirs.iter().enumerate() {
            if i >= keep || *age > KEEP_FOR {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn value(text: &str) -> Option<Value> {
        json(text).map(|j| serde_json::from_str(&j).unwrap())
    }

    #[test]
    fn html_becomes_markdown() {
        let md = |h: &str| markdown(h).unwrap();
        assert_eq!(
            md(
                "<html><head><title>x</title><style>p{}</style></head><body><h2>Title</h2><p>Some <b>bold</b> <a href=\"https://kde.org/\">link</a></p><ul><li>one</li><li>two</li></ul></body></html>"
            ),
            "## Title\n\nSome **bold** [link](https://kde.org/)\n\n- one\n- two"
        );
        assert_eq!(md("<pre><code>a &lt; b\n  c</code></pre>"), "```\na < b\n  c\n```");
        let t = md("<table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>");
        assert!(t.starts_with("| A") && t.lines().count() == 3 && t.lines().nth(2).unwrap().contains("| 2"), "{t}");
        assert_eq!(md("<script>bad()</script>"), "");
        assert!(md(&("<div>".repeat(900) + "deep")).ends_with("deep"));
        assert!(markdown(&"<div>".repeat(50_000)).is_err());
        assert!(md(&("<p>x<br>".repeat(5000) + "<div><b>y</b></div>".repeat(5000).as_str())).ends_with("**y**"));
        assert_eq!(decode(b"\xFF\xFEh\0i\0"), "hi");
    }

    #[test]
    fn data_becomes_json() {
        assert_eq!(
            value("name;age;zip\nAnn;30;007\n\"B; \"\"b\"\"\";1.5;x\n"),
            Some(json!([{"name": "Ann", "age": 30, "zip": "007"}, {"name": "B; \"b\"", "age": 1.5, "zip": "x"}]))
        );
        assert_eq!(value("a\tb\r\n1\ttrue"), Some(json!([{"a": 1, "b": true}])));
        assert_eq!(
            value("[one]\nk = v\n; note\n[two]\nn=1\nq=\"2\""),
            Some(json!({"one": {"k": "v"}, "two": {"n": 1, "q": "2"}}))
        );
        assert_eq!(
            value("<?xml version=\"1.0\"?><r id=\"1\"><i>a &amp; b</i><i/><i x=\"y\">t</i><j><![CDATA[<c>]]></j></r>"),
            Some(json!({"r": {"@id": 1, "i": ["a & b", null, {"@x": "y", "#text": "t"}], "j": "<c>"}}))
        );
        assert_eq!(json("{\"b\":1,\"a\":[1]}").unwrap(), "{\n  \"b\": 1,\n  \"a\": [\n    1\n  ]\n}", "in the same order");
        for text in [
            "",
            "hello",
            "Dear Ann,\nhow are you?",
            "a,b",
            "a,b\n1",
            "x = 1",
            "<html><p>x</p></html>",
            "<a><b></a>",
            "<a/><b/>",
            "a,a\n1,2",
            "{bad",
            "[x]",
            "a,\"b\n1,2",
        ] {
            assert_eq!(value(text), None, "{text:?}");
        }
        assert_eq!(value(&"<a>".repeat(5000)), None);
        assert_eq!(value(&("<a>".repeat(5000) + &"</a>".repeat(5000))), None);
    }

    #[test]
    fn files_are_private_and_few() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let f = Files::new(d.path().join("f"));
        let path = f.write(1, "a.txt", b"x").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"x");
        assert_eq!(d.path().join("f").metadata().unwrap().permissions().mode() & 0o777, 0o700);
        for id in 2..40 {
            f.write(id, "a.txt", b"x").unwrap();
        }
        assert_eq!(std::fs::read_dir(d.path().join("f")).unwrap().count(), KEEP);
        f.remove(&[39, 1000]);
        assert_eq!(std::fs::read_dir(d.path().join("f")).unwrap().count(), KEEP - 1);
    }
}
