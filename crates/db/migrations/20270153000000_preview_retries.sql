-- Try again on a file seek previews couldn't be made for
-- (scanning.md#background-work): kept from when it's asked until what came
-- of it is known, and then what that was, so Activity → Tasks' failure row
-- and the copy's Seek previews say so in place rather than forgetting the
-- failure. One a set; kept 30 days after it ended, as runs are, and gone
-- with the last file that has its fingerprint.
CREATE TABLE preview_retries (
    -- The set's key, as `previews` has it.
    fingerprint BLOB NOT NULL,
    size        INTEGER NOT NULL,
    -- The file it was asked for.
    file        BLOB NOT NULL,
    -- When it first failed, why (a `previews.error_code`) and the
    -- transcoder's words: the failure's row keeps them, however often it's
    -- tried again.
    failed      INTEGER NOT NULL,
    error_code  TEXT NOT NULL,
    error       TEXT NOT NULL,
    -- When Try again was last asked (milliseconds since 1970).
    asked       INTEGER NOT NULL,
    -- When what came of it was known, and what: `made`, or `failed` again
    -- (the new reason is the set's in `previews`). NULL while it's tried.
    ended       INTEGER,
    outcome     TEXT CHECK (outcome IN ('made', 'failed')),
    -- While it's tried: the failure as it stood when Try again was asked
    -- (when, why, the words) and the try before (its file, when it was
    -- asked and what came of it), put back as they were if this one comes
    -- to nothing (skipped: offline, the transcoder away).
    before_file    BLOB,
    before_asked   INTEGER,
    before_made    INTEGER,
    before_code    TEXT,
    before_error   TEXT,
    before_ended   INTEGER,
    before_outcome TEXT CHECK (before_outcome IN ('made', 'failed')),
    PRIMARY KEY (fingerprint, size)
) WITHOUT ROWID;

-- A run that only tried an item again (one file's seek previews, asked for
-- by Try again) isn't listed in Activity → Tasks' Past runs: the item's own
-- row says what came of it. Its numbers still count.
ALTER TABLE job_runs ADD COLUMN tried_again INTEGER NOT NULL DEFAULT 0 CHECK (tried_again IN (0, 1));
