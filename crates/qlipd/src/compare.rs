//! The differences between two texts: by line, and by word within lines that
//! are similar.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use qlip_proto::{CompareLine, CompareRow, RowKind, TextPart};
use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};

/// Longer texts are refused.
pub const MAX_TEXT: usize = 2 << 20;
/// After this the rest is compared less exactly.
const TIME_LIMIT: Duration = Duration::from_millis(500);
/// Larger changed blocks are paired line by line, not by what is similar.
const MAX_PAIRS: usize = 10_000;
/// The words of longer lines are not compared.
const MAX_LINE: usize = 20_000;

/// `loose`: spaces at the ends of a line and their number do not count.
pub fn rows(old: &str, new: &str, loose: bool) -> Vec<CompareRow> {
    let deadline = Instant::now() + TIME_LIMIT;
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let ops = if loose {
        let key = |l: &&str| l.split_whitespace().collect::<Vec<_>>().join(" ");
        let (a, b): (Vec<_>, Vec<_>) = (a.iter().map(key).collect(), b.iter().map(key).collect());
        capture_diff_slices_deadline(Algorithm::Myers, &a, &b, Some(deadline))
    } else {
        capture_diff_slices_deadline(Algorithm::Myers, &a, &b, Some(deadline))
    };
    let plain = |lines: &[&str], i: usize| CompareLine { line: i as u32 + 1, parts: vec![TextPart { text: lines[i].to_owned(), changed: false }] };
    let (mut out, mut from) = (Vec::new(), (0, 0));
    // What differs lies between the equal blocks.
    let end = [DiffOp::Equal { old_index: a.len(), new_index: b.len(), len: 0 }];
    for op in ops.iter().chain(&end) {
        let DiffOp::Equal { old_index, new_index, len } = *op else { continue };
        for pair in pairs(&a[from.0..old_index], &b[from.1..new_index]) {
            let (left, right) = (pair.0.map(|i| i + from.0), pair.1.map(|i| i + from.1));
            out.push(match (left, right) {
                (Some(i), Some(j)) => {
                    let (l, r) = words(a[i], b[j], loose, deadline);
                    CompareRow {
                        kind: RowKind::Changed,
                        left: Some(CompareLine { line: i as u32 + 1, parts: l }),
                        right: Some(CompareLine { line: j as u32 + 1, parts: r }),
                    }
                }
                (Some(i), None) => CompareRow { kind: RowKind::Removed, left: Some(plain(&a, i)), right: None },
                (_, j) => CompareRow { kind: RowKind::Added, left: None, right: j.map(|j| plain(&b, j)) },
            });
        }
        for k in 0..len {
            out.push(CompareRow { kind: RowKind::Same, left: Some(plain(&a, old_index + k)), right: Some(plain(&b, new_index + k)) });
        }
        from = (old_index + len, new_index + len);
    }
    out
}

/// Which lines of a changed block belong together, in order. Lines that
/// resemble nothing on the other side stand alone.
fn pairs(a: &[&str], b: &[&str]) -> Vec<(Option<usize>, Option<usize>)> {
    let (n, m) = (a.len(), b.len());
    if n == 0 || m == 0 || n * m > MAX_PAIRS {
        let shared = n.min(m);
        let both = (0..shared).map(|i| if similarity(&bag(a[i]), &bag(b[i])) > 0.0 { vec![(Some(i), Some(i))] } else { vec![(Some(i), None), (None, Some(i))] });
        let rest = (shared..n).map(|i| (Some(i), None)).chain((shared..m).map(|j| (None, Some(j))));
        return both.flatten().chain(rest).collect();
    }
    let (bags_a, bags_b): (Vec<_>, Vec<_>) = (a.iter().map(|l| bag(l)).collect(), b.iter().map(|l| bag(l)).collect());
    let score: Vec<f32> = bags_a.iter().flat_map(|x| bags_b.iter().map(move |y| similarity(x, y))).collect();
    // best[i][j]: the most similarity that a[i..] and b[j..] can reach.
    let at = |i: usize, j: usize| i * (m + 1) + j;
    let mut best = vec![0f32; (n + 1) * (m + 1)];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let s = score[i * m + j];
            let both = if s > 0.0 { s + best[at(i + 1, j + 1)] } else { 0.0 };
            best[at(i, j)] = both.max(best[at(i + 1, j)]).max(best[at(i, j + 1)]);
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < n && j < m {
        let s = score[i * m + j];
        if s > 0.0 && best[at(i, j)] == s + best[at(i + 1, j + 1)] {
            out.push((Some(i), Some(j)));
            (i, j) = (i + 1, j + 1);
        } else if best[at(i, j)] == best[at(i + 1, j)] {
            out.push((Some(i), None));
            i += 1;
        } else {
            out.push((None, Some(j)));
            j += 1;
        }
    }
    out.extend((i..n).map(|i| (Some(i), None)));
    out.extend((j..m).map(|j| (None, Some(j))));
    out
}

