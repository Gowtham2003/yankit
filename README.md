# yankit

A clipboard history for Wayland, made for KDE Plasma. It keeps what you copy, so that you can find it, organize it
and use it again, even among tens of thousands of entries.

![The popup, with recent copies on the left and a preview of the selected code on the right](docs/images/popup.webp)

- **Finds it again:** search by words, tag, day (`@yesterday`) or regular expression. Small typos are forgiven. It also
  reads QR codes and, with Tesseract, the text in images.
- **All kinds of copies:** formatted text, links, code, images, files and colors, with a preview.
- **Pastes the way you need:** as plain text, as a file, several entries as one, or one after another into a form.
- **Keeps order:** pins, tags, notes, and templates that ask for what is missing.
- **Private:** it never saves what password managers mark as secret, nor what matches your own rules. Single entries or
  the whole history can be encrypted, and a group of entries can be hidden behind a password. yankit itself never uses
  the network.
- **Extensible:** a command for everything, your own actions, and Lua scripts that only get the permissions you give.

It is new, and not many people have used it yet. [Reports](https://github.com/Gowtham2003/yankit/issues) of what does
not work are welcome. What is in each version: [CHANGELOG.md](CHANGELOG.md).

## Why yankit?

The main inspiration is Klipper, Plasma's own clipboard history. I used it for almost 7 years, from KDE Plasma 5 to 6,
and it is a great, simple clipboard manager. In time, I needed more than that at work:

- **Finding older copies:** I had to hover from one page of entries to the next until I found mine. Search also got slow
  on my work computer, with Plasma 5.
- **Filtering by kind,** such as only links, code or images.
- **Scripts, and a safe way to handle secrets.**

yankit is my attempt to add these. If you need none of them, Klipper is still a good choice.

## Does it work on my desktop?

| Desktop | |
|---|---|
| KDE Plasma 6 (Wayland) | yes; pasting into windows by itself needs Plasma 6.8 |
| KDE Plasma 5.27 (Wayland) | yes, but the popup is a normal window where LayerShellQt for Qt 6 is missing, as on Ubuntu 24.04 |
| Sway, Hyprland and others with `ext-data-control` or `wlr-data-control` | it should, but nobody has tested it. Bind a key to `yankit toggle` yourself |
| GNOME | no: it does not let programs watch the clipboard |
| X11 sessions | no |

`echo $XDG_SESSION_TYPE` tells whether your session is `wayland` or `x11`.

## Install

### Arch Linux

From the [AUR](https://aur.archlinux.org/packages/yankit), with a helper such as `yay` or `paru`:

```sh
yay -S yankit
```

Or without one:

```sh
sudo pacman -S --needed base-devel git
git clone https://aur.archlinux.org/yankit.git
cd yankit
makepkg -si
```

### Debian 13, Ubuntu 24.04 and 26.04

Download the package for your release from [Releases](https://github.com/Gowtham2003/yankit/releases) (x86-64), then:

```sh
sudo apt install ./yankit_0.2.0+debian13_amd64.deb   # the name of your file, with ./ before it
```

Do not use `dpkg -i`: it does not install the libraries that yankit needs. If you did, `sudo apt install -f` repairs it.

### From source

You need Rust 1.89 or newer, a C++ compiler, OpenSSL, and the development files of Qt 6 (Base and Declarative; also
its Svg and Wayland modules to run it). LayerShellQt for Qt 6 is optional and shows the popup above other windows.

```sh
git clone https://github.com/Gowtham2003/yankit
cd yankit
./install.sh         # builds, and installs into ~/.local/bin; or ./install.sh DIR
```

Then install the service, once:

```sh
mkdir -p ~/.config/systemd/user
sed 's|/usr/bin/|%h/.local/bin/|' data/yankitd.service > ~/.config/systemd/user/yankitd.service
systemctl --user daemon-reload
```

To update, run `git pull` and `./install.sh` again. It restarts yankit for you. How to build the packages is in
[docs/MAINTAINING.md](docs/MAINTAINING.md).

## First steps

1. Start recording, now and at every login. Nothing is saved before that:
   ```sh
   systemctl --user enable --now yankitd
   ```
2. Set the key that opens the popup: `yankit settings`, or `yankit shortcut Meta+V`. Meta+V belongs to Klipper, Plasma's
   own clipboard history; add `--replace` to take it over.
3. Copy something, press the key, type to search, and press Enter to copy the entry again.

If you used Klipper, `yankit import-klipper` takes over its history.

| In the popup | |
|---|---|
| Enter, Alt+Enter | copy the entry, or only its text without formatting |
| Tab | show only text, links, code, images, … |
| Ctrl+Space | show or hide the preview |
| Ctrl+P, Ctrl+T, Ctrl+L | pin, tag, lock |
| Ctrl+G, Ctrl+Shift+G | show the hidden groups, hide an entry in one |
| Ctrl+O | actions, such as opening a link or copying it as Markdown |
| Del, Ctrl+Z | delete, undo |

If something does not work, `journalctl --user -u yankitd` shows what yankit has to say about it.

## More to see

Previews, a search that forgives typos, and a template pasted into a mail (pasting needs Plasma 6.8, and is off until you
turn it on):

![Recording: the popup shows a picture and code, finds a note despite a typo, and fills in a template](docs/images/demo.webp)

The manager (`yankit manager`) edits, tags, compares and cleans up many entries at once:

![The manager window, with the list of entries and the preview of an image](docs/images/manager.webp)

Three styles, in light and dark, with the colors of your desktop or your own:

![The popup in the styles Plasma, Material and Glass](docs/images/styles.webp)

**The [guide](docs/GUIDE.md) explains everything**, for example:
[all keys](docs/GUIDE.md#popup-keys) ·
[commands](docs/GUIDE.md#commands) ·
[pasting](docs/GUIDE.md#pasting) ·
[templates](docs/GUIDE.md#templates) ·
[locked entries](docs/GUIDE.md#locked-entries) ·
[hidden groups](docs/GUIDE.md#hidden-groups) ·
[encryption](docs/GUIDE.md#encrypting-the-history) ·
[look](docs/GUIDE.md#look) ·
[settings](docs/GUIDE.md#configuration) ·
[Lua scripts](docs/GUIDE.md#lua-scripts)

## Development

`yankitd` watches the clipboard and keeps the history. The windows and the `yankit` command are its clients, over a
Unix socket (`$XDG_RUNTIME_DIR/yankit.sock`, JSON-RPC, one message per line), so other programs can be, too.

| Crate | |
|---|---|
| `yankitd` | the daemon: recording, actions, pasting, shortcuts, tray icon |
| `yankit-wayland` | reads and sets the clipboard (`ext-data-control` or `wlr-data-control`) |
| `yankit-store` | the history: SQLite with full-text search, large items as files, encryption |
| `yankit-proto` | the messages between them; its source describes every method |
| `yankit-lua` | Lua scripts and their permissions |
| `yankit-cli`, `yankit-ui` | the `yankit` command, and the popup and manager (Qt Quick) |

```sh
cargo test --workspace
cargo run -p yankit-wayland --example watch -- --keep   # log raw clipboard events
RUST_LOG=yankitd=debug cargo run -p yankitd -- --data-dir /tmp/yankit-dev
```

Testing safely, packaging, releasing and known traps: [docs/MAINTAINING.md](docs/MAINTAINING.md).

## License

Copyright (C) 2026 Gowtham2003

yankit is free software: you can redistribute it and/or modify it under the terms of the GNU General
Public License as published by the Free Software Foundation, either version 3 of the License, or (at
your option) any later version. It comes without any warranty. See [LICENSE](LICENSE).

The bundled Phosphor icons are under the MIT license (`crates/yankit-ui/icons/phosphor/LICENSE`).
