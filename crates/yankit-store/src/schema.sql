-- The layout of a new database. A change also needs a step that upgrades older
-- ones (upgrade-*.sql); see docs/MAINTAINING.md. `pin_pos` stays last in `entries`.
BEGIN;
CREATE TABLE entries (
  id            INTEGER PRIMARY KEY,
  hash          BLOB    NOT NULL UNIQUE,
  kind          TEXT    NOT NULL,
  preview       TEXT    NOT NULL,
  source_url    TEXT,
  origin        INTEGER NOT NULL,
  size_bytes    INTEGER NOT NULL,
  created_at    INTEGER NOT NULL,
  last_used_at  INTEGER NOT NULL,
  use_count     INTEGER NOT NULL DEFAULT 0,
  pinned        INTEGER NOT NULL DEFAULT 0,
  pin_pos       INTEGER -- orders the pinned entries; NULL if not pinned
);
CREATE INDEX entries_recent ON entries(last_used_at DESC, id DESC);
CREATE INDEX entries_kind   ON entries(kind, last_used_at DESC);
CREATE INDEX entries_pinned ON entries(pinned, last_used_at DESC, id DESC);

CREATE TABLE representations (
  entry_id   INTEGER NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
  mime       TEXT    NOT NULL,
  data       BLOB, -- small contents
  blob_hash  TEXT, -- large ones: the name of the file in blobs/
  PRIMARY KEY (entry_id, mime)
);
CREATE INDEX representations_blob ON representations(blob_hash) WHERE blob_hash IS NOT NULL;

-- Searched text; rowid = entries.id.
CREATE VIRTUAL TABLE entries_fts USING fts5(content, tokenize = 'trigram');

CREATE TABLE entry_tags (
  entry_id   INTEGER NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
  tag        TEXT    NOT NULL,
  auto       INTEGER NOT NULL DEFAULT 0, -- added by a capture hook
  PRIMARY KEY (entry_id, tag)
) WITHOUT ROWID;
CREATE INDEX entry_tags_tag ON entry_tags(tag, entry_id);

CREATE TABLE entry_notes (
  entry_id    INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
  note        TEXT    NOT NULL,
  updated_at  INTEGER NOT NULL
);

-- Text read in images.
CREATE TABLE entry_image_text (
  entry_id    INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
  text        TEXT, -- NULL if it could not be read
  engine      TEXT    NOT NULL, -- the command that read it
  updated_at  INTEGER NOT NULL
);

-- QR codes in images.
CREATE TABLE entry_codes (
  entry_id    INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
  codes       TEXT    NOT NULL, -- a JSON list
  version     INTEGER NOT NULL, -- of the reader
  updated_at  INTEGER NOT NULL
);

-- Global shortcuts that paste an entry.
CREATE TABLE entry_keys (
  entry_id    INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
  slot        TEXT    NOT NULL UNIQUE, -- the name KDE knows it by
  key         TEXT    NOT NULL
);

-- Entries whose content is encrypted; see vault.rs. Their name is `preview`.
CREATE TABLE entry_locks (
  entry_id    INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE
);

-- The key of the locked entries, encrypted with the password. One row or none.
CREATE TABLE vault (
  id          INTEGER PRIMARY KEY CHECK (id = 1),
  salt        BLOB    NOT NULL,
  memory_kib  INTEGER NOT NULL, -- the cost of trying a password (Argon2id)
  passes      INTEGER NOT NULL,
  key         BLOB    NOT NULL,
  key_check   TEXT    NOT NULL
);

-- Hidden groups and their entries; see hidden.rs. All but the ids is encrypted
-- with the vault's key, and which entry is in which group, too.
CREATE TABLE hidden_groups (
  id          INTEGER PRIMARY KEY,
  uid         BLOB    NOT NULL UNIQUE,
  name        BLOB    NOT NULL
);
CREATE TABLE hidden_entries (
  id          INTEGER PRIMARY KEY,
  uid         BLOB    NOT NULL UNIQUE,
  head        BLOB    NOT NULL, -- all but the content
  data        BLOB    NOT NULL  -- the content, in all its formats
);

PRAGMA user_version = 2;
COMMIT;
