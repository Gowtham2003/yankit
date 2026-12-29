-- From version 1 (yankit 0.1) to 2: hidden groups. The same tables are in schema.sql.
BEGIN;
CREATE TABLE hidden_groups (
  id          INTEGER PRIMARY KEY,
  uid         BLOB    NOT NULL UNIQUE,
  name        BLOB    NOT NULL
);
CREATE TABLE hidden_entries (
  id          INTEGER PRIMARY KEY,
  uid         BLOB    NOT NULL UNIQUE,
  head        BLOB    NOT NULL,
  data        BLOB    NOT NULL
);
PRAGMA user_version = 2;
COMMIT;
