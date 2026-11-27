-- The `playback` part: Activity's History and the dashboard's numbers
-- (specs/web.md#activity, specs/ops.md#history-and-the-dashboards-numbers).
-- Times are milliseconds since 1970.

-- A play, as History shows it: `history` was made with the catalog and
-- never written until now. A session that replaces another on the same
-- work and device (a step in quality, another track) carries its play on.
ALTER TABLE history ADD COLUMN device_id BLOB;
-- The device and app as they were named when it played ("Living Room
-- Apple TV", "Swiftfin" "1.3"), and what kind: `browser`, `jellyfin`,
-- `cast` or `airplay`.
ALTER TABLE history ADD COLUMN device_kind TEXT NOT NULL DEFAULT 'browser';
ALTER TABLE history ADD COLUMN app TEXT NOT NULL DEFAULT '';
ALTER TABLE history ADD COLUMN app_version TEXT NOT NULL DEFAULT '';
-- How it played, as playback's methods: `direct`, `remux`, `audio`,
-- `transcode`. The last one it played with.
ALTER TABLE history ADD COLUMN method TEXT NOT NULL DEFAULT 'direct';
-- The library the copy is in, as it was when it played; a library
-- removed since leaves its plays with none.
ALTER TABLE history ADD COLUMN library_id BLOB;
-- How long the copy is, for where it stopped as a share.
ALTER TABLE history ADD COLUMN duration INTEGER;
-- When it ended; NULL while it plays. A play left open by a server that
-- stopped without ending it is closed at the next start, at `updated`.
ALTER TABLE history ADD COLUMN ended INTEGER;
ALTER TABLE history ADD COLUMN updated INTEGER NOT NULL DEFAULT 0;

-- Pruning, by when plays ended (the catalog's indexes have them by start,
-- by profile and by work).
CREATE INDEX history_by_end ON history (ended);

-- The devices plays are on, as the app that asked to play named them,
-- written as each play is asked for: what History's rows say.
CREATE TABLE play_devices (
    id BLOB PRIMARY KEY NOT NULL,          -- playback's id for the device
    kind TEXT NOT NULL,                    -- browser, jellyfin, cast, airplay
    name TEXT NOT NULL,
    app TEXT NOT NULL DEFAULT '',
    app_version TEXT NOT NULL DEFAULT '',
    seen INTEGER NOT NULL
);

-- How long plays are kept: 3, 12 or 24 months, or NULL for good. One
-- row; none is a year.
CREATE TABLE history_settings (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    keep_months INTEGER CHECK (keep_months IS NULL OR keep_months IN (3, 12, 24))
);

-- The server's numbers, a row a minute, kept 30 days for the dashboard:
-- the averages of its 10-second samples, and the most at once in it.
CREATE TABLE server_minutes (
    minute INTEGER PRIMARY KEY NOT NULL,   -- the minute's start
    cpu_computer REAL NOT NULL,            -- 0 to 100, a share of every core
    cpu_bosh REAL NOT NULL,
    memory_used INTEGER NOT NULL,          -- bytes
    memory_total INTEGER NOT NULL,
    memory_bosh INTEGER NOT NULL,
    streams INTEGER NOT NULL,              -- sessions through the transcoder, at most
    video INTEGER NOT NULL,                -- of them converting video, at most
    hardware INTEGER NOT NULL              -- of those, with the hardware, at most
) WITHOUT ROWID;
