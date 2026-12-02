-- The `jobs` part (overview.md#work-and-the-scheduler): what a run did,
-- item by item, and the checks that found nothing, by day, for Activity →
-- Tasks (web.md#activity).

-- The items a run named (the files it made seek previews for, or
-- couldn't), 500 of those done and 500 of those that failed at most, in the
-- order it named them. Pruned with their run.
CREATE TABLE job_run_items (
    run_id BLOB NOT NULL REFERENCES job_runs (id) ON DELETE CASCADE,
    item BLOB NOT NULL,                -- what it was: a file's id
    n INTEGER NOT NULL,                -- its place in the run's order
    error TEXT,                        -- why it couldn't be done; NULL for one done
    retried INTEGER NOT NULL DEFAULT 0 CHECK (retried IN (0, 1)), -- asked to try again since
    PRIMARY KEY (run_id, item)
) WITHOUT ROWID;

-- How many checks each kind made that found nothing to do, by the day
-- (its midnight in the server's time zone, milliseconds since 1970).
-- Pruned with the runs.
CREATE TABLE job_kind_check_days (
    kind TEXT NOT NULL,
    day INTEGER NOT NULL,
    checks INTEGER NOT NULL,
    PRIMARY KEY (kind, day)
) WITHOUT ROWID;
