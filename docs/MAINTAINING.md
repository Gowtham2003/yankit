# Maintaining qlip

What is easy to forget or was learned the hard way. How to use qlip, and what its parts are, is in the
[README](../README.md).

## Before a commit

```sh
cargo test --workspace --no-fail-fast
cargo clippy --workspace --all-targets --target-dir target/clippy
```

- A new QML file must be listed in `crates/qlip-ui/build.rs`. Icons in `crates/qlip-ui/icons/phosphor`
  are found by themselves, but need a name in `ThemeIcon.qml`.
- Do not move a cargo target folder: cxx-qt keeps absolute paths in it, and the next build fails with
  "Could not create symlink". `cargo clean -p cxx-qt -p cxx-qt-lib -p qlip-ui` repairs it.
- The script tests have real time limits. "out of time" on a very busy computer is not a bug: run
  them again alone.

## Trying changes safely

Never test with your own history or clipboard. For the daemon and the commands:

```sh
export QLIP_SOCKET=/tmp/qlip-dev.sock
target/debug/qlipd --no-wayland --data-dir /tmp/qlip-dev --config /tmp/qlip-dev.toml &
target/debug/qlip add hello
```

For the clipboard and the windows, use a KWin that nobody sees. Save this as a script and start it
with `dbus-run-session --config-file=bus.conf bash session.sh`:

```sh
export XDG_RUNTIME_DIR=$(mktemp -d) XDG_CONFIG_HOME=$(mktemp -d) XDG_DATA_HOME=$(mktemp -d)
unset DISPLAY WAYLAND_DISPLAY QLIP_SOCKET
kwin_wayland --virtual --width 1000 --height 760 --no-lockscreen --no-global-shortcuts --socket wl-test & kwin=$!
until [ -S "$XDG_RUNTIME_DIR/wl-test" ]; do sleep 0.1; done
export WAYLAND_DISPLAY=wl-test QT_QPA_PLATFORM=wayland QT_FORCE_STDERR_LOGGING=1
target/debug/qlipd & daemon=$!
sleep 1
echo copied | wl-copy; sleep 1; target/debug/qlip list
timeout 5 target/debug/qlip-ui --show
kill $daemon $kwin
```

`bus.conf` is a bus that starts no services. With the normal one, the installed KWallet or GNOME
Keyring would open your real passwords:

```xml
<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
```

- `cargo run -p qlip-wayland --example press -- 29+47` presses keys there (codes from
  `linux/input-event-codes.h`; this is Ctrl+V).
- `QT_QPA_PLATFORM=offscreen` is enough to see whether a window loads.
- That a process runs does not mean its window works: read its messages.

## Things that must stay as they are

- **The history belongs to the user.** Nothing deletes entries except the user and the limits they set.
  - **Until the first release** the database stays version 1. A change goes into
    `crates/qlip-store/src/schema.sql`; there are no upgrade steps. qlip cannot tell an older layout from the
    new one then, so upgrade your own database by hand *before* installing: stop `qlipd`, copy `qlip.db`, and
    run the same change with `sqlite3`.
  - **From the first release on** a change raises `SCHEMA_VERSION`, upgrades older databases, and keeps a
    backup, with a test from the old version. The commit before "Database: one
    layout" has the code that did this.
- **What `ingest::prepare` hashes** decides what counts as the same entry. Changing it makes
  duplicates of what users already have. That is why `strip_tags` stays although `html.rs` is better.
- **Copied content is untrusted.** Show it as `Text.PlainText`, or escape it. The UI never loads
  anything from the network.
- **The app ID** `io.github.gowtham2003.qlip` is also in the KDE shortcut and in the key of an encrypted
  history. The QML module is still called `dev.qlip`; users never see that.
- **Paste in order** can only see that the clipboard was read, not that it was pasted. The times
  (`SEQUENCE_*` in `daemon.rs`) are a compromise: longer ones miss fast pastes, and Qt programs do not
  read the same clipboard twice; shorter ones take Klipper's reading for a paste.

## Older Qt

Ubuntu 24.04 has Qt 6.4 and Plasma 5.27. Newer things must be optional:

- Older Qt reserves words such as `long`, `char`, `int` and `final`: they cannot be names in QML. This finds such
  errors without a full build (no output is good):
  `docker run --rm -v "$PWD/crates/qlip-ui/qml:/q:ro" qlip-deb-build:ubuntu24.04 sh -c 'for f in /q/*.qml; do
  /usr/lib/qt6/libexec/qmlcachegen --only-bytecode -o /tmp/o $f; done'`
- `QtQuick.Effects` came with Qt 6.5. It is only in `CardShadow.qml`, loaded when the overlay needs it.
- Before 6.5, Qt does not look for modules in `qrc:/qt/qml`; `qlip_prepare_engine` adds it. Without that,
  `Theme` is not a singleton, and the popup never appears.
- LayerShellQt for Qt 6 is missing there, so the popup is a normal window (`PlainPopup.qml`).

## Packages

**Arch:** `packaging/aur`. The name is `qlip-clipboard`, because `qlip` in the AUR is another program.

**Debian and Ubuntu:** `packaging/deb/build.sh`, with Docker running (`sudo systemctl start docker`).

- One package for each release: the one for Ubuntu 26.04 depends on its exact Qt version, and has to be
  built again if that changes.
- Packages can only be built on the release itself. A binary from Arch needs a newer OpenSSL.
- A new release: add it to the list in `build.sh`. The build needs Rust 1.89, which comes from rustup.
- A new QML import may need a `qml6-module-…` package in `debian/control`. Nothing finds that
  automatically: install the package in a clean container (`docker run --rm -it -v "$PWD/target/deb:/debs"
  debian:13`) with `apt install --no-install-recommends` and start the popup and the manager. The build
  images do not show it, they have more installed.
- To run KWin in a container, copy `kwin_wayland` to another folder first (Docker forbids the privilege
  the original asks for), but keep its name: KWin checks it.
- "Temporary failure in name resolution" in a running container: the network changed. Start a new one.
- The build folders in `target/deb` and the images take about 11 GB. The images are on the system drive;
  `docker rmi qlip-deb-build:debian13` (and the others) removes them.

## Releasing a version

1. Raise the version in `Cargo.toml` and run `cargo check`, so that `Cargo.lock` follows: the packages are
   built with `--locked`.
2. The same version in `packaging/aur/PKGBUILD` (`pkgver`, and `pkgrel=1`), and a new entry at the top of
   `packaging/deb/debian/changelog`. Describe what changed in `CHANGELOG.md`.
3. Tests and lints, then `packaging/deb/build.sh`, and try the packages in clean containers.
4. Commit, tag `vX.Y.Z`, push both. The recipe downloads the source of that tag from GitHub.
   Copy the section of `CHANGELOG.md` into the release there, and add the packages.
5. In `packaging/aur`: `updpkgsums`, `makepkg --printsrcinfo > .SRCINFO`, build once with `makepkg`, then push
   both files and `qlip-clipboard.install` to the AUR.

Never give out two different builds with the same version: `apt` and `pacman` would not see an update.

## Not tested yet

On a real desktop, with a person watching:

- Debian or Ubuntu with Plasma: login, `systemctl --user enable --now qlipd`, setting the shortcut
- Plasma 5.27 at all, except KWin 5.27 in a container
- Paste, and paste in order, in Firefox, Chromium, LibreOffice, GTK and X11 programs, with Klipper running
- Encryption with the keyring of a real login
- Processors other than x86-64
