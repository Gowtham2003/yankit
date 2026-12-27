//! Which of the offered MIME types yankit stores.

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
    // Where the content came from (page URL); kept as entry metadata.
    "text/x-moz-url",
    "chromium/x-source-url",
];

/// Image types in order of preference; only one image representation is read.
const IMAGE_PREFERENCE: &[&str] = &["image/png", "image/webp", "image/jpeg", "image/bmp"];

/// Add the other MIME names apps ask for, derived from representations we have:
/// legacy plain-text names for UTF-8 text, and KDE/GTK names for file lists.
pub(crate) fn with_aliases(mut reps: Vec<crate::Representation>) -> Vec<crate::Representation> {
    fn add(reps: &mut Vec<crate::Representation>, mime: &str, data: &[u8]) {
        if !reps.iter().any(|r| r.mime == mime) {
            reps.push(crate::Representation {
                mime: mime.to_owned(),
                data: data.to_vec(),
            });
        }
    }

    let utf8 = reps
        .iter()
        .find(|r| r.mime == "text/plain;charset=utf-8" || r.mime == "UTF8_STRING")
        .map(|r| r.data.clone());
    if let Some(data) = utf8 {
        for alias in TEXT_PREFERENCE {
            add(&mut reps, alias, &data);
        }
    }

    let uris = reps.iter().find(|r| r.mime == "text/uri-list").map(|r| r.data.clone());
    if let Some(data) = uris {
        add(&mut reps, "application/x-kde4-urilist", &data);
        let list: Vec<&str> = std::str::from_utf8(&data)
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        if !list.is_empty() && list.iter().all(|u| u.starts_with("file://")) {
            let cut = reps.iter().any(|r| r.mime == "application/x-kde-cutselection" && r.data == b"1");
            let gnome = format!("{}\n{}", if cut { "cut" } else { "copy" }, list.join("\n"));
            add(&mut reps, "x-special/gnome-copied-files", gnome.as_bytes());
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
        let reps = with_aliases(vec![crate::Representation {
            mime: "text/plain;charset=utf-8".into(),
            data: b"hi".to_vec(),
        }]);
        let mimes: Vec<_> = reps.iter().map(|r| r.mime.as_str()).collect();
        assert_eq!(mimes, TEXT_PREFERENCE);
        assert!(reps.iter().all(|r| r.data == b"hi"));
    }

    #[test]
    fn file_list_aliases() {
        let reps = with_aliases(vec![crate::Representation {
            mime: "text/uri-list".into(),
            data: b"file:///a/b.jpg\r\nfile:///c%20d.txt\r\n".to_vec(),
        }]);
        let get = |m: &str| reps.iter().find(|r| r.mime == m).map(|r| r.data.clone());
        assert_eq!(get("application/x-kde4-urilist"), get("text/uri-list"));
        assert_eq!(
            get("x-special/gnome-copied-files").unwrap(),
            b"copy\nfile:///a/b.jpg\nfile:///c%20d.txt"
        );
    }

    #[test]
    fn web_urls_get_no_gnome_alias() {
        let reps = with_aliases(vec![crate::Representation {
            mime: "text/uri-list".into(),
            data: b"https://example.org/\r\n".to_vec(),
        }]);
        assert!(!reps.iter().any(|r| r.mime == "x-special/gnome-copied-files"));
    }

    #[test]
    fn nothing_wanted() {
        assert!(choose_mimes(&s(&["application/x-weird"])).is_empty());
    }
}