type Bag<'a> = (HashMap<&'a str, usize>, usize);

/// The words of a line, and their length together.
fn bag(line: &str) -> Bag<'_> {
    let (mut words, mut total) = (HashMap::new(), 0);
    for t in tokens(line).into_iter().filter(|t| !t.trim().is_empty()) {
        *words.entry(t).or_insert(0) += 1;
        total += t.len();
    }
    (words, total)
}

/// 0 to 1: the share of two lines that is the same; 0 if it is under 0.4.
fn similarity(a: &Bag, b: &Bag) -> f32 {
    let common: usize = a.0.iter().map(|(w, n)| w.len() * n.min(b.0.get(w).unwrap_or(&0))).sum();
    let share = 2.0 * common as f32 / (a.1 + b.1).max(1) as f32;
    if share >= 0.4 { share } else { 0.0 }
}

/// Words, runs of spaces, and single other characters.
fn tokens(line: &str) -> Vec<&str> {
    let class = |c: char| if c.is_alphanumeric() || c == '_' { 0 } else if c.is_whitespace() { 1 } else { 2 };
    let (mut out, mut start, mut last) = (Vec::new(), 0, None);
    for (i, c) in line.char_indices() {
        let now = class(c);
        // Marks that belong to the letter before, as in Tamil, stay with it.
        let joins = last == Some(now) && now != 2 || last == Some(0) && now == 2 && !c.is_ascii() && !c.is_alphanumeric() && is_mark(c);
        if !joins {
            if i > start {
                out.push(&line[start..i]);
            }
            start = i;
            last = Some(now);
        }
    }
    if start < line.len() {
        out.push(&line[start..]);
    }
    out
}

/// Combining marks of the scripts used most (accents, Indic, Arabic, Hebrew).
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x300..=0x36F | 0x591..=0x5C7 | 0x610..=0x61A | 0x64B..=0x65F | 0x900..=0xDFF | 0xE31..=0xE4E | 0x200C..=0x200D | 0xFE00..=0xFE0F)
}

