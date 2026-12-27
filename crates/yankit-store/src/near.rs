//! Search that forgives typos: words that are almost those searched for.

use std::time::Duration;

use yankit_proto::Snippet;
use regex::Regex;

use crate::{Error, pattern};

/// The scan holds the database, and runs while the user is typing.
pub const TIME_LIMIT: Duration = Duration::from_millis(150);
/// Look for near matches if there are fewer exact ones than this.
pub const FEW: usize = 5;
/// Near matches shown.
pub const MAX: usize = 20;
/// Only the beginning of longer texts is read.
const MAX_TEXT: usize = 64 << 10;

/// Marks that belong to the letter before them, in the scripts used most
/// (accents, Indic, Arabic, Hebrew, Thai), and joiners.
pub fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x300..=0x36F | 0x591..=0x5C7 | 0x610..=0x61A | 0x64B..=0x65F | 0x900..=0xDFF | 0xE31..=0xE4E | 0x200C..=0x200D | 0xFE00..=0xFE0F)
}

struct Word {
    letters: Vec<char>,
    /// Wrong letters that are forgiven; 0: it must be there as it is.
    errors: usize,
    exact: Regex,
}

/// The words of a search.
pub struct Near(Vec<Word>);

pub struct Match {
    /// Wrong letters, over all words.
    pub errors: usize,
    /// The words that were found.
    found: Vec<String>,
}

impl Near {
    /// `None` if no word may have a typo.
    pub fn new(words: &[&str]) -> Result<Option<Self>, Error> {
        let word = |w: &&str| {
            let letters: Vec<char> = w.chars().map(lower).collect();
            let errors = match letters.len() {
                _ if !letters.iter().all(|&c| c.is_alphabetic() || is_mark(c)) => 0,
                0..4 => 0,
                4..8 => 1,
                _ => 2,
            };
            Ok(Word { letters, errors, exact: pattern::compile(&regex::escape(w))? })
        };
        let words = words.iter().map(word).collect::<Result<Vec<_>, Error>>()?;
        Ok(words.iter().any(|w| w.errors > 0).then_some(Self(words)))
    }

    /// Whether `exact` matches are so few that near ones help. Many words of
    /// four or five letters are one letter apart: only if nothing else is there.
    pub fn wanted(&self, exact: usize) -> bool {
        let short = self.0.iter().any(|w| w.errors > 0 && w.letters.len() < 6);
        exact < if short { 1 } else { FEW }
    }

    /// A search in the trigram index for texts that can match. `None` if the
    /// words are so short that one typo can break all their trigrams.
    pub fn candidates(&self) -> Option<String> {
        let long = self.0.iter().filter(|w| w.errors > 0 && w.letters.len() >= 7);
        let any = |w: &Word| {
            let pieces: Vec<String> = w.letters.windows(3).map(|t| format!("\"{}\"", t.iter().collect::<String>())).collect();
            format!("({})", pieces.join(" OR "))
        };
        Some(long.map(any).collect::<Vec<_>>().join(" AND ")).filter(|q| !q.is_empty())
    }

    /// Every word must be in `text`, exactly or nearly.
    pub fn check(&self, text: &str) -> Option<Match> {
        let end = (0..=MAX_TEXT.min(text.len())).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0);
        let text = &text[..end];
        let mut best: Vec<Option<(usize, &str)>> = vec![None; self.0.len()];
        let near = || self.0.iter().filter(|w| w.errors > 0);
        each_word(text, |a, b| near().any(|w| begins(&w.letters, a, b)), |letters, word| {
            for (w, best) in self.0.iter().zip(&mut best).filter(|(w, _)| w.errors > 0) {
                let limit = best.map_or(w.errors + 1, |b| b.0);
                if limit > 0 && let Some(n) = distance(&w.letters, letters).filter(|&n| n < limit) {
                    *best = Some((n, word));
                }
            }
        });
        let mut m = Match { errors: 0, found: Vec::new() };
        for (w, best) in self.0.iter().zip(best) {
            // Within a longer word it also counts, as in a normal search.
            let exact = || (self.0.len() > 1).then(|| w.exact.find(text)).flatten().map(|f| (0, f.as_str()));
            let (errors, word) = match best {
                Some((0, word)) => (0, word),
                near => exact().or(near)?,
            };
            m.errors += errors;
            m.found.push(regex::escape(word));
        }
        Some(m)
    }
}

impl Match {
    pub fn snippet(&self, text: &str, image: bool) -> Option<Snippet> {
        let re = pattern::compile(&self.found.join("|")).ok()?;
        if image { pattern::image_snippet(&re, text) } else { pattern::snippet(&re, text) }
    }
}

/// The first letter is rarely wrong. Only in long words it may be.
fn begins(search: &[char], first: char, second: Option<char>) -> bool {
    search[0] == first || search[1] == first && Some(search[0]) == second || search.len() >= 8 && Some(search[1]) == second
}

/// One letter for one, so that lengths stay the same.
fn lower(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    c.to_lowercase().next().unwrap_or(c)
}

