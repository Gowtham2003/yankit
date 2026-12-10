//! Which of the offered MIME types qlip stores.

/// KDE/KeePassXC hint; a value of `secret` means "do not store in history".
pub const SECRET_HINT_MIME: &str = "x-kde-passwordManagerHint";

/// Plain-text types in order of preference; only the first one offered is read.
const TEXT_PREFERENCE: &[&str] = &[
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
    "TEXT",
];

/// Additional types read whenever they are offered.
const EXTRA: &[&str] = &[
    "text/html",
    "text/uri-list",
    "x-special/gnome-copied-files",
    "application/x-kde-cutselection",
];

/// Image types in order of preference; only one image representation is read.
const IMAGE_PREFERENCE: &[&str] = &["image/png", "image/webp", "image/jpeg", "image/bmp"];

/// Add the other plain-text MIME names for an existing UTF-8 text representation.
pub(crate) fn with_text_aliases(mut reps: Vec<crate::Representation>) -> Vec<crate::Representation> {
    let utf8 = reps
        .iter()
        .find(|r| r.mime == "text/plain;charset=utf-8" || r.mime == "UTF8_STRING")
        .map(|r| r.data.clone());
    if let Some(data) = utf8 {
        for alias in TEXT_PREFERENCE {
            if !reps.iter().any(|r| r.mime == *alias) {
                reps.push(crate::Representation {
                    mime: (*alias).to_owned(),
                    data: data.clone(),
                });
            }
        }
    }
    reps
}

pub fn is_text_mime(mime: &str) -> bool {
    mime.starts_with("text/") || TEXT_PREFERENCE.contains(&mime)
}

/// Pick the representations to read from what a source offers.
pub fn choose_mimes(offered: &[String]) -> Vec<String> {
    let has = |m: &str| offered.iter().any(|o| o == m);
    let mut out = Vec::new();

    if let Some(t) = TEXT_PREFERENCE.iter().find(|t| has(t)) {
        out.push((*t).to_owned());
    }
    for extra in EXTRA {
        if has(extra) {
            out.push((*extra).to_owned());
        }
    }
    let image = IMAGE_PREFERENCE
        .iter()
        .find(|i| has(i))
        .map(|i| (*i).to_owned())
        .or_else(|| offered.iter().find(|o| o.starts_with("image/")).cloned());
    if let Some(i) = image {
        out.push(i);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn prefers_utf8_text_and_keeps_html() {
        let got = choose_mimes(&s(&["TEXT", "text/html", "text/plain", "text/plain;charset=utf-8"]));
        assert_eq!(got, s(&["text/plain;charset=utf-8", "text/html"]));
    }

    #[test]
    fn single_image() {
        let got = choose_mimes(&s(&["image/jpeg", "image/png", "image/bmp"]));
        assert_eq!(got, s(&["image/png"]));
    }

    #[test]
    fn unknown_image_fallback() {
        assert_eq!(choose_mimes(&s(&["image/x-foo"])), s(&["image/x-foo"]));
    }

    #[test]
    fn text_aliases_added_once() {
        let reps = with_text_aliases(vec![crate::Representation {
            mime: "text/plain;charset=utf-8".into(),
            data: b"hi".to_vec(),
        }]);
        let mimes: Vec<_> = reps.iter().map(|r| r.mime.as_str()).collect();
        assert_eq!(mimes, TEXT_PREFERENCE);
        assert!(reps.iter().all(|r| r.data == b"hi"));
    }

    #[test]
    fn nothing_wanted() {
        assert!(choose_mimes(&s(&["application/x-weird"])).is_empty());
    }
}
