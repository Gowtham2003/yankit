//! Texts with fields that are filled in when they are used (docs/FUTURE.md
//! §13). Only entries with the tag `template` are templates.

use std::collections::BTreeMap;
use std::fmt::Write;

use chrono::{DateTime, Local};
use qlip_proto::{TemplateAsk, TemplateFields, TemplatePart};

pub const TAG: &str = "template";

/// What the fields are filled with.
pub struct Context {
    pub now: DateTime<Local>,
    /// The text on the clipboard, or why there is none.
    pub clipboard: Result<String, String>,
}

enum Part<'a> {
    Text(&'a str),
    /// Filled already.
    Time(String),
    /// As written.
    Clipboard(&'a str),
    Ask { name: &'a str, default: &'a str },
}

/// Anything that is not a field, also a date format that is wrong, is text.
fn parse<'a>(text: &'a str, now: &DateTime<Local>) -> Vec<Part<'a>> {
    let mut parts = Vec::new();
    let (mut from, mut at) = (0, 0); // start of the text so far; where to look
    while let Some(open) = text[at..].find("{{").map(|i| at + i) {
        let Some(close) = text[open + 2..].find("}}").map(|i| open + 2 + i) else { break };
        let end = close + 2;
        match field(&text[open..end], &text[open + 2..close], now) {
            Some(f) => {
                if from < open {
                    parts.push(Part::Text(&text[from..open]));
                }
                parts.push(f);
                (from, at) = (end, end);
            }
            None => at = open + 1, // the real one may start later: "{{{date}}"
        }
    }
    if from < text.len() {
        parts.push(Part::Text(&text[from..]));
    }
    parts
}

fn field<'a>(raw: &'a str, inner: &'a str, now: &DateTime<Local>) -> Option<Part<'a>> {
    if inner.contains(['{', '\n']) {
        return None;
    }
    let (name, arg) = match inner.split_once(':') {
        Some((n, a)) => (n.trim(), Some(a)),
        None => (inner.trim(), None),
    };
    match (name, arg) {
        ("date", f) => Some(Part::Time(time(now, f.unwrap_or("%Y-%m-%d"))?)),
        ("time", f) => Some(Part::Time(time(now, f.unwrap_or("%H:%M"))?)),
        ("clipboard", None) => Some(Part::Clipboard(raw)),
        ("ask", Some(a)) => {
            let (name, default) = a.split_once('=').unwrap_or((a, ""));
            Some(Part::Ask { name: name.trim(), default }).filter(|_| !name.trim().is_empty())
        }
        _ => None,
    }
}

/// `None` if the format is wrong.
fn time(now: &DateTime<Local>, format: &str) -> Option<String> {
    let mut out = String::new();
    write!(out, "{}", now.format(format)).ok()?;
    Some(out).filter(|o| !o.trim().is_empty())
}

/// The questions, each once, with the first default given for it.
fn asks(parts: &[Part]) -> Vec<TemplateAsk> {
    let mut asks: Vec<TemplateAsk> = Vec::new();
    for p in parts {
        let Part::Ask { name, default } = p else { continue };
        match asks.iter_mut().find(|a| a.name == *name) {
            Some(a) if a.default.is_empty() => a.default = (*default).to_owned(),
            Some(_) => {}
            None => asks.push(TemplateAsk { name: (*name).to_owned(), default: (*default).to_owned() }),
        }
    }
    asks
}

/// For the preview: filled where nothing has to be asked.
pub fn fields(text: &str, cx: &Context) -> TemplateFields {
    let parts = parse(text, &cx.now);
    let asks = asks(&parts);
    let mut problem = None;
    let parts = parts
        .into_iter()
        .map(|p| match p {
            Part::Text(t) => TemplatePart { text: t.to_owned(), ..Default::default() },
            Part::Time(t) => TemplatePart { text: t, filled: true, ask: None },
            Part::Clipboard(raw) => match &cx.clipboard {
                Ok(t) => TemplatePart { text: t.clone(), filled: true, ask: None },
                Err(e) => {
                    problem = Some(e.clone());
                    TemplatePart { text: raw.to_owned(), ..Default::default() }
                }
            },
            Part::Ask { name, .. } => TemplatePart { text: String::new(), filled: true, ask: Some(name.to_owned()) },
        })
        .collect();
    TemplateFields { parts, asks, problem }
}

