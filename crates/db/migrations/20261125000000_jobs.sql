-- The `jobs` part: the durable queue and the scheduler's runs
-- (specs/overview.md#work-and-the-scheduler). Times are milliseconds since
-- 1970, as everywhere.

-- One row per job waiting or running: one step for one subject. A kind and
-- a subject are queued once; queuing them again raises the class, or, while
-- the job runs, marks it to run again after.
CREATE TABLE jobs (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    kind TEXT NOT NULL,                    -- what it does: 'scan.walk', 'metadata.identify'
    subject TEXT NOT NULL,                 -- what it's for: an id, a location's key
    class INTEGER NOT NULL,                -- 1 Waiting, 2 Live, 3 New, 4 Upkeep, 5 Idle
    soon INTEGER NOT NULL DEFAULT 0,       -- 1 when it's for what's likely to be watched soon
    queued INTEGER NOT NULL,               -- when it was queued: the oldest goes first
    class_since INTEGER NOT NULL,          -- when it reached its class: ageing counts from here
    not_before INTEGER NOT NULL DEFAULT 0, -- after a failure, when it may try again
    attempts INTEGER NOT NULL DEFAULT 0,   -- failures so far
    last_error TEXT,
    checkpoint BLOB,                       -- where a long job stopped, to go on from
    running INTEGER NOT NULL DEFAULT 0,
    again INTEGER NOT NULL DEFAULT 0,      -- queued again while it ran: it runs once more
    UNIQUE (kind, subject)
);

-- The order jobs are picked in: by class, what's watched soon, then oldest.
CREATE INDEX jobs_order ON jobs (class, soon DESC, queued) WHERE running = 0;

-- Kinds an administrator has paused: their jobs wait.
CREATE TABLE job_kinds_paused (
    kind TEXT PRIMARY KEY NOT NULL,
    since INTEGER NOT NULL
);

-- When each of the scheduler's runs last queued its job, so a run missed
-- while the server was off runs once after start.
CREATE TABLE schedule_runs (
    name TEXT PRIMARY KEY NOT NULL,
    last_run INTEGER NOT NULL
);