/// Calls `f` with each word, in small letters and as it is. The parts of
/// `someLongName` also count. `wanted` tells by the first two letters whether
/// to look at a word at all: most of the time goes into this.
fn each_word<'a>(text: &'a str, wanted: impl Fn(char, Option<char>) -> bool, mut f: impl FnMut(&[char], &'a str)) {
    let (mut letters, mut starts): (Vec<char>, Vec<(usize, usize)>) = (Vec::new(), Vec::new());
    let (mut inside, mut small) = (false, false); // a word; after a small letter
    let mut chars = text.char_indices().chain(std::iter::once((text.len(), ' '))).peekable();
    while let Some((i, c)) = chars.next() {
        if c.is_alphanumeric() || is_mark(c) {
            if (!inside || small && c.is_uppercase())
                && (!starts.is_empty() || wanted(lower(c), chars.peek().map(|n| lower(n.1))))
            {
                starts.push((letters.len(), i));
            }
            (inside, small) = (true, c.is_lowercase());
            if !starts.is_empty() {
                letters.push(lower(c));
            }
        } else {
            (inside, small) = (false, false);
            if starts.is_empty() {
                continue;
            }
            for (k, &(from, at)) in starts.iter().enumerate() {
                f(&letters[from..], &text[at..i]);
                if let Some(&(to, until)) = starts.get(k + 1) {
                    f(&letters[from..to], &text[at..until]);
                }
            }
            letters.clear();
            starts.clear();
        }
    }
}

/// How many letters are wrong, missing, too many or swapped with the next, at
/// most 2. `word` may go on if five letters or more are searched for: the
/// user may still be typing.
fn distance(search: &[char], word: &[char]) -> Option<usize> {
    let n = search.len();
    let most = if n < 8 { 1 } else { 2 };
    if word.len() + most < n || (n < 5 && word.len() > n + most) {
        return None;
    }
    if !begins(search, word[0], word.get(1).copied()) {
        return None;
    }
    let word = &word[..word.len().min(n + most)];
    // rows[i % 3][j]: from the first i letters searched for to the first j of the word.
    const WIDTH: usize = 40;
    let m = word.len();
    if m >= WIDTH {
        return None;
    }
    let mut rows = [[0u8; WIDTH]; 3];
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j as u8;
    }
    for i in 1..=n {
        let (now, last, before) = (i % 3, (i + 2) % 3, (i + 1) % 3);
        rows[now][0] = i as u8;
        let mut lowest = i as u8;
        for j in 1..=m {
            let differs = (search[i - 1] != word[j - 1]) as u8;
            let mut d = (rows[last][j - 1] + differs).min(rows[last][j] + 1).min(rows[now][j - 1] + 1);
            if i > 1 && j > 1 && search[i - 1] == word[j - 2] && search[i - 2] == word[j - 1] {
                d = d.min(rows[before][j - 2] + 1);
            }
            rows[now][j] = d;
            lowest = lowest.min(d);
        }
        if lowest as usize > most {
            return None;
        }
    }
    let row = &rows[n % 3][..=m];
    let d = if n >= 5 { *row.iter().min()? } else { row[m] } as usize;
    (d <= most).then_some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn errors(search: &str, text: &str) -> Option<usize> {
        let words: Vec<&str> = search.split(' ').collect();
        Near::new(&words).unwrap()?.check(text).map(|m| m.errors)
    }

    #[test]
    fn typos() {
        for (search, text, n) in [
            ("clipbord", "the Clipboard-manager", Some(1)),
            ("clibpoard", "clipboard", Some(1)),
            ("recieve", "receive", Some(1)),
            ("hepl", "I need help", Some(1)),
            ("kubernets", "kubernetes", Some(1)),
            ("databsae", "getDatabaseName()", Some(1)),
            ("getclipbord", "getClipboard", Some(1)),
            ("enviroment varible", "ENVIRONMENT variables", Some(2)),
            ("vlipboard", "clipboard", Some(1)),
            ("clpboa", "clipboard", Some(1)), // still being typed
            ("lcipboard", "clipboard", Some(1)),
            ("கோபபு", "ஒரு கோப்பு", Some(1)),
            ("cafés", "les CAFES", Some(1)),
            // Too far away, or another word
            ("docker", "rocket locker", None),
            ("clxxboard", "clipboards", Some(2)),
            ("clxxxard", "clipboard", None),
            ("tset", "testing", None),
            ("clipbord missing", "clipboard", None),
        ] {
            assert_eq!(errors(search, text), n, "{search} in {text}");
        }
    }

    #[test]
    fn some_words_are_exact() {
        assert_eq!(errors("abc", "abd"), None, "too short");
        assert_eq!(errors("8080", "8081"), None, "a number");
        assert_eq!(errors("clipbord 8080", "clipboard on 18080"), Some(1));
        assert_eq!(errors("clipbord 8080", "clipboard on 8081"), None);
        assert_eq!(errors(&"x".repeat(500), &"x".repeat(499)), None);
        assert_eq!(errors("clipbord", ""), None);
    }

    #[test]
    fn a_snippet_shows_the_word() {
        let near = Near::new(&["clipbord"]).unwrap().unwrap();
        let s = near.check("My Clipboard").unwrap().snippet("My Clipboard", false).unwrap();
        assert_eq!((s.text.as_str(), s.ranges), ("My Clipboard", vec![(3, 9)]));
    }
}