fn words(a: &str, b: &str, loose: bool, deadline: Instant) -> (Vec<TextPart>, Vec<TextPart>) {
    let whole = |t: &str| vec![TextPart { text: t.to_owned(), changed: true }];
    if a.len().max(b.len()) > MAX_LINE || Instant::now() > deadline {
        return (whole(a), whole(b));
    }
    let (a, b) = (tokens(a), tokens(b));
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let push = |side: &mut Vec<TextPart>, tokens: &[&str], changed: bool| {
        for t in tokens {
            let changed = changed && !(loose && t.trim().is_empty());
            match side.last_mut() {
                Some(p) if p.changed == changed => p.text.push_str(t),
                _ => side.push(TextPart { text: (*t).to_owned(), changed }),
            }
        }
    };
    for op in capture_diff_slices_deadline(Algorithm::Myers, &a, &b, Some(deadline)) {
        let same = matches!(op, DiffOp::Equal { .. });
        push(&mut left, &a[op.old_range()], !same);
        push(&mut right, &b[op.new_range()], !same);
    }
    (left, right)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `=` same, `~` changed with `[changed words]`, `-` removed, `+` added.
    fn show(a: &str, b: &str, loose: bool) -> Vec<String> {
        let side = |l: &Option<CompareLine>| {
            let parts = l.iter().flat_map(|l| &l.parts);
            parts.map(|p| if p.changed { format!("[{}]", p.text) } else { p.text.clone() }).collect::<String>()
        };
        let row = |r: CompareRow| match r.kind {
            RowKind::Same => format!("={}", side(&r.left)),
            RowKind::Changed => format!("~{}|{}", side(&r.left), side(&r.right)),
            RowKind::Removed => format!("-{}", side(&r.left)),
            RowKind::Added => format!("+{}", side(&r.right)),
        };
        rows(a, b, loose).into_iter().map(row).collect()
    }

    #[test]
    fn lines_and_words() {
        assert_eq!(show("a\nb\nc", "a\nx\nc\nd", false), ["=a", "-b", "+x", "=c", "+d"]);
        assert_eq!(show("port = 80\nhost = a", "# new\nport = 8080\nhost = a", false), ["+# new", "~port = [80]|port = [8080]", "=host = a"]);
        assert_eq!(show("let x = f(a, b);", "let x = f(a, c, b);", false), ["~let x = f(a, b);|let x = f(a, [c, ]b);"]);
        assert_eq!(show("", "a", false), ["+a"]);
        assert_eq!(show("", "", false), Vec::<String>::new());
        assert_eq!(show("a\r\nb", "a\nb\n", false), ["=a", "=b"], "line ends do not count");
        assert_eq!(show("இது ஒரு கோப்பு", "இது ஒரு வரி", false), ["~இது ஒரு [கோப்பு]|இது ஒரு [வரி]"]);
    }

    #[test]
    fn spaces_can_be_ignored() {
        assert_eq!(show("if a {\n  b\n}", "if  a {\n\tb \n}", true), ["=if a {", "=  b", "=}"]);
        assert_eq!(show("  one two", "one  two", false).len(), 1);
        assert_eq!(show("call(one,  two)", "call(one, three)", true), ["~call(one,  [two])|call(one, [three])"]);
    }

    #[test]
    fn line_numbers_and_every_line_is_there() {
        let (a, b) = ("1\n2\n3\nsame\nfoo bar baz", "2\n3\n9\nsame\nfoo bar bat\nend");
        let r = rows(a, b, false);
        let numbers = |f: fn(&CompareRow) -> &Option<CompareLine>| r.iter().filter_map(|r| f(r).as_ref().map(|l| l.line)).collect::<Vec<_>>();
        assert_eq!((numbers(|r| &r.left), numbers(|r| &r.right)), ((1..=5).collect(), (1..=6).collect()));
        let text: Vec<String> = r.iter().filter_map(|r| r.right.as_ref()).map(|l| l.parts.iter().map(|p| p.text.as_str()).collect()).collect();
        assert_eq!(text.join("\n"), b);
    }

    #[test]
    fn large_texts_take_limited_time() {
        // Every line differs, and nothing is alike.
        let make = |seed: u64| (0..60_000u64).map(|i| format!("{:x} {:x}\n", i.wrapping_mul(seed) % 9973, (i * seed) % 7919)).collect::<String>();
        let start = Instant::now();
        let r = rows(&make(7_368_787), &make(5_915_587), false);
        assert!(start.elapsed() < Duration::from_secs(8), "{:?}", start.elapsed());
        assert_eq!(r.iter().filter(|r| r.left.is_some()).count(), 60_000);
        let long = "word ".repeat(100_000);
        assert_eq!(rows(&long, &(long.clone() + "x"), false).len(), 1);
    }
}
