-- Moving in from Plex (moving-in.md), the moving-in part's tables. The
-- Plex token is never here: it's kept in memory only, for the move
-- (moving-in.md#security).

-- Each run of the move: the first, a catch-up (Move in again), each with
-- the choices it was started with, where it is, the backup made before it
-- and, once it ends, its report (kept a week).
CREATE TABLE moving_in_runs (
    id                BLOB PRIMARY KEY,
    -- first, catch_up
    kind              TEXT NOT NULL,
    -- running, stopped, finished
    state             TEXT NOT NULL,
    -- The step it's on, by name (backup, libraries, people, reading,
    -- finding, report; more as the move brings more).
    step              TEXT NOT NULL,
    -- The Plex server: its machine identifier, its name, and the address
    -- it's reached at.
    server_id         TEXT NOT NULL,
    server_name       TEXT NOT NULL,
    address           TEXT NOT NULL,
    -- The administrator moving in: their account and profile.
    account_id        BLOB NOT NULL,
    profile_id        BLOB NOT NULL,
    -- The choices, as the API took them, without PINs (their hashes only).
    choices           TEXT NOT NULL,
    -- The backup made before it: its file's name, once made.
    backup            TEXT,
    -- Why it stopped, as a code; NULL while it runs or when it finished.
    why               TEXT,
    -- Each step's progress and what it brought, as the API shows it.
    progress          TEXT NOT NULL DEFAULT '{}',
    -- What came over and what didn't, once it ended; cleared after a week.
    report            TEXT,
    started           INTEGER NOT NULL,
    ended             INTEGER
);
CREATE INDEX moving_in_runs_by_start ON moving_in_runs (started DESC);

-- What a run read of Plex's titles, to find each among the server's works:
-- by its files, then by its ids. Cleared once the run ends.
CREATE TABLE moving_in_titles (
    run_id            BLOB NOT NULL REFERENCES moving_in_runs (id) ON DELETE CASCADE,
    -- Plex's ratingKey.
    rating_key        TEXT NOT NULL,
    -- Plex's library section (its key).
    section           TEXT NOT NULL,
    -- movie, episode, track
    kind              TEXT NOT NULL,
    title             TEXT NOT NULL,
    year              INTEGER,
    -- Provider ids, as `provider:value` (tmdb, tvdb, imdb), in a JSON list;
    -- an episode's show's too.
    ids               TEXT NOT NULL DEFAULT '[]',
    show_ids          TEXT NOT NULL DEFAULT '[]',
    show_title        TEXT,
    season            INTEGER,
    episode           INTEGER,
    -- Its files as this server sees them (mapped), with their sizes:
    -- [[path, size], …].
    files             TEXT NOT NULL DEFAULT '[]',
    -- pending, found, not_found
    found             TEXT NOT NULL DEFAULT 'pending',
    -- file, ids: how it was found.
    how               TEXT,
    work_id           BLOB,
    copy_id           BLOB,
    PRIMARY KEY (run_id, rating_key)
) WITHOUT ROWID;
CREATE INDEX moving_in_titles_pending ON moving_in_titles (run_id, found);

-- Each person's watch state on Plex's titles, as read, until it's
-- brought: watched (how many times, and when last), a resume point, a
-- rating (1 to 10).
CREATE TABLE moving_in_states (
    run_id            BLOB NOT NULL REFERENCES moving_in_runs (id) ON DELETE CASCADE,
    rating_key        TEXT NOT NULL,
    -- The Plex user's id.
    person            TEXT NOT NULL,
    views             INTEGER NOT NULL DEFAULT 0,
    last_viewed       INTEGER,
    position          INTEGER,
    rating            INTEGER,
    brought           INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (run_id, rating_key, person)
) WITHOUT ROWID;
CREATE INDEX moving_in_states_by_person ON moving_in_states (run_id, person);

-- Who each Plex user became, so moving in again finds them again: per
-- Plex server, the user's id and the profile (and its account).
CREATE TABLE moving_in_people (
    server_id         TEXT NOT NULL,
    plex_user         TEXT NOT NULL,
    account_id        BLOB NOT NULL,
    profile_id        BLOB NOT NULL,
    PRIMARY KEY (server_id, plex_user)
) WITHOUT ROWID;

-- Which library each Plex library went into, so moving in again finds it.
CREATE TABLE moving_in_libraries (
    server_id         TEXT NOT NULL,
    section           TEXT NOT NULL,
    library_id        BLOB NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    PRIMARY KEY (server_id, section)
) WITHOUT ROWID;
