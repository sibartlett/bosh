-- The server's time zone (ops.md#the-servers-time-zone): an IANA name, set
-- in setup or Settings → Server. NULL follows the host's (`TZ`, else the
-- system's, else UTC).
CREATE TABLE server_time_zone (
    id    INTEGER PRIMARY KEY CHECK (id = 1),
    name  TEXT
);
INSERT INTO server_time_zone (id, name) VALUES (1, NULL);

-- How far setup's later steps got (web.md#first-run-setup), so setup
-- resumes from any browser: the step last open, those done and skipped (as
-- JSON arrays of step names), and whether it finished. No row is a server
-- set up before it was kept, or one with no account yet; a server that
-- already had an account counts as finished.
CREATE TABLE setup_progress (
    id        INTEGER PRIMARY KEY CHECK (id = 1),
    at        TEXT NOT NULL,
    done      TEXT NOT NULL,
    skipped   TEXT NOT NULL,
    finished  INTEGER NOT NULL
);
INSERT INTO setup_progress (id, at, done, skipped, finished)
    SELECT 1, 'server', '[]', '[]', 1 WHERE EXISTS (SELECT 1 FROM accounts);
