//! Resolve `[ui] style`, `palette` and `icons` into what the QML `Theme`
//! singleton applies: `{"style": …, "palette": …, "icons": …, "colors": {…}}`.
//!
//! These are separate choices, and every combination works:
//!
//! - styles: `material`, `plasma`, `glass`; `auto` = `plasma` in a KDE session.
//! - palettes: `system` (Plasma's color scheme), `scheme` (a theme file),
//!   `builtin` (Theme.qml's dark palette); `auto` = the user's own theme file
//!   if there is one, else what suits the style.
//! - icons: `system` (the desktop's icon theme), `phosphor` (bundled); `auto` =
//!   `system` with the Plasma style, else `phosphor`.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{Value, json};

/// `style`, `palette` and `icons` as configured; `dark` picks the fallback scheme when
/// Plasma's configuration names no colors.
pub fn resolve(style: &str, palette: &str, icons: &str, dark: bool) -> Value {
    let own_file = || own_files().into_iter().find_map(read_json);
    let any_file = || own_file().or_else(|| caelestia_file().and_then(read_json));

    let style = match style {
        "material" | "plasma" | "glass" => style,
        _ if is_kde() => "plasma",
        _ => "material",
    };
    let icons = match icons {
        "system" | "phosphor" => icons,
        _ if style == "plasma" => "system",
        _ => "phosphor",
    };
    let system = || ("system", Kde::load().roles(dark));
    let (palette, colors) = match palette {
        "system" => system(),
        "builtin" => ("builtin", json!({})),
        "scheme" => any_file().map_or(("builtin", json!({})), |c| ("scheme", c)),
        _ => match own_file() {
            Some(c) => ("scheme", c),
            None if style == "plasma" || (style == "glass" && is_kde()) => system(),
            None => any_file().map_or(("builtin", json!({})), |c| ("scheme", c)),
        },
    };
    json!({ "style": style, "palette": palette, "icons": icons, "colors": colors })
}

fn is_kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|x| x.eq_ignore_ascii_case("KDE")))
}

// ------------------------------------------------------------ theme files

fn own_files() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::env::var_os("YANKIT_THEME").map(PathBuf::from).into_iter().collect();
    out.extend(config_home().map(|c| c.join("yankit").join("theme.json")));
    out
}

/// Caelestia shell writes its current Material 3 scheme here.
fn caelestia_file() -> Option<PathBuf> {
    xdg_dir("XDG_STATE_HOME", ".local/state").map(|s| s.join("caelestia").join("scheme.json"))
}

fn read_json(p: PathBuf) -> Option<Value> {
    let text = std::fs::read_to_string(&p).ok().filter(|s| !s.trim().is_empty())?;
    match serde_json::from_str(&text) {
        Ok(v) => Some(v),
        Err(e) => {
            eprintln!("yankit-ui: {} is not valid JSON: {e}", p.display());
            None
        }
    }
}

fn config_home() -> Option<PathBuf> {
    xdg_dir("XDG_CONFIG_HOME", ".config")
}

fn xdg_dir(var: &str, fallback: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(fallback)))
}

// ------------------------------------------------------------ Plasma colors

type Rgb = (u8, u8, u8);
type Ini = HashMap<(String, String), String>;

/// KDE configuration files, most specific first.
#[derive(Default)]
struct Kde {
    files: Vec<Ini>,
}

impl Kde {
    fn load() -> Self {
        let mut files = Vec::new();
        if let Some(c) = config_home() {
            files.push(c.join("kdeglobals"));
            files.push(c.join("kdedefaults").join("kdeglobals"));
        }
        files.push("/etc/xdg/kdeglobals".into());
        let read = |p: &PathBuf| std::fs::read_to_string(p).ok().map(|t| parse_ini(&t));
        let mut kde = Self { files: files.iter().filter_map(read).collect() };
        // Plasma copies the scheme's colors into kdeglobals; if it has not, read the scheme.
        if let Some(name) = kde.get("General", "ColorScheme").filter(|n| !n.contains('/')).map(str::to_owned) {
            let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
            let scheme = xdg_dir("XDG_DATA_HOME", ".local/share")
                .into_iter()
                .chain(data_dirs.split(':').map(PathBuf::from))
                .find_map(|d| read(&d.join("color-schemes").join(format!("{name}.colors"))));
            kde.files.extend(scheme);
        }
        kde
    }

    fn get(&self, section: &str, key: &str) -> Option<&str> {
        let k = (section.to_owned(), key.to_owned());
        self.files.iter().find_map(|f| f.get(&k)).map(String::as_str)
    }

    fn color(&self, section: &str, key: &str) -> Option<Rgb> {
        parse_rgb(self.get(section, key)?)
    }

