-- The `live` part, recordings (live.md#recordings): programs matched to
-- works, the recordings folder, recording rules, and the schedule they
-- make, with what each recording became. Works, copies and wants are the
-- catalog's: their ids here are plain columns.

-- The work a program is of (catalog.md#works), where matching found one;
-- `matched` is the refresh it was last tried in, so a program the guide
-- changes is tried again.
ALTER TABLE live_programs ADD COLUMN work_id BLOB;
ALTER TABLE live_programs ADD COLUMN matched INTEGER NOT NULL DEFAULT 0;

-- Where recordings are written; null for `recordings` in the data folder.
ALTER TABLE live_settings ADD COLUMN recordings_folder TEXT;

-- Recording rules: each a profile's, recording into one of its libraries.
CREATE TABLE live_rules (
    id BLOB PRIMARY KEY NOT NULL,           -- UUIDv7
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    library_id BLOB NOT NULL,               -- the catalog's: where copies go
    kind TEXT NOT NULL,                     -- 'program', 'series', 'new', 'movie'
    title TEXT NOT NULL,                    -- the program's or series' title, as the guide had it
    -- What it records: a series by the guide's series id, else by its
    -- title's match key; one program or movie by its key across airings.
    series_id TEXT,
    title_key TEXT NOT NULL,
    program_key TEXT,
    -- The airing it was made from: tried first.
    channel_id BLOB,
    start INTEGER,
    -- A series only on this channel; null for any channel.
    only_channel BLOB,
    padding_before INTEGER NOT NULL DEFAULT 0, -- ms
    padding_after INTEGER NOT NULL DEFAULT 0,  -- ms
    keep TEXT NOT NULL DEFAULT 'all',       -- 'all', 'latest', 'watched'
    keep_count INTEGER,                     -- for 'latest'
    priority INTEGER NOT NULL DEFAULT 0,    -- -2 lowest to 2 highest; 0 normal
    created INTEGER NOT NULL
) STRICT;
CREATE INDEX live_rules_profile ON live_rules (profile_id);

-- Recordings: what the rules want to record, scheduled ahead from the
-- guide, and what each became.
CREATE TABLE live_recordings (
    id BLOB PRIMARY KEY NOT NULL,           -- UUIDv7
    rule_id BLOB REFERENCES live_rules (id) ON DELETE SET NULL,
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    library_id BLOB NOT NULL,
    program_key TEXT NOT NULL,
    -- The catalog's work and the want the rule made of it.
    work_id BLOB,
    want_id BLOB,
    -- The airing: its channel and program, and the times recorded, padding
    -- included (ms since 1970).
    channel_id BLOB NOT NULL,
    channel_name TEXT NOT NULL,
    program_start INTEGER NOT NULL,
    program_stop INTEGER NOT NULL,
    start INTEGER NOT NULL,
    stop INTEGER NOT NULL,
    title TEXT NOT NULL,
    subtitle TEXT,
    description TEXT,
    season INTEGER,
    episode INTEGER,
    year INTEGER,
    -- 'scheduled', 'conflict' (it won't get a connection), 'recording',
    -- 'recorded', 'missed', 'failed', 'canceled', 'deleted'.
    state TEXT NOT NULL,
    -- Why it was missed, failed or is in conflict: an i18n key's last part.
    reason TEXT,
    -- The recordings that took its connections, as JSON ids.
    conflicts TEXT NOT NULL DEFAULT '[]',
    -- Another recording of the same work, which records it for both.
    shares BLOB,
    -- The airing it was moved from by a conflict.
    moved_from INTEGER,
    -- Its feed failed and part of it is missing.
    incomplete INTEGER NOT NULL DEFAULT 0,
    -- The file while it records (in the folder's `.partial`), then where
    -- it was imported, with the catalog's copy.
    path TEXT,
    size INTEGER,
    copy_id BLOB,
    started INTEGER,
    ended INTEGER,
    created INTEGER NOT NULL
) STRICT;
CREATE INDEX live_recordings_rule ON live_recordings (rule_id, program_key);
CREATE INDEX live_recordings_state ON live_recordings (state, start);
CREATE INDEX live_recordings_profile ON live_recordings (profile_id, start);
CREATE INDEX live_recordings_work ON live_recordings (work_id) WHERE work_id IS NOT NULL;

-- A series rule finds its airings by title or by the guide's series id.
CREATE INDEX live_programs_title ON live_programs (title COLLATE NOCASE);
CREATE INDEX live_programs_series ON live_programs (series_id) WHERE series_id IS NOT NULL;
