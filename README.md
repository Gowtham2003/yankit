# qlip

A clipboard history manager for Wayland, inspired by KDE's Klipper and designed for
tens of thousands of entries. It targets KDE Plasma 6 and 5.27. See [DESIGN.md](DESIGN.md)
for the full design and roadmap.

**Status:** milestone M2. The daemon, command-line client and QML popup work; Klipper
parity extras (M3) and Lua scripting (M4) are not built yet.

## Build

```sh
cargo build --release
```

This builds `target/release/qlipd` (the daemon), `target/release/qlip` (the CLI) and
`target/release/qlip-ui` (the popup). The popup needs Qt 6 (Quick, Wayland) development
files; LayerShellQt (Qt 6) makes it an overlay, and without it a normal window is used.

Put the three binaries on your PATH, for example:

```sh
install -Dm755 target/release/{qlipd,qlip,qlip-ui} -t ~/.local/bin
```

## Run

```sh
qlipd &              # or install data/qlipd.service as a systemd user unit
qlip toggle          # open/close the popup (starts qlip-ui on first use)
qlip list            # recent history: ID, kind, age, preview
qlip list -q ssh     # substring search
qlip list -s         # only mouse selections, if you enabled them (-c: only copies)
qlip pick            # choose with fzf (or $QLIP_PICKER; it can call "$QLIP_BIN" get ID) and copy
qlip copy 42         # put entry 42 back on the clipboard
qlip get 42          # print it
qlip pin 42 / qlip delete 42 / qlip clear
qlip pause / qlip resume
qlip stats
qlip watch           # stream history changes as JSON lines
```

To open the popup with a shortcut, add a KDE custom shortcut
(System Settings → Keyboard → Shortcuts → Add New → Command) that runs `qlip toggle`,
for example on Meta+V.

### Popup keys

| Key | Action |
|---|---|
| type | search |
| ↑ ↓ / Ctrl+J Ctrl+K, PgUp PgDn | move |
| Enter / click | copy and close |
| Shift+Enter | copy to the primary selection |
| Ctrl+1…9 | copy item 1…9 |
| Tab / Shift+Tab, Alt+1…8 | switch filter (All, Text, Links, Code, Images, Files, Colors, Pinned) |
| Ctrl+P | pin / unpin |
| Del (at the end of the search text) | delete entry |
| Esc | clear the search, then close |

### Colors

The popup uses Material 3 color roles. It loads the first scheme it finds: `$QLIP_THEME`,
`~/.config/qlip/theme.json`, or Caelestia's `~/.local/state/caelestia/scheme.json`.
Flat maps (`{"primary": "#aac7ff", "onSurface": "#e2e2e9", …}`) and matugen JSON output
both work; otherwise a built-in dark palette is used.

Klipper also keeps clipboard history and re-offers the clipboard. qlip handles Klipper's
re-offers, but running only one of them avoids duplicate work. To use qlip alone, remove
the Clipboard widget from the system tray.

## Configuration

`~/.config/qlip/config.toml` (every key is optional):

```toml
[history]
max_entries       = 25000
max_total_size    = "2GiB"
max_age           = "0"      # e.g. "30d"; 0 keeps entries forever
ignore_primary    = true     # false: also record text you highlight with the mouse
ignore_images     = false
prevent_empty     = true     # restore the clipboard when its owner app exits
skip_whitespace   = true
primary_settle_ms = 400      # (with ignore_primary = false) a selection must stay unchanged this long
primary_merge_secs = 10      # (with ignore_primary = false) an adjusted selection replaces the previous one
max_text_size     = "5MiB"
max_image_size    = "50MiB"
```

Data lives in `~/.local/share/qlip/` (`qlip.db`, plus `blobs/` for large items).
Clipboard content that a password manager marks as secret (`x-kde-passwordManagerHint`)
is never stored.

## Development

```sh
cargo test --workspace
cargo run -p qlip-wayland --example watch -- --keep   # log raw clipboard events
RUST_LOG=qlipd=debug cargo run -p qlipd -- --data-dir /tmp/qlip-dev
```
