-- The `catalog` part: seek previews (scanning.md#seek-previews), made in
-- the background for each video file once and kept by its fingerprint, so
-- files that share one share the set. The sheets themselves are files in
-- `generated/ab/{fingerprint}-{size}/previews/` (ops.md#the-data-folder); a row says what they are,
-- or why they couldn't be made.
CREATE TABLE previews (
    -- The file's fingerprint and size, as `files` has them.
    fingerprint       BLOB NOT NULL,
    size              INTEGER NOT NULL,
    -- The transcoder's `trickplay_version` when it was made or failed: a
    -- newer one makes them again.
    version           INTEGER NOT NULL,
    -- When it was made, or failed (milliseconds since 1970). The sheets'
    -- addresses carry it, so a set made again has new ones.
    made              INTEGER NOT NULL,
    -- One thumbnail's pixels, the time between thumbnails, a sheet's
    -- columns and rows, the thumbnails in all, and the sheets; NULL when
    -- it failed.
    width             INTEGER,
    height            INTEGER,
    interval_ms       INTEGER,
    columns           INTEGER,
    rows              INTEGER,
    count             INTEGER,
    sheets            INTEGER,
    -- The sheets' bytes on disk, as written (never estimated); 0 when it
    -- failed.
    bytes             INTEGER NOT NULL DEFAULT 0,
    -- Why it couldn't be made: `unreadable` (the transcoder couldn't read
    -- the video), `refused` (it wouldn't make them: no video, no length),
    -- `answer_unreadable`; and the transcoder's own words. NULL when made.
    error_code        TEXT,
    error             TEXT,
    -- The file it failed for, for the list of failures (any file with the
    -- fingerprint stands for it).
    failed_file       BLOB,
    PRIMARY KEY (fingerprint, size)
) WITHOUT ROWID;
CREATE INDEX previews_failed ON previews (made) WHERE error_code IS NOT NULL;
CREATE INDEX previews_by_time ON previews (made) WHERE error_code IS NULL;
