//! Change config.toml from the settings UI (`config.set`): apply a JSON patch
//! to the file with `toml_edit`, so the user's comments and layout survive,
//! and validate the result before anything is written.

use serde_json::Value;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};

use crate::config::Config;

/// Apply `patch` (`{"history": {"max_entries": 100, "max_age": null}, …}`;
/// `null` removes a key, so it takes its default) and, if given, replace all
/// `[[actions]]` with `actions`. Returns the new file text and the config it
/// parses to; nothing is written here.
pub fn apply(file: &str, patch: &Value, actions: Option<&[Value]>) -> Result<(String, Config), String> {
    let mut doc: DocumentMut = file.parse().map_err(|e| format!("config.toml does not parse: {e}"))?;
    let known = serde_json::to_value(Config::default()).expect("config serializes");

    let sections = match patch {
        Value::Null => serde_json::Map::new(),
        Value::Object(m) => m.clone(),
        _ => return Err("values must be an object of sections".into()),
    };
    for (section, keys) in &sections {
        let Some(defaults) = known.get(section).and_then(Value::as_object).filter(|_| section != "actions") else {
            return Err(format!("unknown section {section:?}"));
        };
        let Value::Object(keys) = keys else { return Err(format!("[{section}] must be an object")) };
        if !doc.contains_key(section) {
            let mut t = Table::new();
            t.set_implicit(section == "scripts"); // no bare [scripts] above [scripts."a.lua"]
            doc[section] = Item::Table(t);
        }
        let table = doc[section].as_table_like_mut().ok_or_else(|| format!("[{section}] is not a table in config.toml"))?;
        for (key, value) in keys {
            if section == "scripts" && !defaults.contains_key(key) {
                set_script(table, key, value)?;
                continue;
            }
            if !defaults.contains_key(key) {
                return Err(format!("unknown setting {section}.{key}"));
            }
            match value {
                Value::Null => {
                    table.remove(key);
                }
                v => {
                    let v = to_toml(v).ok_or_else(|| format!("{section}.{key}: unsupported value {v}"))?;
                    // Keep the comment/decor of an existing key.
                    match table.get_mut(key).and_then(Item::as_value_mut) {
                        Some(old) => {
                            let decor = old.decor().clone();
                            *old = v;
                            *old.decor_mut() = decor;
                        }
                        None => {
                            table.insert(key, Item::Value(v));
                        }
                    }
                }
            }
        }
    }

    if let Some(actions) = actions {
        let mut list = ArrayOfTables::new();
        for (i, a) in actions.iter().enumerate() {
            let Value::Object(fields) = a else { return Err(format!("action {i} must be an object")) };
            let mut t = Table::new();
            // A fixed, readable key order (JSON objects arrive sorted).
            const ORDER: [&str; 5] = ["name", "regex", "kinds", "command", "output"];
            let mut keys: Vec<(&String, &Value)> = fields.iter().collect();
            keys.sort_by_key(|(k, _)| ORDER.iter().position(|o| o == k).unwrap_or(ORDER.len()));
            for (k, v) in keys {
                if v.is_null() || v.as_str() == Some("") || v.as_array().is_some_and(Vec::is_empty) {
                    continue; // optional and unset
                }
                let v = to_toml(v).ok_or_else(|| format!("action {i}: unsupported value for {k}"))?;
                t.insert(k, Item::Value(v));
            }
            list.push(t);
        }
        doc.remove("actions");
        if !list.is_empty() {
            doc.insert("actions", Item::ArrayOfTables(list));
        }
    }

    let text = doc.to_string();
    let cfg = Config::parse(&text).map_err(|e| e.message().to_owned())?;
    crate::actions::build(&cfg.actions)?;
    crate::rules::Rules::new(&cfg.privacy.ignore_text)?;
    crate::ocr::check(&cfg.ocr)?;
    Ok((text, cfg))
}

/// Apply `value` (`{"capabilities": ["net"]}`) to `[scripts."name"]`.
fn set_script(scripts: &mut dyn toml_edit::TableLike, name: &str, value: &Value) -> Result<(), String> {
    let Value::Object(fields) = value else { return Err(format!("scripts.{name:?} must be an object")) };
    if !name.ends_with(".lua") {
        return Err(format!("unknown setting scripts.{name}"));
    }
    if !scripts.contains_key(name) {
        scripts.insert(name, Item::Table(Table::new()));
    }
    let table = scripts
        .get_mut(name)
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| format!("scripts.{name:?} is not a table in config.toml"))?;
    for (key, v) in fields {
        // Unknown keys and values are refused when the result is parsed.
        let mut v = to_toml(v).ok_or_else(|| format!("scripts.{name:?}.{key}: unsupported value {v}"))?;
        match table.get_mut(key).and_then(Item::as_value_mut) {
            Some(old) => {
                *v.decor_mut() = old.decor().clone();
                *old = v;
            }
            None => drop(table.insert(key, Item::Value(v))),
        }
    }
    Ok(())
}

fn to_toml(v: &Value) -> Option<toml_edit::Value> {
    Some(match v {
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.into(),
            None => n.as_f64()?.into(),
        },
        Value::String(s) => s.as_str().into(),
        Value::Array(items) => {
            let mut a = toml_edit::Array::new();
            for item in items {
                a.push(to_toml(item)?);
            }
            a.into()
        }
        _ => return None,
    })
}

