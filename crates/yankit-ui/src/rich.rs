//! Copied HTML, reduced to what is safe and readable in the preview.
//!
//! Qt loads the images of rich text by itself, from the web or from disk. So
//! nothing that can hold an address is kept: a short list of tags, table
//! spans, and styles that are written anew from a few understood values.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// Laying out more takes too long: 2 MiB is half a second.
pub const MAX_HTML: usize = 256 * 1024;

const TAGS: &[&str] = &[
    "b", "blockquote", "br", "caption", "center", "cite", "code", "dd", "del", "div", "dl", "dt", "em", "h1", "h2", "h3", "h4",
    "h5", "h6", "hr", "i", "ins", "kbd", "li", "mark", "ol", "p", "pre", "s", "samp", "small", "span", "strike", "strong", "sub",
    "sup", "table", "tbody", "td", "tfoot", "th", "thead", "tr", "tt", "u", "ul", "var",
];
/// Tags that do not make it worth showing.
const PLAIN: &[&str] = &["br", "div", "p", "span"];
const STYLED: &[&str] = &["b", "code", "div", "em", "h1", "h2", "h3", "h4", "h5", "h6", "i", "li", "p", "pre", "span", "strong", "td", "th", "u"];
/// WCAG AA for normal text.
const CONTRAST: f64 = 4.5;

type Rgb = [u8; 3];

/// Browsers hand out UTF-8; some X11 programs UTF-16 with a byte order mark.
pub fn decode(data: &[u8]) -> String {
    let utf16 = |f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&data[2..].chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>());
    match data {
        [0xff, 0xfe, ..] => utf16(u16::from_le_bytes),
        [0xfe, 0xff, ..] => utf16(u16::from_be_bytes),
        _ => String::from_utf8_lossy(data).into_owned(),
    }
}

/// `html` for Qt's rich text on a card of color `card` ("#rrggbb"), or `None`
/// if it has no formatting to show.
pub fn clean(html: &str, card: &str) -> Option<String> {
    let card = parse_color(card)?;
    let mut b = ammonia::Builder::empty();
    b.tags(TAGS.iter().copied().collect())
        .clean_content_tags(HashSet::from(["head", "script", "style", "title", "template", "noscript"]))
        .tag_attributes(attributes())
        // Lines, or a table is hard to read. Its own borders are not kept.
        .set_tag_attribute_values(HashMap::from([(
            "table",
            HashMap::from([("border", "1"), ("cellspacing", "0"), ("cellpadding", "4")]),
        )]))
        .attribute_filter(move |_, name, value| match name {
            "style" => style(value, card).map(Cow::Owned),
            "colspan" | "rowspan" | "start" => value.trim().parse::<u16>().ok().filter(|n| *n <= 1000).map(|n| Cow::Owned(n.to_string())),
            _ => Some(Cow::Borrowed(value)),
        });
    let out = b.clean(html).to_string();
    let shown = out.contains(" style=\"")
        || out.split('<').skip(1).any(|t| {
            let name = t.split(['>', ' ', '/']).next().unwrap_or_default();
            !name.is_empty() && !PLAIN.contains(&name)
        });
    (shown && out.len() <= 2 * MAX_HTML).then_some(out)
}

fn attributes() -> HashMap<&'static str, HashSet<&'static str>> {
    let mut a: HashMap<_, HashSet<_>> = STYLED.iter().map(|t| (*t, HashSet::from(["style"]))).collect();
    for t in ["td", "th"] {
        a.entry(t).or_default().extend(["colspan", "rowspan"]);
    }
    a.insert("ol", HashSet::from(["start"]));
    a
}

/// The declarations we know, written anew; nothing of the original text.
fn style(css: &str, card: Rgb) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    for (name, value) in css.split(';').filter_map(|d| d.split_once(':')) {
        let value = value.trim().trim_end_matches("!important").trim().to_ascii_lowercase();
        match name.trim().to_ascii_lowercase().as_str() {
            // The background goes, so a color only stays if it can be read.
            "color" => {
                if let Some(c) = parse_color(&value).filter(|c| contrast(*c, card) >= CONTRAST) {
                    out.push(format!("color:#{:02x}{:02x}{:02x}", c[0], c[1], c[2]));
                }
            }
            "font-weight" => match (value.as_str(), value.parse::<u32>()) {
                ("bold" | "bolder", _) | (_, Ok(600..)) => out.push("font-weight:bold".into()),
                // Google Docs wraps everything in a <b> that is not bold.
                ("normal", _) | (_, Ok(_)) => out.push("font-weight:normal".into()),
                _ => {}
            },
            "font-style" if value == "italic" || value == "oblique" => out.push("font-style:italic".into()),
            "text-decoration" | "text-decoration-line" => {
                for line in ["underline", "line-through"] {
                    if value.contains(line) {
                        out.push(format!("text-decoration:{line}"));
                    }
                }
            }
            "font-family" if value.contains("mono") || value.contains("courier") || value.contains("consolas") => {
                out.push("font-family:monospace".into());
            }
            // Code editors copy lines with their indentation.
            "white-space" if value.starts_with("pre") => out.push("white-space:pre-wrap".into()),
            _ => {}
        }
    }
    // "normal" says nothing on its own.
    let useful = out.iter().any(|d| d != "font-weight:normal") || !out.is_empty() && css.len() < 200;
    useful.then(|| out.join(";"))
}