/// Fill in everything, in one pass: a `{{…}}` in an answer or on the
/// clipboard stays as it is.
pub fn fill(text: &str, cx: &Context, values: &BTreeMap<String, String>) -> Result<String, String> {
    let parts = parse(text, &cx.now);
    let asks = asks(&parts);
    if let Some(v) = values.keys().find(|v| asks.iter().all(|a| a.name != **v)) {
        let names: Vec<_> = asks.iter().map(|a| format!("{:?}", a.name)).collect();
        return Err(match names.is_empty() {
            true => format!("this template does not ask for {v:?}, or for anything else"),
            false => format!("this template does not ask for {v:?}, but for {}", names.join(", ")),
        });
    }
    let missing: Vec<_> =
        asks.iter().filter(|a| a.default.is_empty() && !values.contains_key(&a.name)).map(|a| format!("{:?}", a.name)).collect();
    if !missing.is_empty() {
        return Err(format!("no value for {}", missing.join(", ")));
    }
    let mut out = String::with_capacity(text.len());
    for p in parts {
        match p {
            Part::Text(t) => out.push_str(t),
            Part::Time(t) => out.push_str(&t),
            Part::Clipboard(_) => out.push_str(cx.clipboard.as_ref().map_err(String::clone)?),
            Part::Ask { name, .. } => {
                let default = || asks.iter().find(|a| a.name == name).map_or("", |a| &a.default);
                out.push_str(values.get(name).map_or_else(default, String::as_str));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn cx() -> Context {
        let now = Local.with_ymd_and_hms(2026, 3, 5, 9, 7, 0).unwrap();
        Context { now, clipboard: Ok("{{date}} clip".into()) }
    }

    fn filled(text: &str, values: &[(&str, &str)]) -> Result<String, String> {
        fill(text, &cx(), &values.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
    }

    #[test]
    fn fills_fields() {
        assert_eq!(filled("{{date}} {{ time }}", &[]).unwrap(), "2026-03-05 09:07");
        assert_eq!(filled("{{date:%d.%m.%Y %H:%M}}|{{date:%A}}", &[]).unwrap(), "05.03.2026 09:07|Thursday");
        assert_eq!(filled("Hi {{ask:Name}}, {{ask: Name }}!", &[("Name", "Ada")]).unwrap(), "Hi Ada, Ada!");
        assert_eq!(filled("{{ask:Name}} {{ask:Name=you}}", &[]).unwrap(), "you you");
        assert_eq!(filled("{{ask:Name=you}}", &[("Name", "")]).unwrap(), "", "empty on purpose");
        // One pass only.
        assert_eq!(filled("{{clipboard}}/{{ask:a}}", &[("a", "{{time}}")]).unwrap(), "{{date}} clip/{{time}}");
    }

    #[test]
    fn everything_else_stays() {
        for t in ["", "{{", "}}", "{{date", "{{ user.name }}", "{{#if}}", "{{ask}}", "{{ask: }}", "{{ask:=x}}", "{{clipboard:x}}",
            "{{date:%Q}}", "{{date:%}}", "{{date:}}", "{{da\nte}}", "{{}}", "a {b} c", "{{Date}}"]
        {
            assert_eq!(filled(t, &[]).unwrap(), t);
        }
        assert_eq!(filled("{{{date}}} {{ x {{time}} é", &[]).unwrap(), "{2026-03-05} {{ x 09:07 é");
    }

    #[test]
    fn says_what_is_wrong() {
        assert_eq!(filled("{{ask:a}}{{ask:b}}{{ask:c=1}}", &[]).unwrap_err(), "no value for \"a\", \"b\"");
        assert!(filled("{{ask:Name}}", &[("name", "x")]).unwrap_err().ends_with("but for \"Name\""));
        assert!(filled("{{date}}", &[("x", "x")]).is_err());
        let none = Context { clipboard: Err("nothing".into()), ..cx() };
        assert_eq!(fill("{{clipboard}}", &none, &BTreeMap::new()).unwrap_err(), "nothing");
        assert_eq!(fill("{{time}}", &none, &BTreeMap::new()).unwrap(), "09:07", "not needed");
        let f = fields("x {{clipboard}}", &none);
        assert_eq!((f.problem.as_deref(), &*f.parts[1].text), (Some("nothing"), "{{clipboard}}"));
    }

    #[test]
    fn fields_for_the_preview() {
        let f = fields("Hi {{ask:Name}} on {{date}}{{ask:Name=Ada}}", &cx());
        assert_eq!(f.asks, [TemplateAsk { name: "Name".into(), default: "Ada".into() }]);
        let parts: Vec<_> = f.parts.iter().map(|p| (p.text.as_str(), p.filled, p.ask.as_deref())).collect();
        assert_eq!(parts, [("Hi ", false, None), ("", true, Some("Name")), (" on ", false, None), ("2026-03-05", true, None), ("", true, Some("Name"))]);
    }
}
