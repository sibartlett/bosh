-- Discover's rows (catalog.md#discover): which titles each row may hold,
-- worked out once a day for the server, the same for everyone, so the page
-- doesn't come and go as titles do. A profile's Access, and what it has
-- watched, are applied to them on every visit.
--
-- A list is TMDB's (`trending`, `popular`, `upcoming`), by TMDB's ids in
-- its order, each matched to a work here by its id as it's read, else
-- shown as a title that isn't here (titles_not_here) to a profile shown
-- them; or the libraries' own (`top_rated`, `genre_1`, `genre_2`,
-- `network`, `studio`), by work.
CREATE TABLE discover_lists (
    list              TEXT PRIMARY KEY,
    -- What a library's list is of: its genre, network or studio.
    name              TEXT
) WITHOUT ROWID;

CREATE TABLE discover_entries (
    list              TEXT NOT NULL REFERENCES discover_lists (list) ON DELETE CASCADE,
    position          INTEGER NOT NULL,
    -- TMDB's: `movie` or `show`, and its id.
    kind              TEXT,
    tmdb              TEXT,
    -- The libraries' own.
    work_id           BLOB REFERENCES works (id) ON DELETE CASCADE,
    -- An upcoming film's release, YYYY-MM-DD.
    date              TEXT,
    PRIMARY KEY (list, position),
    CHECK ((tmdb IS NOT NULL AND kind IN ('movie', 'show')) <> (work_id IS NOT NULL))
) WITHOUT ROWID;

CREATE INDEX discover_entries_by_title ON discover_entries (kind, tmdb) WHERE tmdb IS NOT NULL;
CREATE INDEX discover_entries_by_work ON discover_entries (work_id) WHERE work_id IS NOT NULL;

-- The titles that aren't here something holds, so they aren't forgotten
-- while it does: one place to add a holder to (not_here.rs).
CREATE VIEW titles_held (kind, tmdb) AS
    SELECT kind, tmdb FROM my_list_titles
    UNION ALL SELECT kind, tmdb FROM person_titles
    UNION ALL SELECT kind, tmdb FROM discover_entries WHERE tmdb IS NOT NULL;

-- What a profile finished lately, for Because you watched and the shows
-- it follows, read on every visit.
CREATE INDEX work_states_by_last_watched ON work_states (profile_id, last_watched DESC)
    WHERE last_watched IS NOT NULL;

-- When the rows were last worked out, TMDB's lists last fetched, and last
-- asked for (fetched or not), ms since 1970: one row.
CREATE TABLE discover_state (
    id                INTEGER PRIMARY KEY CHECK (id = 0),
    worked_out        INTEGER,
    -- The libraries' movies and shows when their lists were worked out:
    -- their newest `added_seq`, and how many there were. One arrived since
    -- (found, matched, moved in) or gone works them out again within the
    -- hour.
    added_seq         INTEGER NOT NULL DEFAULT 0,
    held              INTEGER NOT NULL DEFAULT 0,
    fetched           INTEGER,
    asked             INTEGER
);

INSERT INTO discover_state (id) VALUES (0);
