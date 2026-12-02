-- The `jobs` part (overview.md#work-and-the-scheduler): what background
-- work did, for Activity → Tasks (web.md#activity). A row per run of a
-- job: one handler's go at it, from start to end, so a backlog that stops
-- at quiet hours' end and goes on the next night is two runs. Kept 30
-- days, pruned by History's daily prune. Times are milliseconds since 1970.
CREATE TABLE job_runs (
    id BLOB PRIMARY KEY NOT NULL,      -- UUIDv7
    job_id BLOB NOT NULL,              -- the queue's job it was a run of
    kind TEXT NOT NULL,
    subject TEXT NOT NULL,
    class INTEGER NOT NULL CHECK (class BETWEEN 1 AND 5),
    started INTEGER NOT NULL,
    ended INTEGER NOT NULL,
    -- finished; stopped (to go on later, `stopped_for` says why); waiting
    -- (it can't go on until what it needs comes); failed (to try again);
    -- gave_up (failed for good); canceled.
    outcome TEXT NOT NULL
        CHECK (outcome IN ('finished', 'stopped', 'waiting', 'failed', 'gave_up', 'canceled')),
    -- For `stopped`: quiet_hours (they ended), playback (something
    -- started playing) or asked (by the queue, for a job that goes first,
    -- or as the server stopped).
    stopped_for TEXT CHECK (stopped_for IN ('quiet_hours', 'playback', 'asked')),
    -- Items done, failed and left for later, as the job counted them
    -- (files probed, sets of seek previews made); 0 when it doesn't count.
    done INTEGER NOT NULL DEFAULT 0,
    failed INTEGER NOT NULL DEFAULT 0,
    skipped INTEGER NOT NULL DEFAULT 0,
    -- A short line on what it did, from the job; NULL when it says none.
    summary TEXT,
    -- For `failed` and `gave_up`, why.
    error TEXT
) WITHOUT ROWID;

-- History, newest first, and by kind; pruning by when runs ended.
CREATE INDEX job_runs_by_end ON job_runs (ended, id);
CREATE INDEX job_runs_by_kind ON job_runs (kind, ended, id);
-- Failures only: runs that failed, and runs with items that failed (a
-- backup that couldn't be made, a set of seek previews).
CREATE INDEX job_runs_failures ON job_runs (ended, id) WHERE outcome IN ('failed', 'gave_up') OR failed > 0;

-- Runs that found nothing to do (a frequent check with no work) aren't
-- kept as runs: each kind's last such check is.
CREATE TABLE job_kind_checks (
    kind TEXT PRIMARY KEY NOT NULL,
    last_checked INTEGER NOT NULL
) WITHOUT ROWID;
