//! The text of an HTML fragment, for entries copied without a text format.

/// Elements that start on a new line.
const BLOCKS: [&str; 24] = [
    "address", "article", "aside", "blockquote", "br", "dd", "div", "dl", "dt", "footer", "h1", "h2", "h3", "h4", "h5", "h6",
    "header", "hr", "li", "ol", "p", "section", "tr", "ul",
];

/// Whitespace is collapsed as a browser does (except in `<pre>`), blocks go
/// on their own lines, table cells are separated by tabs.
pub fn to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut pre = 0usize;
    let mut rest = html;
    while !rest.is_empty() {
        let at = rest.find('<').unwrap_or(rest.len());
        push_text(&mut out, &rest[..at], pre > 0);
        rest = &rest[at..];
        if rest.is_empty() {
            break;
        }
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map_or("", |e| &rest[e + 3..]);
            continue;
        }
        // A "<" that starts no tag is text.
        if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?')) {
            out.push('<');
            rest = &rest[1..];
            continue;
        }
        let end = tag_end(rest);
        let tag = &rest[1..end];
        rest = rest.get(end + 1..).unwrap_or("");
        let closing = tag.starts_with('/');
        let name: String =
            tag.trim_start_matches('/').chars().take_while(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
        match name.as_str() {
            "script" | "style" | "title" if !closing => {
                let close = format!("</{name}");
                rest = find_ignore_case(rest, &close).map_or("", |e| &rest[e..]);
            }
            "br" => out.push('\n'),
            "td" | "th" if !closing && !out.is_empty() && !out.ends_with('\n') => {
                trim_spaces(&mut out);
                out.push('\t');
            }
            "pre" => {
                pre = if closing { pre.saturating_sub(1) } else { pre + 1 };
                new_line(&mut out);
            }
            n if BLOCKS.contains(&n) => new_line(&mut out),
            _ => {}
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// The `>` that ends the tag at the start of `s`, skipping quoted values.
fn tag_end(s: &str) -> usize {
    let mut quote = None;
    let mut last = ' ';
    for (i, c) in s.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if matches!(c, '"' | '\'') && last == '=' => quote = Some(c),
            None if c == '>' => return i,
            None => {}
        }
        if !c.is_whitespace() {
            last = c;
        }
    }
    s.len()
}

fn find_ignore_case(s: &str, what: &str) -> Option<usize> {
    s.as_bytes().windows(what.len()).position(|w| w.eq_ignore_ascii_case(what.as_bytes()))
}

fn trim_spaces(out: &mut String) {
    out.truncate(out.trim_end_matches(' ').len());
}

fn new_line(out: &mut String) {
    trim_spaces(out);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn push_text(out: &mut String, mut text: &str, pre: bool) {
    while let Some(c) = text.chars().next() {
        if c == '&'
            && let Some((decoded, len)) = entity(text) {
                out.push(decoded);
                text = &text[len..];
                continue;
            }
        if !pre && c.is_ascii_whitespace() {
            if !out.is_empty() && !out.ends_with([' ', '\n', '\t']) {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
        text = &text[c.len_utf8()..];
    }
}

/// The character reference at the start of `s`, and its length.
fn entity(s: &str) -> Option<(char, usize)> {
    let end = s.bytes().take(12).position(|b| b == b';')?;
    let name = &s[1..end];
    let c = if let Some(n) = name.strip_prefix('#') {
        let code = match n.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => n.parse(),
        };
        char::from_u32(code.ok()?).filter(|c| *c != '\0')?
    } else {
        match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            "nbsp" => ' ',
            "ndash" => '–',
            "mdash" => '—',
            "hellip" => '…',
            "lsquo" => '‘',
            "rsquo" => '’',
            "ldquo" => '“',
            "rdquo" => '”',
            "bull" => '•',
            "middot" => '·',
            "copy" => '©',
            "reg" => '®',
            "trade" => '™',
            "euro" => '€',
            "deg" => '°',
            "times" => '×',
            _ => return None,
        }
    };
    Some((if c == '\u{a0}' { ' ' } else { c }, end + 1))
}

#[cfg(test)]
mod tests {
    use super::to_text;

    #[test]
    fn text_of_html() {
        for (html, text) in [
            ("<p>Some <b>bold</b> text</p>", "Some bold text"),
            ("<html>\n<body>\n<!--StartFragment--><h1>A</h1>\n  <p>b\n  c</p><p>d<br>e</p>\n</body></html>", "A\nb c\nd\ne"),
            ("<ul><li>one</li><li>two</li></ul>", "one\ntwo"),
            ("<table><tr><td>1</td> <td>2</td></tr><tr><td>3</td><td>4</td></tr></table>", "1\t2\n3\t4"),
            ("a &lt;b&gt; &amp;amp; &#8364;&#x41; &nope; & c", "a <b> &amp; €A &nope; & c"),
            ("<style>p > a { x }</style><SCRIPT>if (a<b) {}</Script>x", "x"),
            ("<a title=\"1 > 0\" href='x'>link</a> 1 < 2", "link 1 < 2"),
            ("<pre>a\n  b</pre>c", "a\n  b\nc"),
            ("it's <i>é</i>ü<", "it's éü<"),
            ("<p>it's</p", "it's"),
            ("<!-- open", ""),
            ("&#0;&#xD800;&é;", "&#0;&#xD800;&é;"),
        ] {
            assert_eq!(to_text(html), text, "{html}");
        }
    }
}