/// `#rgb`, `#rrggbb`, `rgb(…)` and opaque `rgba(…)`.
fn parse_color(v: &str) -> Option<Rgb> {
    let v = v.trim();
    if let Some(hex) = v.strip_prefix('#') {
        if !hex.is_ascii() {
            return None;
        }
        let n = |s: &str| u8::from_str_radix(s, 16).ok();
        return match hex.len() {
            3 => Some([n(&hex[..1])? * 17, n(&hex[1..2])? * 17, n(&hex[2..])? * 17]),
            6 => Some([n(&hex[..2])?, n(&hex[2..4])?, n(&hex[4..])?]),
            _ => None,
        };
    }
    let inner = v.strip_prefix("rgba(").or_else(|| v.strip_prefix("rgb("))?.strip_suffix(')')?;
    let mut parts = inner.split([',', ' ', '/']).filter(|p| !p.is_empty());
    let mut channel = || parts.next()?.parse::<f64>().ok().map(|c| c.clamp(0.0, 255.0) as u8);
    let rgb = [channel()?, channel()?, channel()?];
    let alpha = parts.next().map_or(Some(1.0), |a| a.parse::<f64>().ok())?;
    (alpha > 0.9).then_some(rgb)
}

/// The WCAG contrast ratio, 1 to 21.
fn contrast(a: Rgb, b: Rgb) -> f64 {
    let luminance = |c: Rgb| {
        let [r, g, b] = c.map(|v| {
            let v = v as f64 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: &str = "#141618";

    fn dark(html: &str) -> String {
        clean(html, DARK).unwrap_or_default()
    }

    #[test]
    fn keeps_structure() {
        let t = dark("<meta charset=utf-8><h1 class=x>T</h1><table border=0 width=9><tr><td colspan=2 bgcolor=red>a</td></tr></table>");
        assert!(t.starts_with("<h1>T</h1><table") && t.contains("border=\"1\"") && t.contains("<td colspan=\"2\">a</td>"), "{t}");
        assert_eq!(dark("<ul><li>a <a href='https://x.test/?id=1'>link</a></li></ul>"), "<ul><li>a link</li></ul>");
        assert_eq!(clean("<div><p>just <span style='font-size:9px'>text</span></p></div>", DARK), None);
        assert_eq!(clean("plain", DARK), None);
    }

    #[test]
    fn keeps_readable_styles_only() {
        assert_eq!(dark("<span style='color: rgb(0,0,0); font-weight:700; background:#fff'>x</span>"), "<span style=\"font-weight:bold\">x</span>");
        assert_eq!(dark("<span style='COLOR:#9CDCFE !important'>x</span>"), "<span style=\"color:#9cdcfe\">x</span>");
        assert_eq!(clean("<span style='color:#9cdcfe'>x</span>", "#ffffff"), None, "unreadable on white");
        assert_eq!(dark("<b style='font-weight:normal'>x</b>"), "<b style=\"font-weight:normal\">x</b>");
        assert_eq!(dark("<div style='white-space: pre'>  x</div>"), "<div style=\"white-space:pre-wrap\">  x</div>");
        for bad in ["#12", "#ééé", "rgb(1,2)", "rgba(0,0,0,0.2)", "red", "url(x)", "#12345g"] {
            assert_eq!(parse_color(bad), None, "{bad}");
        }
        assert!((contrast([0; 3], [255; 3]) - 21.0).abs() < 0.01);
    }

    /// Nothing that could make Qt load something may survive.
    #[test]
    fn no_addresses_survive() {
        for hostile in HOSTILE {
            let out = dark(&format!("<b>x</b>{hostile}")).to_lowercase();
            assert!(out.contains("<b>x</b>"), "{out}");
            for bad in ["<img", "url", "src", "http", "file:", "data:", "href", "background", "<style", "<link", "<svg", "<object", "@import", "content:"] {
                assert!(!out.contains(bad), "{hostile} -> {out}");
            }
        }
    }

    const HOSTILE: &[&str] = &[
        "<img src=http://h.test/1>",
        "<img srcset='http://h.test/2 2x'><picture><source srcset=http://h.test/3></picture>",
        "<IMG SRC=file:///etc/passwd>",
        "<img src=data:image/png;base64,AAAA>",
        "<p style='background-image:url(http://h.test/4)'>a</p>",
        "<p style='color:url(http://h.test/5);white-space:pre;x:url(http://h.test/5)'>a</p>",
        "<p style='font-family:mono url(http://h.test/6)'>a</p>",
        "<ul style='list-style-image:url(http://h.test/7)'><li>a</ul>",
        "<style>@import 'http://h.test/8'; b{background:url(http://h.test/9)}</style>",
        "<link rel=stylesheet href=http://h.test/10>",
        "<table background=http://h.test/11><tr><td background=http://h.test/12>a</table>",
        "<svg><image href=http://h.test/13 /><style>b{}</style></svg>",
        "<object data=http://h.test/14></object><embed src=http://h.test/15><iframe src=http://h.test/16></iframe>",
        "<body background=http://h.test/17>",
        "<math><mtext><table><mglyph><style><img src=http://h.test/18></style></mglyph></table></mtext></math>",
        "<p style=\"color:#fff&quot;><img src=http://h.test/19>\">a</p>",
        "<blockquote cite=http://h.test/20>a</blockquote><video poster=http://h.test/21></video>",
        "<!--><img src=http://h.test/22>-->",
        "<noscript><p title='</noscript><img src=http://h.test/23>'></noscript>",
    ];

    #[test]
    fn decodes_utf16() {
        assert_eq!(decode(b"\xff\xfe<\0b\0>\0"), "<b>");
        assert_eq!(decode("é".as_bytes()), "é");
    }
}