    /// Plasma's colors as Material role names, the vocabulary of theme files.
    fn roles(&self, dark: bool) -> Value {
        // Breeze Dark / Breeze Light, for anything the configuration lacks.
        let d = |dark_c: Rgb, light_c: Rgb| if dark { dark_c } else { light_c };
        let window = self.color("Colors:Window", "BackgroundNormal").unwrap_or(d((32, 35, 38), (239, 240, 241)));
        let view = self.color("Colors:View", "BackgroundNormal").unwrap_or(d((20, 22, 24), (255, 255, 255)));
        let button = self.color("Colors:Button", "BackgroundNormal").unwrap_or(d((41, 44, 48), (252, 252, 252)));
        let fg = self.color("Colors:Window", "ForegroundNormal").unwrap_or(d((252, 252, 252), (35, 38, 41)));
        let dim = self.color("Colors:Window", "ForegroundInactive").unwrap_or(d((161, 169, 177), (112, 125, 138)));
        let negative = self.color("Colors:Window", "ForegroundNegative").unwrap_or((218, 68, 83));
        let accent = self
            .color("Colors:View", "DecorationFocus")
            .or_else(|| self.color("General", "AccentColor"))
            .unwrap_or((61, 174, 233));

        let tint = |c: Rgb, a: f32| hex(mix(window, c, a));
        json!({
            "primary": hex(accent),
            // Not the scheme's selection text: custom accents often leave it unreadable.
            "onPrimary": hex(readable_on(accent)),
            "primaryContainer": tint(accent, 0.45), "onPrimaryContainer": hex(fg),
            "secondary": hex(accent), "onSecondary": hex(readable_on(accent)),
            "secondaryContainer": tint(accent, 0.3), "onSecondaryContainer": hex(fg),
            "tertiary": hex(accent), "onTertiary": hex(readable_on(accent)),
            "tertiaryContainer": tint(fg, 0.1), "onTertiaryContainer": hex(fg),
            "error": hex(negative), "errorContainer": tint(negative, 0.3), "onErrorContainer": hex(fg),
            "surface": hex(window),
            "surfaceContainerLowest": hex(view),
            "surfaceContainerLow": hex(mix(window, view, 0.5)),
            "surfaceContainer": hex(window),
            "surfaceContainerHigh": hex(button),
            "surfaceContainerHighest": hex(mix(button, fg, 0.08)),
            "onSurface": hex(fg), "onSurfaceVariant": hex(dim),
            "outline": tint(fg, 0.4), "outlineVariant": tint(fg, 0.2),
            "scrim": "#000000",
        })
    }
}

/// `[Section]` / `key=value`; `key[$e]`-style flags are dropped.
fn parse_ini(text: &str) -> Ini {
    let mut out = Ini::new();
    let mut section = String::new();
    for line in text.lines().map(str::trim) {
        if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = s.to_owned();
        } else if let Some((k, v)) = line.split_once('=').filter(|_| !line.starts_with('#')) {
            let k = k.split("[$").next().unwrap_or(k).trim();
            out.insert((section.clone(), k.to_owned()), v.trim().to_owned());
        }
    }
    out
}

/// `61,174,233` (an alpha value is ignored) or `#3daee9`.
fn parse_rgb(s: &str) -> Option<Rgb> {
    if let Some(h) = s.strip_prefix('#').filter(|h| h.len() == 6 && h.is_ascii()) {
        let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        return Some((c(0)?, c(2)?, c(4)?));
    }
    let mut it = s.split(',').map(|p| p.trim().parse::<u8>());
    Some((it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?))
}

fn hex((r, g, b): Rgb) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// `a` with `t` (0–1) of `b` over it.
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// Black or white, whichever contrasts more with `c` (WCAG luminance).
fn readable_on(c: Rgb) -> Rgb {
    let lin = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let l = 0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2);
    if 1.05 / (l + 0.05) >= (l + 0.05) / 0.05 { (255, 255, 255) } else { (0, 0, 0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plasma_colors_become_roles() {
        let user = parse_ini(
            "[Colors:Window]\nBackgroundNormal=32,35,38\nForegroundNormal=252,252,252\n\
             [Colors:Header][Inactive]\nBackgroundNormal=1,2,3\n\
             [Colors:View]\nBackgroundNormal[$i]=20,22,24\nDecorationFocus=#3daee9\n",
        );
        let defaults = parse_ini("[Colors:Window]\nBackgroundNormal=9,9,9\n[Colors:Button]\nBackgroundNormal=41,44,48,255\n");
        let r = Kde { files: vec![user, defaults] }.roles(true);
        assert_eq!(r["surface"], "#202326", "the user's file wins over the defaults");
        assert_eq!(r["surfaceContainerLowest"], "#141618");
        assert_eq!(r["surfaceContainerHigh"], "#292c30");
        assert_eq!(r["primary"], "#3daee9");
        assert_eq!(r["onSurface"], "#fcfcfc");
    }

    #[test]
    fn falls_back_to_breeze() {
        let k = Kde::default();
        assert_eq!(k.roles(true)["surface"], "#202326");
        assert_eq!(k.roles(false)["surface"], "#eff0f1");
        assert_eq!(k.roles(false)["onSurface"], "#232629");
    }

    #[test]
    fn color_helpers() {
        assert_eq!(parse_rgb("1, 2,3"), Some((1, 2, 3)));
        assert_eq!(parse_rgb("300,2,3"), None);
        assert_eq!(parse_rgb("#zz0000"), None);
        assert_eq!(mix((0, 0, 0), (200, 100, 50), 0.5), (100, 50, 25));
        assert_eq!(readable_on((20, 40, 90)), (255, 255, 255));
        assert_eq!(readable_on((250, 220, 90)), (0, 0, 0));
    }

    #[test]
    fn explicit_choices_are_kept() {
        let r = resolve("material", "builtin", "auto", true);
        assert_eq!((&r["style"], &r["palette"]), (&json!("material"), &json!("builtin")));
        let r = resolve("plasma", "system", "auto", true);
        assert_eq!((&r["style"], &r["palette"]), (&json!("plasma"), &json!("system")));
        assert_eq!(resolve("glass", "builtin", "auto", true)["style"], "glass");
        let r = resolve("material", "system", "auto", true);
        assert_eq!(r["icons"], "phosphor");
        assert_eq!(resolve("plasma", "system", "auto", true)["icons"], "system");
        assert_eq!(resolve("plasma", "system", "phosphor", true)["icons"], "phosphor");
        assert_eq!(r["style"], "material", "any palette works with any style");
    }
}
