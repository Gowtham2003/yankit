//! Regex search: a scan over the search text, newest entries first.

use std::time::{Duration, Instant};

use yankit_proto::Snippet;
use regex::{Regex, RegexBuilder};

use crate::Error;

const MAX_PATTERN: usize = 1000;
const MAX_COMPILED: usize = 1 << 20;
/// The scan holds the database, so it must not take long.
pub const TIME_LIMIT: Duration = Duration::from_millis(300);
/// As long as an entry's preview.
const SNIPPET: usize = 200;
/// A match further in than this may be cut off in a row...
const VISIBLE: usize = 60;
/// ...so the snippet starts this many characters before it.
const LEAD: usize = 20;

/// Ignores case; `^` and `$` match at every line.
pub fn compile(pattern: &str) -> Result<Regex, Error> {
    if pattern.chars().count() > MAX_PATTERN {
        return Err(Error::Pattern(format!("the pattern is longer than {MAX_PATTERN} characters")));
    }
    RegexBuilder::new(pattern).case_insensitive(true).multi_line(true).size_limit(MAX_COMPILED).build().map_err(|e| {
        Error::Pattern(match &e {
            regex::Error::CompiledTooBig(_) => "the pattern is too complex".into(),
            // The last line has the reason; those above draw the position.
            e => e.to_string().lines().last().unwrap_or_default().trim_start_matches("error: ").to_owned(),
        })
    })
}

pub struct Deadline(Instant);

impl Deadline {
    pub fn new(limit: Duration) -> Self {
        Self(Instant::now() + limit)
    }
    pub fn is_over(&self) -> bool {
        Instant::now() >= self.0
    }
}

/// One line of `text` with its matches; from the start if the first match is
/// near it. `None` if nothing visible matches.
pub fn snippet(re: &Regex, text: &str) -> Option<Snippet> {
    snippet_after(re, text, |text, first| match text[..first].char_indices().rev().nth(VISIBLE) {
        None => 0,
        Some(_) => lead(text, first),
    })
}

/// The same for the text in an image. Its lines are apart from each other, so
/// it starts at the one that matches.
pub fn image_snippet(re: &Regex, text: &str) -> Option<Snippet> {
    snippet_after(re, text, |text, first| text[..first].rfind('\n').map_or(0, |i| i + 1).max(lead(text, first)))
}

/// A few characters before `first`.
fn lead(text: &str, first: usize) -> usize {
    text[..first].char_indices().rev().nth(LEAD - 1).map_or(0, |(i, _)| i)
}

fn snippet_after(re: &Regex, text: &str, start: impl Fn(&str, usize) -> usize) -> Option<Snippet> {
    let mut matches = re.find_iter(text).filter(|m| !m.as_str().trim().is_empty()).peekable();
    let first = matches.peek()?.start();
    let before = start(text, first);
    let mut out = if before == 0 { String::new() } else { "…".to_owned() };
    let mut chars = out.chars().count() as u32;
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    let mut space = true; // drop leading white space
    for (i, c) in text[before..].char_indices().map(|(i, c)| (i + before, c)) {
        if chars as usize >= SNIPPET - 1 {
            out.push('…');
            break;
        }
        if c.is_whitespace() && space {
            continue;
        }
        space = c.is_whitespace();
        while matches.next_if(|m| m.end() <= i).is_some() {}
        if matches.peek().is_some_and(|m| m.start() <= i) {
            match ranges.last_mut() {
                Some((start, len)) if *start + *len == chars => *len += 1,
                _ => ranges.push((chars, 1)),
            }
        }
        out.push(if space { ' ' } else { c });
        chars += 1;
    }
    Some(Snippet { text: out.trim_end().to_owned(), ranges })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(pattern: &str, text: &str) -> Option<String> {
        let s = snippet(&compile(pattern).unwrap(), text)?;
        let chars: Vec<char> = s.text.chars().collect();
        let mut out = String::new();
        for (i, c) in chars.iter().enumerate() {
            let i = i as u32;
            out.extend(s.ranges.iter().any(|r| r.0 == i).then_some('['));
            out.push(*c);
            out.extend(s.ranges.iter().any(|r| r.0 + r.1 == i + 1).then_some(']'));
        }
        Some(out)
    }

    #[test]
    fn snippets_show_the_match() {
        assert_eq!(marked("b+", "a  bb\n\tc b").unwrap(), "a [bb] c [b]");
        assert_eq!(marked("é.", "Été ÉÉ").unwrap(), "[Ét][é ][ÉÉ]".replace("][", ""));
        assert_eq!(marked("^two$", "one\ntwo\nthree").unwrap(), "one [two] three");
        assert_eq!(marked("x*", "abc"), None, "empty matches");
        let far = marked("needle", &format!("{}needle{}", "é ".repeat(5000), " y".repeat(500))).unwrap();
        assert!(far.starts_with("…é é") && far.contains(" [needle] y") && far.ends_with('…'), "{far}");
        assert!(far.chars().count() <= SNIPPET + 2);
    }

    #[test]
    fn bad_patterns_say_why() {
        for (p, why) in [("(a", "unclosed group"), ("a{2", "repetition"), (&"a".repeat(1001), "longer"), (r"\w{500}{50}", "complex"), ("(?=a)", "look-around")] {
            let e = compile(p).unwrap_err().to_string();
            assert!(e.contains(why) && !e.contains('\n'), "{e}");
        }
    }
}
