# Changes

## Unreleased

- **Hidden groups:** put entries into a group that nobody sees without your password, not even its name (Ctrl+Shift+G
  hides an entry, Ctrl+G shows the groups; `yankit hide`, `unhide` and `groups`).
- Ctrl+Tab and Ctrl+Shift+Tab switch between tags.
- The history gets a new format when this version first opens it. A copy of the old one is kept next to it as
  `yankit.db.v1-backup`. yankit 0.1 cannot open the new one.

## 0.1.1

- The shortcuts still work after yankit has moved to another folder, as when a package replaces what `install.sh`
  installed. Until now they did nothing.

## 0.1.0

The first release: a clipboard history for Wayland, made for KDE Plasma 6 and usable with 5.27.

**Find and use what you copied**

- A popup with everything you copied: text, links, code, images, files and colors. Enter copies an entry, or
  pastes it into the window you came from, if you allow that.
- Search by words, regular expression, tag or day (`@yesterday`). It forgives small typos.
- Optionally finds images by the text in them (needs Tesseract), and reads QR codes.
- A preview with formatting, and dragging entries into other programs.
- Paste as plain text, as a file (txt, html, md, png), several entries as one, or one after another.

**Keep and organize**

- Pins, tags, notes and a key of its own for each entry.
- A manager window to edit, tag, compare and clean up many entries at once. Deletions can be undone for a minute.
- Templates with fields, such as the date or a question that is asked when you use them.
- Export and import, and the history of Klipper can be taken over.

**Privacy**

- What password managers mark as secret is never saved, nor what matches your own rules.
- Recording can be paused, or skipped for the next copy only.
- Single entries can be locked with a password, and the whole history can be encrypted.
- Everything stays on your computer: yankit itself never uses the network. Only scripts you allow to, and commands
  you set up yourself, can.

**Extend it**

- Everything also works from the command line with `yankit`.
- Own actions, and Lua scripts that change copies or add actions. Each script gets only the permissions you give.

**Good to know**

- Nothing is recorded until you start it: `systemctl --user enable --now yankitd`. Then set a key with
  `yankit settings`.
- There are packages for Debian 13, Ubuntu 24.04 and Ubuntu 26.04 (x86-64). Take the one for your release.
- Setting keys in yankit needs KDE Plasma, and pasting into windows Plasma 6.8 or newer. On Ubuntu 24.04 the popup
  is a normal window.
- If you lose both the password and the recovery key of locked entries, their content is gone.
- Not many people have used it yet. Please report what does not work.
