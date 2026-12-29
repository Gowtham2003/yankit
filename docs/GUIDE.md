# yankit guide

Everything yankit can do, in detail. What it is and how to install it: [README](../README.md).

- [Commands](#commands)
  - [Pasting](#pasting)
  - [Popup keys](#popup-keys)
  - [Tags](#tags)
  - [A key for one entry](#a-key-for-one-entry)
  - [Templates](#templates)
  - [Look](#look)
  - [Encrypting the history](#encrypting-the-history)
  - [Locked entries](#locked-entries)
  - [Hidden groups](#hidden-groups)
  - [Export and import](#export-and-import)
  - [Coming from Klipper](#coming-from-klipper)
  - [From `install.sh` to a package](#from-installsh-to-a-package)
- [Configuration](#configuration)
  - [Highlights and sync](#highlights-and-sync)
  - [Actions](#actions)
  - [Temporary copies](#temporary-copies)
  - [Text that is never saved](#text-that-is-never-saved)
  - [Finding images by their text](#finding-images-by-their-text)
  - [QR codes in images](#qr-codes-in-images)
  - [Lua scripts](#lua-scripts)

## Commands

```sh
yankit toggle          # open/close the popup (starts yankit-ui on first use)
yankit manager         # history manager window: multi-select, bulk pin/delete, stats, import
yankit settings        # settings window
yankit list            # recent history: ID, kind, age, preview
yankit list -q ssh     # substring search
yankit list --similar -q clipbord   # if little is found, also what matches but for a typo
yankit list --pins-first   # in the order the popup shows them
yankit list -q '@yesterday ssh'   # copied or used then (see below); or --when yesterday
yankit list -s         # only mouse selections, if you enabled them (-c: only copies)
yankit pick            # choose with fzf (or $YANKIT_PICKER; it can call "$YANKIT_BIN" get ID) and copy
yankit copy 42         # put entry 42 back on the clipboard
yankit copy 42 --plain   # only the text, without formatting
yankit copy 42 43 44   # join them in this order into a new entry (--separator ', ')
yankit sequence --last 3 # paste the last 3 copies one after another (or give ids)
yankit copy 42 --as md   # as a file to paste into a folder, mail or chat: txt, html, md or png
yankit save 42 notes.md   # save it as a file; the ending says as what
yankit once            # the next copy is not saved (--clear 30s also empties the clipboard after it)
yankit get 42          # print it
yankit pin 42 43 / yankit unpin 42   # pinned entries survive `clear` and history limits
yankit move-pin 42 up    # or down, top, bottom
yankit tag work 42 43 / yankit untag work 42   # tagged entries are kept too
yankit tags / yankit list --tag work
yankit delete 42 / yankit clear   # clear keeps entries you pinned, tagged or noted (--all removes them too)
yankit undo            # bring back what was deleted last, within a minute
yankit edit 42         # change the text in $VISUAL/$EDITOR
yankit edit 42 --text 'new text'   # or set it directly; `--text -` reads stdin
yankit diff 42 43      # what differs between the texts of two entries (-w: ignore spaces)
yankit lock 42 -n Bank   # encrypt it with a password; only the name stays readable (see below)
yankit unlock 42 / yankit locks   # undo that / state, password, open and close
yankit hide 42 43 -g Home   # move them into a hidden group (see below); `yankit unhide` moves them back
yankit groups / yankit list --group Home   # the hidden groups, after the password
yankit actions 42      # actions that apply to entry 42 (ID and name)
yankit run 42 'Join lines'         # run one, by ID or name
yankit import-klipper  # import Klipper's history (see below)
yankit add "some text"   # add an entry yourself; or pipe into it, or no text for $EDITOR
yankit add --file a.png --pin --tag work   # --copy also puts it on the clipboard
yankit list --regex -q '^error: .*\d{3}'   # `^` and `$` match at every line
yankit note 42 "staging database"   # a note about entry 42; it also protects the entry
yankit pause / yankit resume   # a pause also survives a restart
yankit pause --for 10m       # resumes by itself
yankit stats
yankit watch           # stream history changes as JSON lines
```

`yankit edit` replaces the entry with a new one that has the edited text. A pin is kept,
and if the entry was on the clipboard, the new text is copied. For the editor, the text
goes through a private temporary file (mode 0600, in `$XDG_RUNTIME_DIR`) that is deleted
afterwards.

Built-in actions are `builtin:open` (open a link or file with its default app),
`builtin:trim`, `builtin:join-lines`, `builtin:upper` and `builtin:lower`. The text
actions copy their result as a new entry, and are only listed when they would change
the text. Add your own with `[[actions]]` (see Configuration).

On KDE, set the key that opens the popup under *Settings → Shortcut*, or with
`yankit shortcut Meta+V`. If another program has the key (Meta+V is Klipper's), yankit says so and
takes it only with *Replace* or `--replace`; the other program gets it back when you change or
remove yankit's shortcut. On other desktops, bind a key to `yankit toggle` in their settings.

### Pasting

With *Settings → Pasting* (or `yankit config set paste.enabled true`), choosing an entry also pastes it
into the window you came from; Ctrl+Enter only copies. It is off by default and needs KDE Plasma 6.8
or later. yankit sends Shift+Insert, which most programs and terminals understand; `paste.keys` can
also be `ctrl+v` or `ctrl+shift+v`. Turn `paste.multiline` off to only copy text of several lines,
which some terminals would run. While pasting is on, any program running as you can ask yankit to paste.

### Popup keys

| Key | Action |
|---|---|
| type | search |
| ↑ ↓ / Ctrl+J Ctrl+K, PgUp PgDn | move |
| Enter / click | copy and close; with pasting on, paste |
| Ctrl+Enter | copy and close, never paste |
| Shift+Enter | copy to the primary selection |
| Alt+Enter | like Enter, but only the text, without its formatting |
| Ctrl+Shift+Enter | paste in order: this entry and all newer ones, oldest first (see below) |
| Ctrl+1…9 | copy item 1…9 |
| Tab / Shift+Tab, Alt+1…8 | switch filter (All, Text, Links, Code, Images, Files, Colors, Pinned) |
| Ctrl+Tab / Ctrl+Shift+Tab | switch tag (see [Tags](#tags)) |
| Ctrl+P | pin / unpin |
| Alt+↑ / Alt+↓ | move a pinned entry (not while searching) |
| Ctrl+T | add or remove tags; type `#work` in the search to find them |
| Del (at the end of the search text) | delete entry; Ctrl+Z brings it back for a few seconds |
| Ctrl+N | write a new entry (Ctrl+S saves, Ctrl+Enter saves and copies) |
| Ctrl+Shift+N | write a note about the entry; search finds it too |
| Ctrl+R | search with a regular expression ([Rust syntax](https://docs.rs/regex/latest/regex/#syntax)); case is ignored unless it starts with `(?-i)` |
| Ctrl+L | lock the entry, or rename or unlock a locked one (see [Locked entries](#locked-entries)) |
| Ctrl+G | show the hidden groups, or close them again (see [Hidden groups](#hidden-groups)) |
| Ctrl+Shift+G | hide the entry in a group |
| Ctrl+I | do not save the next copy, or do so after all (see [Temporary copies](#temporary-copies)) |
| Ctrl+, | open the settings |
| Esc | clear the search, then close |

If a search finds little or nothing, entries with almost the same words follow under *Similar*: "clipbord" finds
"clipboard". One wrong, missing, extra or swapped letter is forgiven in words of 4 to 7 letters, two in longer
ones. Numbers, words with other signs, and shorter words must match exactly.

The manager has the same keys for pins and plain text (also Ctrl+Shift+C). With several entries
selected, *Copy as one* or Ctrl+C joins their texts, one per line and oldest first, into a new entry.

With two entries selected, *Compare* or Ctrl+D shows their texts side by side, the older one on the left, with
the words that differ highlighted. Alt+↓ and Alt+↑ jump between the differences.

**Dragging** an entry out of the popup or the manager drops it into another window: text as text, images and
files as files. In the manager, several selected entries go together. If the window does not take it, the popup
comes back.

**Other forms:** *Actions* (Ctrl+O) also copies formatted text as Markdown, a table (CSV or from a spreadsheet),
XML or INI as JSON, or an entry as a `.md`, `.html`, `.txt` or `.png` file; *Save as…* saves it where you want.
The files that yankit makes to be pasted or dropped are in memory, readable only by you, and gone after a day,
after 19 newer ones, when you delete the entry, or when you log out. So paste them soon.

**Deleting** can be undone for a minute with *Undo* or Ctrl+Z in the manager, also after clearing the
history. Until then the entries are only in yankitd's memory, so a restart ends it.

**Search by time** with `@today`, `@yesterday`, `@week`, `@month`, `@mon`, `@3h`, `@3d`, `@2w`, `@2026-12`,
`@2026-12-24`, or a range such as `@mon..wed`, together with other words. It finds what you copied or used
then. The manager has a menu for it.

**Pasting in order** fills forms: copy the values one after another, open the popup, go to the first
one you copied and press Ctrl+Shift+Enter. Each Ctrl+V then pastes the next value. Copying anything
else ends it. In the manager, select entries and use *Paste in order*. yankit goes on when a program reads
the clipboard, so leave about half a second between pastes; a program that reads the clipboard without
pasting skips an entry. `yankit sequence` tells how many are left, `yankit sequence --next` goes on by hand.
The manager has the same key when several entries are selected.

### Tags

Ctrl+T gives an entry tags, in the popup and the manager. As soon as there is one, a row with all tags appears under
the kinds, the most used first. Click a tag to see only its entries, and again to see all; Ctrl+Tab and
Ctrl+Shift+Tab go through them. A tag and a kind work together: `#work` and *Links* show the links tagged `work`.
In the search, `#work` finds them too. In the terminal, `yankit tags` lists the tags and
`yankit list --tag work` shows one.

Entries that you tagged are kept by `clear` and history limits.

### A key for one entry

On KDE, *Shortcut* in the manager's preview (or `yankit shortcut Meta+1 --entry 42`) sets a key that pastes
that entry into the window you are in, without opening yankit. If pasting is off, it only copies the entry. A
[template](#templates) that asks something opens the popup for the answers. `yankit shortcut --list` shows all
of them. Entries with a key are kept by `clear` and history limits.

### Templates

A template is a text with fields that are filled in each time you use it:

```
Hello {{ask:Name}},
your appointment is on {{date:%d.%m.%Y}} at {{ask:Time=10:00}}.
```

| Field | Filled with |
|---|---|
| `{{date}}`, `{{time}}` | today as `2026-12-25`, now as `14:30` |
| `{{date:%A, %d %B}}` | the same in [your format](https://docs.rs/chrono/latest/chrono/format/strftime/index.html); names are in English |
| `{{clipboard}}` | the text on the clipboard |
| `{{ask:Name}}`, `{{ask:Name=default}}` | what you type; the same name is asked once |

Write one with Ctrl+N and click *Use as a template*, or give any entry the tag `template` (Ctrl+T).
Without the tag nothing is ever filled in, so code with `{{…}}` is safe. The preview shows the result.
Enter asks the questions, then copies or pastes it as a new entry; the template stays as it is. Type
`#template` in the search to see all of them.

```sh
yankit add --tag template 'Hello {{ask:Name}}'
yankit fill 42 --set Name=Ada      # a terminal asks for what is missing
yankit fill 42 --set Name=Ada --paste
```

`{{clipboard}}` is refused if yankit did not save what is on the clipboard, such as a password. *Copy as
one*, *Paste in order* and `yankit copy` use a template's text as it is written.

### Look

Pinned entries are shown above the others, in the order you pinned them; the popup shows the
first five (`ui.pins_shown`) and still opens with your latest copy selected. Search results are
one list, newest first. Turn it off with *Pinned entries on top* in the settings, or
`yankit config set ui.pins_on_top false`.

While recording is paused, a pause icon in the system tray says so. Click it to open the history,
middle-click to resume. `ui.tray` can also be `always` or `never`. GNOME shows tray icons only
with an extension.

Style, colors and icons are separate settings, and any combination works. Pick them on the
settings page (Appearance), with `yankit config set ui.style plasma`, or in `config.toml`;
open windows change at once.

| `[ui] style` | |
|---|---|
| `auto` (default) | `plasma` in a KDE session, otherwise `material` |
| `plasma` | compact, framed, small corners |
| `material` | roomy, very round, Material 3 shapes |
| `glass` | translucent over a blurred background; nearly opaque where there is no blur (it needs KWindowSystem 6 and KWin's Blur effect) |

| `[ui] palette` | |
|---|---|
| `auto` (default) | your theme file if you have one; otherwise `system` with the Plasma style (and with Glass on KDE), or Caelestia's scheme / `builtin` with Material |
| `system` | Plasma's color scheme and accent color, light or dark |
| `scheme` | a theme file: `$YANKIT_THEME`, `~/.config/yankit/theme.json`, or Caelestia's `~/.local/state/caelestia/scheme.json` |
| `builtin` | yankit's own dark palette |

| `[ui] icons` | |
|---|---|
| `auto` (default) | `system` with the Plasma style, otherwise `phosphor` |
| `system` | your desktop's icon theme |
| `phosphor` | the bundled [Phosphor](https://phosphoricons.com) icons (MIT, `crates/yankit-ui/icons/phosphor`) |

Theme files hold Material 3 color roles: flat maps
(`{"primary": "#aac7ff", "onSurface": "#e2e2e9", …}`) and matugen JSON output both work.
An edited theme file is picked up the next time the popup opens.

The preview (Ctrl+Space) shows text copied from web pages and documents with its headings, lists,
tables and colors; switch to *Plain* there, or for good with `ui.preview_format`. Pictures, styles
and addresses are removed first, so looking at an entry never contacts a website.

### Encrypting the history

Off by default. Switch it on under *Settings → Privacy* or with `yankit encryption enable`. The key is
kept in KWallet or GNOME Keyring, and you get a **recovery key**: save it outside the computer, as
nobody can open the history without one of the two.

- It protects a stolen disk and copies of your files. Programs running as you can still read the
  history, and what scripts save is not covered. Disk encryption (LUKS) protects everything.
- If the password store is locked, yankit keeps new copies in memory (up to 64 MiB) and opens the
  history by itself once it is unlocked. `yankit encryption unlock` asks for it at once, and
  `yankit encryption unlock --recovery` takes the recovery key.
- The old, unencrypted history stays until you delete it. `yankit encryption` lists such files.

### Locked entries

Ctrl+L in the popup or the manager, or `yankit lock`, encrypts single entries with a password of your own. The list
and the search then only know the name you give. The first time you choose the password, which is one for all
locked entries, and get a recovery key.

- Copying, pasting or showing a locked entry asks for the password. It is asked for again 5 minutes after the last
  use (*Settings → Privacy*, or `privacy.relock_after`), when the screen locks, when the computer sleeps, and after
  `yankit locks close`.
- A copy of a locked entry is marked as a secret and leaves the clipboard after 45 seconds.
- `yankit clear` and the history limits keep locked entries. Exports leave them out.
- **Without the password and the recovery key, the content is lost.** `yankit locks password --recovery` sets a new
  password with the key.
- Backups made before you locked an entry still have its content, and so may the SSD.

This works with or without the encryption of the whole history above.

### Hidden groups

A hidden group is a named set of entries that nobody sees without your password: not in the list, the search, the
tags, the numbers, exports or scripts. Use one for things that others who use your account should not find.

- **Hide:** Ctrl+Shift+G in the popup, *Hide…* in the manager, or `yankit hide`. Choose a group or name a new one. The
  password is the one for [locked entries](#locked-entries), and the recovery key opens both.
- **See:** Ctrl+G, or the lock at the top of the manager, asks for the password. The groups then appear before the tags.
  Click one, or go there with Ctrl+Tab. Their entries are only there, not under *All*. Ctrl+G closes them again, and
  they close by themselves like locked entries: 5 minutes after the last use, when the screen locks, and so on.
- **Use:** hidden entries can be read, copied, pasted, moved and deleted. To change one, move it back to the history first
  (*Actions*, Ctrl+O). A copy is marked as a secret and leaves the clipboard after 45 seconds.
- The manager can rename and remove the group in view. Removing it moves its entries back, or deletes them if you say so.
- `yankit clear` and the history limits do not touch hidden entries.

What to know:

- An entry with a [shortcut](#a-key-for-one-entry) cannot be hidden, as the system settings show it.
- Copying the same text again makes a normal entry that everyone sees.
- **An export leaves hidden groups out.** To have them in a backup, copy `~/.local/share/yankit` while yankitd is stopped.
- Backups made before you hid an entry still have it. That includes `yankit.db.v1-backup`, which yankit 0.2 makes
  next to the history when it first opens one of 0.1. Delete that file once all is well.
- Whoever uses your account can still delete yankit's files, and can find out from them that something is hidden. The
  content and the names stay encrypted.

### Export and import

```sh
yankit export history.yankit               # everything, with pins, tags and notes
yankit export work.yankit --tag work       # or --pinned
yankit import --dry-run history.yankit     # only says what would happen
yankit import history.yankit               # on this or another computer
yankit export - | age -p > history.age   # encrypted, with age
age -d history.age | yankit import -
```

The manager has *Export…* and *Import…* for this. **An export is not encrypted**, even if your history
is: anyone who has the file can read it.

Importing only adds. Entries you have already are merged: they get the pins, tags and notes from the
file. What does not fit in the history limits is left out, starting with the oldest, and entries you had
are never removed for it. Your rules for text that is never saved apply. A damaged file changes nothing.

The file is a normal tar archive with JSON lists. Settings and scripts are not in it.

### Coming from Klipper

`yankit import-klipper` reads Klipper's history from `~/.local/share/klipper` (or a
directory, `history3.sqlite` or `history2.lst` given as an argument) and adds it to
yankit. Klipper's files are only read, never changed. Plasma 6.3 and later keep the history
in `history3.sqlite`: timestamps and stars (as pins) are imported too. Plasma 5 and
Plasma 6.0–6.2 use `history2.lst`, which has no timestamps, so those entries get the
file's modification time and keep their order. Entries already in yankit are merged
rather than duplicated. The usual filters and size limits apply, so some entries may be
skipped. Klipper entries that do not fit in history limits such as `max_entries` and `max_age`
are left out, oldest first; the command prints how many were imported, merged, skipped and left out.
Entries you had in yankit are never removed for them.

Klipper also keeps clipboard history and re-offers the clipboard. yankit handles Klipper's
re-offers, but running only one of them avoids duplicate work. To use yankit alone, remove
the Clipboard widget from the system tray.

### From `install.sh` to a package

What `./install.sh` put in your home folder comes before the package. So install the package, then remove the copy;
your history and settings stay:

```sh
systemctl --user disable --now yankitd
rm ~/.local/bin/yankit ~/.local/bin/yankitd ~/.local/bin/yankit-ui
rm -f ~/.config/systemd/user/yankitd.service
systemctl --user daemon-reload
systemctl --user enable --now yankitd
```

yankit then lets your shortcuts run the new program, which takes a few seconds. Version 0.1.0 does not do that yet, and
the keys do nothing. There, set them again:

```sh
rm -f ~/.local/share/applications/com.gowthamg.yankit.desktop
kbuildsycoca6
yankit shortcut --clear
yankit shortcut Meta+V      # your key; also set the keys of single entries again
```

## Configuration

`~/.config/yankit/config.toml` (every key is optional):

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
sync              = "off"    # "to_selection" or "both"; see below
```

Changes apply without a restart. Change settings on the manager's settings page
(`yankit settings`, or ⚙ / Ctrl+, in the popup and in `yankit manager`; edits apply with Apply / Ctrl+S) or with
`yankit config`. Both edit the file in place and keep your comments:

```sh
yankit config                              # effective settings (JSON; sizes in bytes, max_age in seconds)
yankit config set history.max_age 30d
yankit config set history.sync to_selection
yankit config reset history.max_age        # remove the key: back to the default
```

After editing the file by hand, run `yankit config reload` (or `systemctl --user reload
yankitd`, which sends it `SIGHUP`). An invalid file is refused and the current settings stay;
at startup an invalid file (for example a bad `regex`) stops yankitd.

### Highlights and sync

Text you highlight with the mouse (the primary selection) is **not recorded** unless you
set `ignore_primary = false`. `sync` only decides whether the clipboard and the
selection follow each other:

- `"off"` (default): they are independent.
- `"to_selection"`: copying also sets the selection, so middle-click pastes your last
  copy. This includes entries you copy from yankit.
- `"both"`: also, highlighting text replaces the clipboard (Klipper's "synchronize").
  The highlighted text is still **not recorded** in the history unless
  `ignore_primary = false`.

Sync needs a compositor that lets yankit set the primary selection.

### Actions

Each `[[actions]]` table adds an action to `yankit actions` / `yankit run`:

```toml
# "#1234" → the issue URL, copied to the clipboard
[[actions]]
name    = "Open issue URL"
regex   = '^#?\d+$'
command = 'printf "https://github.com/me/project/issues/%%s" "${YANKIT_TEXT#\#}"'
output  = "copy"

# Open the text in an editor
[[actions]]
name    = "Open in Kate"
kinds   = ["text", "code"]
command = "kate --stdin"
```

- `name`: shown in the list; `yankit run` accepts it instead of the ID (`config:0`,
  `config:1`, … in file order).
- `regex` (optional): offered only when the entry's text matches somewhere (Rust
  regex syntax; anchor it with `^…$` to match the whole text).
- `kinds` (optional): offered only for these kinds (`text`, `url`, `code`, `color`,
  `image`, `files`, `other`). An action with `kinds` and no `regex` can apply to
  entries without text, such as images.
- `command`: run with `sh -c`. The entry's text is on stdin and in `$YANKIT_TEXT`, and its
  ID in `$YANKIT_ID` (so `yankit get "$YANKIT_ID" --mime image/png` works). `%s` stands for
  the text as one word, bare or inside `"…"` or `'…'`; copied text can never run as
  shell code. `%%` is a literal `%`, so write `%%s` for a literal `%s` (for example in
  `printf`). Text over 100 KiB is only on stdin: `$YANKIT_TEXT` and `%s` are then not
  available (Linux limits each environment string to 128 KiB).
- `output`: `"ignore"` (default) starts the command and leaves it running.
  `"copy"` waits up to 30 s and stores its output as a new entry, then copies it. One
  trailing newline is removed. A non-zero exit, empty output, or output larger than
  `max_text_size` is reported as an error; on a timeout the whole command (pipelines
  included) is stopped.

Data lives in `~/.local/share/yankit/` (`yankit.db`, plus `blobs/` for large items).
Clipboard content that a password manager marks as secret (`x-kde-passwordManagerHint`)
is never stored.

### Temporary copies

Ctrl+I or the crossed-out eye in the popup, *Skip next copy* in the manager, or `yankit once` keep the next copy
(within a minute) out of the history. You can paste it as usual. Until then the popup and the manager say so, and
the tray icon shows (unless you turned it off). Give `yankit once` a key in your desktop's shortcut settings if you
need it often.

*Settings → Privacy → Empty the clipboard after a copy* (`yankit config set privacy.clear_after 5m`) removes each
copy from the clipboard after that time, unless you copied something else meanwhile. The history keeps the
entry, and the mouse selection is left alone.

### Text that is never saved

Copies whose text matches one of your rules are not saved, not shown to scripts and not synced to the
mouse selection. They stay on the clipboard, so you can paste them as usual. Add rules under
*Settings → Privacy* or in `config.toml`:

```toml
[privacy]
ignore_text = [
  '^gh[pousr]_\w+$',                       # GitHub tokens
  '^-----BEGIN [A-Z ]*PRIVATE KEY-----',
  '(?i)confidential',                      # anywhere, in upper or lower case
]
```

Rules are regular expressions (Rust syntax). `^` and `$` stand for the start and end of the text,
without the spaces and line breaks around it. Entries you saved earlier are kept, and `yankit add` and
editing save text even if it matches.

### Finding images by their text

yankit can read the text in images, so that searching for a word finds the screenshot that shows it. This
is off by default and needs [Tesseract](https://github.com/tesseract-ocr/tesseract), which yankit does not
require: without it, everything else works.

```sh
sudo pacman -S tesseract tesseract-data-eng   # Arch
sudo apt install tesseract-ocr                # Debian, Ubuntu
```

Then turn on *Settings → Images → Find the text in images*. No restart is needed. Images are read on
this computer, in the background and one at a time, also the ones you copied earlier. The preview shows
the text, with *Copy text*. `yankit get ID --image-text` prints it, and `yankit stats` shows how many images
are left.

```toml
[ocr]
enabled = true
languages = ["eng", "deu"]   # each one is a package, such as tesseract-data-deu or tesseract-ocr-deu
# command = ["my-reader", "{languages}"]   # another program: image on stdin, text on stdout
```

Small letters, photos and busy backgrounds are often read wrongly. Text that matches a rule under
[Text that is never saved](#text-that-is-never-saved), as a whole, a line or a word, is not stored; the
image itself is.

### QR codes in images

yankit reads the QR codes in copied images: the preview shows the link or text with *Copy* and *Open*, and the
search finds it. `yankit get ID --qr` prints it. It never opens a link by itself. To turn it off, use *Settings
→ Images → Read QR codes* or `yankit config set qr.enabled false`.

### Lua scripts

Scripts are `*.lua` files in `~/.config/yankit/scripts/`, loaded again whenever they change. They can look at every new copy
before it is saved, and add actions to the Ctrl+O menu. Start from the ones in
[`scripts/examples`](../scripts/examples):

```sh
mkdir -p ~/.config/yankit/scripts
cp scripts/examples/strip-tracking.lua ~/.config/yankit/scripts/
yankit scripts         # what is loaded, and any errors
```

```lua
-- Runs for every copy. Change e.text, return yankit.DROP to not save it, or do nothing.
yankit.on("capture", function(e)
  if e.kind == "url" then e.text = yankit.url.strip_tracking(e.text) end
end)

-- Shown for matching entries. `match` is a regex or a function; leave it out for any text.
yankit.action {
  name  = "Pretty-print JSON",
  match = function(e) return e:looks_like("json") end,
  run   = function(e) yankit.set_clipboard(yankit.json.pretty(e.text)) end,
}
```

| | |
|---|---|
| Entry fields | `id` (nil in capture hooks), `kind`, `text`, `mimes`, `source_url`, `created_at` (ms), `pinned`, `tags` |
| `e.note` | your note about the entry, or nil |
| `e:get(mime)` | another version of the entry, such as `"text/html"` or `"image/*"`; nil if there is none |
| `e:tag(name)` | tag the entry. Tags added in capture hooks do not protect it from history limits and `clear`; other tags do |
| `e:looks_like(what)` | `"json"`, `"url"`, `"email"`, `"path"` or `"color"` |
| `yankit.action` fields | `name`, `run`, and optionally `match` and `kinds` (such as `{"image"}`) |
| `yankit.set_clipboard(text)` | save `text` as a new entry and copy it (not in capture hooks). Also takes several versions: `{["text/plain"] = ..., ["text/html"] = ...}` |
| `yankit.fs` | `read`, `write`, `append`, `remove`, `list`, `path`: files in the script's own folder, up to 64 MiB. Needs `fs` |
| `yankit.on(event, fn)` | `"capture"`, `"activate"` (an entry was copied from the history) or `"startup"` |
| `yankit.every(seconds, fn)` | run `fn` again and again |
| `yankit.notify(title, body)` | desktop notification, at most 10 a minute |
| `yankit.store` | `get(key)`, `set(key, value)`: data that survives restarts, up to 1 MiB per script |
| `yankit.spawn({"prog", "arg", input = "stdin"}, fn)` | run a program; `fn(result, err)` gets `ok`, `code`, `stdout`, `stderr`. Needs `exec` |
| `yankit.http.get(url, fn)`, `.post(url, {body = "", headers = {}}, fn)` | `fn(response, err)` gets `ok`, `status`, `body`. Needs `net` |
| `yankit.json` | `decode`, `encode`, `pretty`, `null` |
| `yankit.url` | `parse` (scheme, host, port, path, query, fragment), `strip_tracking` |
| `yankit.log` | `info`, `warn`, `error` (also `print`): yankitd's log |

A capture hook changes what yankit saves, not the clipboard itself: pasting right away still
gives the original. Changed text is saved as plain text only.

Scripts can only run programs, use the network or keep files if you allow it in
`config.toml`. A script with `exec` can do anything you can, so read it first:

```toml
[scripts."open-in-mpv.lua"]
capabilities = ["exec"]        # "exec": yankit.spawn, "net": yankit.http, "fs": yankit.fs
```

The manager's Settings page (`yankit settings`) shows all scripts with their errors, and has
buttons for these permissions.

Without `fn`, a program started by `yankit.spawn` keeps running on its own; with it, the
program has a time limit. A capture hook gets 50 ms, everything else
500 ms, and each script 64 MiB of memory. A hook or timer that fails three times in a row is
turned off, and so is a script that does not stop (you get a notification); `yankit config reload` turns them on again.
`yankit config set scripts.enabled false` turns all scripts off.