/// Write `text` to `path` atomically (temp file + rename), creating the directory.
pub fn write(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path.parent().unwrap_or(std::path::Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(text.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FILE: &str = r#"# my yankit settings
[history]
max_entries = 500   # keep it small
ignore_images = true

[[actions]]
name = "old"
command = "true"
"#;

    #[test]
    fn script_permissions() {
        let allow = |c: &[&str]| json!({ "scripts": { "a.lua": { "capabilities": c } } });
        let (text, cfg) = apply("# mine\n", &allow(&["exec"]), None).unwrap();
        assert!(!text.contains("[scripts]\n") && text.contains("[scripts.\"a.lua\"]\ncapabilities = [\"exec\"]"), "{text}");
        assert_eq!(cfg.scripts.scripts["a.lua"].capabilities, [crate::config::Capability::Exec]);
        // Changing it keeps comments and other scripts, and works with every way to write it.
        for file in [
            "[scripts]\nenabled = true\n[scripts.\"a.lua\"]\ncapabilities = [\"exec\"] # why\n[scripts.\"b.lua\"]\ncapabilities = [\"net\"]\n",
            "[scripts]\n\"a.lua\".capabilities = [\"exec\"] # why\n\"b.lua\" = { capabilities = [\"net\"] }\n",
        ] {
            let (text, cfg) = apply(file, &allow(&[]), None).unwrap();
            assert!(text.contains("# why"), "{text}");
            assert!(cfg.scripts.scripts["a.lua"].capabilities.is_empty());
            assert_eq!(cfg.scripts.scripts["b.lua"].capabilities, [crate::config::Capability::Net]);
        }
        assert!(apply("", &allow(&["root"]), None).is_err());
        assert!(apply("", &json!({ "scripts": { "enabld": true } }), None).is_err());
        assert!(apply("", &json!({ "scripts": { "enabld": {} } }), None).is_err());
        assert!(apply("", &json!({ "scripts": { "a.lua": { "caps": [] } } }), None).is_err());
    }

    #[test]
    fn patches_keep_comments() {
        let (text, cfg) = apply(
            FILE,
            &json!({ "history": { "max_entries": 1000, "ignore_images": null, "max_age": 86400 },
                     "privacy": { "respect_secret_hint": false } }),
            None,
        )
        .unwrap();
        assert!(text.starts_with("# my yankit settings\n"), "{text}");
        assert!(text.contains("max_entries = 1000   # keep it small"), "{text}");
        assert!(!text.contains("ignore_images"), "{text}");
        assert_eq!(cfg.history.max_entries, 1000);
        assert!(!cfg.history.ignore_images);
        assert_eq!(cfg.history.max_age, 86_400_000);
        assert!(!cfg.privacy.respect_secret_hint);
        assert_eq!(cfg.actions.len(), 1, "actions untouched");
    }

    #[test]
    fn replaces_actions() {
        let actions = [json!({ "name": "Upper", "command": "tr a-z A-Z", "output": "copy", "regex": "", "kinds": ["text"] })];
        let (text, cfg) = apply(FILE, &json!({}), Some(&actions)).unwrap();
        assert!(!text.contains("\"old\""), "{text}");
        assert_eq!(cfg.actions.len(), 1);
        assert_eq!(cfg.actions[0].regex, None);
        let name = text.find("name = ").unwrap();
        assert!(name < text.find("kinds = ").unwrap() && text.find("kinds = ").unwrap() < text.find("command = ").unwrap(), "{text}");
        let (_, cfg) = apply(FILE, &Value::Null, Some(&[])).unwrap();
        assert!(cfg.actions.is_empty());
    }

    #[test]
    fn rejects_bad_input() {
        assert!(apply(FILE, &json!({ "history": { "nope": 1 } }), None).unwrap_err().contains("unknown setting"));
        assert!(apply(FILE, &json!({ "nope": { "width": 1 } }), None).unwrap_err().contains("unknown section"));
        assert!(apply(FILE, &json!({ "ui": { "width": 1 } }), None).unwrap_err().contains("unknown setting"));
        assert!(apply(FILE, &json!({ "ui": { "style": "windows95" } }), None).is_err());
        let (text, _) = apply(FILE, &json!({ "ui": { "style": "plasma" } }), None).unwrap();
        assert!(text.contains("[ui]\nstyle = \"plasma\""), "{text}");
        assert!(apply(FILE, &json!({ "history": { "max_total_size": "lots" } }), None).is_err());
        assert!(apply(FILE, &json!({ "history": { "sync": "sideways" } }), None).is_err());
        assert!(apply(FILE, &json!({ "privacy": { "ignore_text": ["("] } }), None).is_err());
        let (text, cfg) = apply(FILE, &json!({ "privacy": { "ignore_text": ["^a\\w\"'$"] } }), None).unwrap();
        assert_eq!(cfg.privacy.ignore_text, ["^a\\w\"'$"], "{text}");
        let bad = [json!({ "name": "x", "command": "true", "regex": "(" })];
        assert!(apply(FILE, &json!({}), Some(&bad)).is_err());
    }

    #[test]
    fn serialized_config_round_trips() {
        let cfg = Config::parse("[history]\nmax_age = \"2d\"\nmax_total_size = \"1GiB\"\nsync = \"both\"").unwrap();
        let back: Config = serde_json::from_value(serde_json::to_value(&cfg).unwrap()).unwrap();
        assert_eq!(back.history.max_age, cfg.history.max_age);
        assert_eq!(back.history.max_total_size, 1 << 30);
        assert_eq!(back.history.sync, crate::config::Sync::Both);
    }
}
