-- The `places` part: places for addresses (specs/ops.md#places-for-addresses).
-- Times are milliseconds since 1970. One row: off until an administrator
-- turns it on, in Settings → Network. No address and no place is kept:
-- each is looked up when an answer is made.
CREATE TABLE places_settings (
    id             INTEGER PRIMARY KEY CHECK (id = 1),
    places         INTEGER NOT NULL DEFAULT 0,       -- 0 or 1
    source         TEXT NOT NULL DEFAULT 'dbip'      -- DB-IP's list, downloaded, or a file on the server
                   CHECK (source IN ('dbip', 'file')),
    file           TEXT,                             -- the file's path, with 'file'
    month          TEXT,                             -- the downloaded list's month, 'YYYY-MM'
    updated        INTEGER,                          -- when it was swapped in
    failing_since  INTEGER,                          -- the first failed try since the last list came
    failure        TEXT,                             -- why the last try failed: a key the web client words
    next_try       INTEGER                           -- when to look again; none: at the next check
);
INSERT INTO places_settings (id) VALUES (1);
