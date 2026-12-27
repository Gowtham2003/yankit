//! Text helpers behind `yankit.json`, `yankit.url` and `e:looks_like`.

pub fn json_error(text: &str) -> Option<String> {
    serde_json::from_str::<serde::de::IgnoredAny>(text).err().map(|e| e.to_string())
}

/// Re-indent valid JSON with two spaces, leaving every token as written.
pub fn json_pretty(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth = 0usize;
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                out.push(c);
                while let Some(c) = chars.next() {
                    out.push(c);
                    match c {
                        '\\' => out.extend(chars.next()),
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '{' | '[' => {
                out.push(c);
                while chars.next_if(|c| c.is_ascii_whitespace()).is_some() {}
                match chars.next_if(|&n| n == '}' || n == ']') {
                    Some(close) => out.push(close), // {} and [] stay on one line
                    None => {
                        depth += 1;
                        newline(&mut out, depth);
                    }
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c if c.is_ascii_whitespace() => {}
            c => out.push(c),
        }
    }
    out
}

pub struct Url<'a> {
    pub scheme: &'a str,
    pub host: &'a str,
    pub port: Option<u16>,
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
}

/// Split `scheme://[user@]host[:port][/path][?query][#fragment]`.
pub fn parse_url(u: &str) -> Option<Url<'_>> {
    let u = u.trim();
    let (scheme, rest) = u.split_once("://")?;
    let scheme_ok = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !scheme_ok || u.contains(char::is_whitespace) {
        return None;
    }
    let (rest, fragment) = rest.split_once('#').map_or((rest, None), |(r, f)| (r, Some(f)));
    let (rest, query) = rest.split_once('?').map_or((rest, None), |(r, q)| (r, Some(q)));
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) if !p.contains(']') => (h, if p.is_empty() { None } else { Some(p.parse().ok()?) }),
        _ => (host_port, None),
    };
    Some(Url { scheme, host, port, path, query, fragment })
}

pub fn is_url(t: &str) -> bool {
    parse_url(t).is_some_and(|u| !u.host.is_empty())
}

pub fn is_web_url(t: &str) -> bool {
    parse_url(t).is_some_and(|u| {
        !u.host.is_empty() && (u.scheme.eq_ignore_ascii_case("http") || u.scheme.eq_ignore_ascii_case("https"))
    })
}

pub fn is_email(t: &str) -> bool {
    let Some((user, host)) = t.split_once('@') else { return false };
    !user.is_empty()
        && !t.contains(|c: char| c.is_whitespace() || matches!(c, '/' | ':' | ',' | '<' | '>'))
        && !host.contains('@')
        && host.split('.').count() >= 2
        && host.split('.').all(|p| !p.is_empty())
}

pub fn is_path(t: &str) -> bool {
    !t.contains('\n') && !t.starts_with("//") && t.len() > 1 && (t.starts_with('/') || t.starts_with("~/"))
}

/// Remove query parameters that only track the visitor. Anything that is not
/// an http(s) URL with such parameters is returned unchanged.
pub fn strip_tracking(url: &str) -> String {
    const PARAMS: [&str; 13] = [
        "fbclid", "gclid", "dclid", "gbraid", "wbraid", "msclkid", "yclid", "twclid", "ttclid", "igshid", "igsh", "mc_cid",
        "mc_eid",
    ];
    let Some(u) = parse_url(url) else { return url.to_owned() };
    let web = u.scheme.eq_ignore_ascii_case("http") || u.scheme.eq_ignore_ascii_case("https");
    let (true, Some(query)) = (web, u.query) else { return url.to_owned() };
    // `si` tracks shares on these sites and may mean something elsewhere.
    let host = u.host.to_ascii_lowercase();
    let share_id = ["youtube.com", "youtu.be", "spotify.com"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}")));
    let kept: Vec<&str> = query
        .split('&')
        .filter(|p| {
            let key = p.split('=').next().unwrap_or(p).to_ascii_lowercase();
            !(key.starts_with("utm_") || PARAMS.contains(&key.as_str()) || (share_id && key == "si"))
        })
        .collect();
    let new = kept.join("&");
    if new == query {
        return url.to_owned();
    }
    // The first `?` starts the query: a fragment was split off before it.
    let (before, rest) = url.split_once('?').expect("has a query");
    let after = &rest[query.len()..];
    if new.is_empty() { format!("{before}{after}") } else { format!("{before}?{new}{after}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracking() {
        let s = strip_tracking;
        assert_eq!(s("https://a.org/x?utm_source=n&id=5&fbclid=z#top"), "https://a.org/x?id=5#top");
        assert_eq!(s("https://a.org/x?utm_source=n#top"), "https://a.org/x#top");
        assert_eq!(s("https://youtu.be/abc?si=xyz&t=10"), "https://youtu.be/abc?t=10");
        assert_eq!(s("https://a.org/?si=keep"), "https://a.org/?si=keep");
        assert_eq!(s("https://notyoutube.com/?si=keep"), "https://notyoutube.com/?si=keep");
        assert_eq!(s("https://a.org/#/route?utm_source=n"), "https://a.org/#/route?utm_source=n");
        assert_eq!(s("just ?utm_source=text"), "just ?utm_source=text");
    }

    #[test]
    fn pretty_keeps_tokens() {
        let p = json_pretty(r#"{"b":1.50,"a":[1, {} ,[ ]],"s":"x{,:\"}"}"#);
        assert_eq!(p, "{\n  \"b\": 1.50,\n  \"a\": [\n    1,\n    {},\n    []\n  ],\n  \"s\": \"x{,:\\\"}\"\n}");
    }

    #[test]
    fn urls_and_friends() {
        let u = parse_url("https://me:pw@Example.org:8080/a/b?q=1#f").unwrap();
        assert_eq!((u.host, u.port, u.path, u.query, u.fragment), ("Example.org", Some(8080), "/a/b", Some("q=1"), Some("f")));
        assert_eq!(parse_url("http://[::1]/x").unwrap().host, "[::1]");
        assert!(!is_url("https://") && !is_url("a b://c") && is_url("https://kde.org"));
        assert!(is_email("me@kde.org") && !is_email("me@localhost") && !is_email("mailto:me@kde.org"));
        assert!(is_path("/etc/fstab") && is_path("~/x") && !is_path("// comment") && !is_path("/"));
    }
}
