//! `privacy.ignore_text`: copies that are never saved because of their text.

use yankit_wayland::Capture;
use regex::RegexSet;

use crate::ingest;

#[derive(Debug, Default)]
pub struct Rules(RegexSet);

impl Rules {
    /// The error names the rule that cannot be used.
    pub fn new(patterns: &[String]) -> Result<Self, String> {
        for p in patterns {
            let re = regex::Regex::new(p).map_err(|e| format!("privacy.ignore_text {p:?}: {e}"))?;
            if re.is_match("") {
                return Err(format!("privacy.ignore_text {p:?} also matches empty text, so nothing would be saved"));
            }
        }
        RegexSet::new(patterns).map(Self).map_err(|e| format!("privacy.ignore_text: {e}"))
    }

    /// Spaces and line breaks around the text do not count: text copied from a
    /// terminal often ends with one, and `$` would not match before it.
    pub fn match_capture(&self, c: &Capture) -> bool {
        !self.0.is_empty() && ingest::plain_text(c).is_some_and(|t| self.matches(&t))
    }

    pub fn matches(&self, text: &str) -> bool {
        self.0.is_match(text.trim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_bad_rules() {
        let new = |p: &str| Rules::new(&["fine".to_owned(), p.to_owned()]);
        assert!(new("(").unwrap_err().contains("\"(\""));
        for p in ["", "a*", "x|"] {
            assert!(new(p).unwrap_err().contains("empty text"), "{p:?}");
        }
        assert!(new("^a+$").is_ok());
    }
}
