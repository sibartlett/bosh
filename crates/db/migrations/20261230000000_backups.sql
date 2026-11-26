-- The `backups` part: when backups run, where they go and how many are kept;
-- the server's keys sealed with the backup passphrase; and how each backup
-- went (specs/ops.md#backups). Times are milliseconds since 1970.

-- The settings. One row.
CREATE TABLE backup_settings (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    -- When the daily backup runs: minutes after midnight, UTC.
    daily_at    INTEGER NOT NULL DEFAULT 180,
    -- The folder backups go to; NULL for `backups/` in the data folder.
    folder      TEXT,
    -- How many daily backups are kept, and after them one a week for how
    -- many weeks.
    keep_daily  INTEGER NOT NULL DEFAULT 7,
    keep_weekly INTEGER NOT NULL DEFAULT 4
);
INSERT INTO backup_settings (id) VALUES (1);

-- `identity.key` and `secret.key`, sealed together (XChaCha20-Poly1305) with
-- a key derived from the backup passphrase (Argon2id); the passphrase
-- itself is never kept. One row, or none while there's no passphrase. Each
-- backup carries it with its copy of the database.
CREATE TABLE backup_keys (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    salt        BLOB NOT NULL,
    -- Argon2id's memory (KiB), passes and lanes.
    memory_kib  INTEGER NOT NULL,
    passes      INTEGER NOT NULL,
    lanes       INTEGER NOT NULL,
    nonce       BLOB NOT NULL,
    sealed      BLOB NOT NULL,
    -- A SHA-256 of the keys sealed, so a backup tells keys replaced since
    -- from these.
    fingerprint BLOB NOT NULL,
    set_at      INTEGER NOT NULL
);

-- Each backup made or tried, for the last good one and the failures. The
-- newest 50 are kept.
CREATE TABLE backup_runs (
    id      BLOB PRIMARY KEY NOT NULL,     -- UUIDv7
    at      INTEGER NOT NULL,
    -- daily, manual, before_upgrade, before_restore
    kind    TEXT NOT NULL,
    ok      INTEGER NOT NULL,
    -- The backup's file name when it worked; why it didn't when it failed.
    file    TEXT,
    error   TEXT
);
CREATE INDEX backup_runs_by_time ON backup_runs (at DESC);
