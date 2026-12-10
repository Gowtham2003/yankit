# qlip

A clipboard history manager for Wayland, inspired by KDE's Klipper and designed for
tens of thousands of entries. It targets KDE Plasma 6 and 5.27. See [DESIGN.md](DESIGN.md)
for the full design and roadmap.

**Status:** milestone M1. The daemon and command-line client work; the QML popup (M2)
and Lua scripting (M4) are not built yet.

## Build

```sh
cargo build --release
```

This builds `target/release/qlipd` (the daemon) and `target/release/qlip` (the CLI).

## Run

```sh
qlipd &              # or install data/qlipd.service as a systemd user unit
qlip list            # recent history: ID, kind, age, preview
qlip list -q ssh     # substring search
qlip list -c         # copies only, without mouse selections (-s: only selections)
qlip pick            # choose with fzf (or $QLIP_PICKER; it can call "$QLIP_BIN" get ID) and copy
qlip copy 42         # put entry 42 back on the clipboard
qlip get 42          # print it
qlip pin 42 / qlip delete 42 / qlip clear
qlip pause / qlip resume
qlip stats
qlip watch           # stream history changes as JSON lines
```

To open the picker with a shortcut, add a KDE custom shortcut
(System Settings → Shortcuts → Add New → Command) that runs, for example:
`konsole --separate -e qlip pick`.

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
ignore_primary    = false    # don't record mouse selections
ignore_images     = false
prevent_empty     = true     # restore the clipboard when its owner app exits
skip_whitespace   = true
primary_settle_ms = 400      # a mouse selection must stay unchanged this long
primary_merge_secs = 10      # an adjusted selection replaces the previous one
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
