//! Keyboard shortcuts as text ("Meta+V") and as Qt key codes, which KDE uses.

const SHIFT: i32 = 0x0200_0000;
const CTRL: i32 = 0x0400_0000;
const ALT: i32 = 0x0800_0000;
const META: i32 = 0x1000_0000;
const KEY: i32 = 0x01ff_ffff;
const F1: i32 = 0x0100_0030;
const TAB: i32 = 0x0100_0001;
const BACKTAB: i32 = 0x0100_0002;

/// Names as Qt writes them; `ALIASES` are also understood.
const NAMED: &[(&str, i32)] = &[
    ("Space", 0x20),
    ("Esc", 0x0100_0000),
    ("Tab", TAB),
    ("Backspace", 0x0100_0003),
    ("Return", 0x0100_0004),
    ("Enter", 0x0100_0005),
    ("Ins", 0x0100_0006),
    ("Del", 0x0100_0007),
    ("Pause", 0x0100_0008),
    ("Print", 0x0100_0009),
    ("Home", 0x0100_0010),
    ("End", 0x0100_0011),
    ("Left", 0x0100_0012),
    ("Up", 0x0100_0013),
    ("Right", 0x0100_0014),
    ("Down", 0x0100_0015),
    ("PgUp", 0x0100_0016),
    ("PgDown", 0x0100_0017),
    ("ScrollLock", 0x0100_0026),
    ("Menu", 0x0100_0055),
    ("Volume Down", 0x0100_0070),
    ("Volume Mute", 0x0100_0071),
    ("Volume Up", 0x0100_0072),
    ("Media Play", 0x0100_0080),
    ("Media Stop", 0x0100_0081),
    ("Media Previous", 0x0100_0082),
    ("Media Next", 0x0100_0083),
];
const ALIASES: &[(&str, &str)] =
    &[("Escape", "Esc"), ("Insert", "Ins"), ("Delete", "Del"), ("PageUp", "PgUp"), ("PageDown", "PgDown")];

fn is_letter(key: i32) -> bool {
    (0x41..=0x5a).contains(&key)
}

/// The code of a shortcut such as `Meta+V`, or why it cannot be one.
pub fn parse(text: &str) -> Result<i32, String> {
    let text = text.trim();
    // The key itself may be "+", as in "Ctrl++".
    let (mods, key) = match text.strip_suffix('+') {
        Some(rest) if rest.is_empty() || rest.ends_with('+') => (rest, "+"),
        _ => text.rsplit_once('+').unwrap_or(("", text)),
    };
    let mut code = 0;
    for m in mods.split('+').map(str::trim).filter(|m| !m.is_empty()) {
        code |= match m.to_ascii_lowercase().as_str() {
            "shift" => SHIFT,
            "ctrl" | "control" => CTRL,
            "alt" => ALT,
            "meta" | "super" | "win" => META,
            _ => return Err(format!("unknown modifier {m:?} (use Meta, Ctrl, Alt or Shift)")),
        };
    }
    code |= key_code(key.trim()).ok_or_else(|| format!("unknown key {key:?} in {text:?}"))?;
    let key = code & KEY;
    let alone = (F1..F1 + 35).contains(&key) || key >= 0x0100_0070 || [0x0100_0008, 0x0100_0009, 0x0100_0026].contains(&key);
    if code & (CTRL | ALT | META) == 0 && !alone {
        return Err(format!("{text:?} needs Meta, Ctrl or Alt, or it would get in the way of typing"));
    }
    Ok(code)
}

fn key_code(name: &str) -> Option<i32> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        // Latin-1 characters are their own key codes, in upper case.
        let c = c.to_uppercase().next()? as i32;
        return (0x21..=0xff).contains(&c).then_some(c);
    }
    if let Some(n) = name.strip_prefix(['F', 'f']).and_then(|n| n.parse::<i32>().ok()) {
        return (1..=35).contains(&n).then_some(F1 + n - 1);
    }
    let name = ALIASES.iter().find(|a| a.0.eq_ignore_ascii_case(name)).map_or(name, |a| a.1);
    NAMED.iter().find(|n| n.0.eq_ignore_ascii_case(name)).map(|n| n.1)
}

/// The text for a code, as [`parse`] reads it; empty for a key without a name.
pub fn format(code: i32) -> String {
    let key = code & KEY;
    let name = match key {
        0x21..=0xff => char::from(key as u8).to_string(),
        _ if (F1..F1 + 35).contains(&key) => format!("F{}", key - F1 + 1),
        _ => match NAMED.iter().find(|n| n.1 == key) {
            Some(n) => n.0.to_owned(),
            None => return String::new(),
        },
    };
    let mut out = String::new();
    for (bit, m) in [(META, "Meta+"), (CTRL, "Ctrl+"), (ALT, "Alt+"), (SHIFT, "Shift+")] {
        if code & bit != 0 {
            out.push_str(m);
        }
    }
    out + &name
}

/// The code for a Qt key event. As in KDE, Shift is dropped where it already
/// changed the character: Shift+1 is "!".
pub fn from_event(key: i32, modifiers: i32) -> i32 {
    let mods = modifiers & (SHIFT | CTRL | ALT | META);
    match key {
        BACKTAB => mods | SHIFT | TAB,
        0x21..=0xff if !is_letter(key) => (mods & !SHIFT) | key,
        _ => mods | key,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_round_trip() {
        assert_eq!(parse("Meta+V"), Ok(268435542)); // as KDE reports it
        assert_eq!(parse("Meta+Ctrl+Alt+F12"), Ok(486539323));
        for s in ["Meta+V", "Ctrl+Alt+Shift+Del", "Ctrl++", "Meta+,", "F12", "Meta+Space", "Print", "Media Play"] {
            assert_eq!(format(parse(s).unwrap()), s);
        }
        assert_eq!(parse(" super + v "), parse("Meta+V"));
        assert_eq!(parse("control+delete"), parse("Ctrl+Del"));
        for bad in ["", "V", "Shift+V", "Meta+", "Meta", "Hyper+V", "Meta+Foo", "F36", "Space"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(format(from_event(0x21, META | SHIFT)), "Meta+!");
        assert_eq!(format(from_event(BACKTAB, CTRL | SHIFT)), "Ctrl+Shift+Tab");
        assert_eq!(format(from_event(0x56, META | SHIFT | 0x2000_0000)), "Meta+Shift+V");
        assert_eq!(format(0x0100_0022 | META), "", "a modifier alone");
    }
}
