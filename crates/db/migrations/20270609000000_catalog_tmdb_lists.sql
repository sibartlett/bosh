-- Discover split in two (RQ9, built in RQ10): Requests' rows of titles
-- that aren't here (catalog.md#requests-rows), and Home's Because you
-- watched and Coming soon (catalog.md#because-you-watched-and-coming-soon),
-- which are worked out on each visit.
--
-- TMDB's three lists stay, kept for the day as before (`tmdb_lists`, its
-- `tmdb_list_entries`); the libraries' own lists (highly rated, the
-- genres, the network and the studio) go, with when they were worked out.
CREATE TABLE tmdb_list_entries (
    -- `trending`, `popular` or `upcoming`.
    list              TEXT NOT NULL,
    position          INTEGER NOT NULL,
    -- `movie` or `show`, and TMDB's id.
    kind              TEXT NOT NULL CHECK (kind IN ('movie', 'show')),
    tmdb              TEXT NOT NULL,
    -- An upcoming film's release, YYYY-MM-DD.
    date              TEXT,
    PRIMARY KEY (list, position)
) WITHOUT ROWID;

CREATE INDEX tmdb_list_entries_by_title ON tmdb_list_entries (kind, tmdb);

INSERT INTO tmdb_list_entries (list, position, kind, tmdb, date)
    SELECT list, position, kind, tmdb, date FROM discover_entries
    WHERE list IN ('trending', 'popular', 'upcoming') AND tmdb IS NOT NULL;

-- When TMDB's lists were last fetched, and last asked for (fetched or
-- not), ms since 1970: one row.
CREATE TABLE tmdb_lists (
    id                INTEGER PRIMARY KEY CHECK (id = 0),
    fetched           INTEGER,
    asked             INTEGER
);

INSERT INTO tmdb_lists (id, fetched, asked) SELECT 0, fetched, asked FROM discover_state WHERE id = 0;
INSERT INTO tmdb_lists (id) SELECT 0 WHERE NOT EXISTS (SELECT 1 FROM tmdb_lists);

DROP VIEW titles_held;
DROP TABLE discover_entries;
DROP TABLE discover_lists;
DROP TABLE discover_state;

-- The titles that aren't here something holds, so they aren't forgotten
-- while it does: one place to add a holder to (not_here.rs).
CREATE VIEW titles_held (kind, tmdb) AS
    SELECT kind, tmdb FROM my_list_titles
    UNION ALL SELECT kind, tmdb FROM person_titles
    UNION ALL SELECT kind, tmdb FROM tmdb_list_entries;

-- The job that fetches them is `tmdb.lists` now, not `discover.lists`.
UPDATE jobs SET kind = 'tmdb.lists' WHERE kind = 'discover.lists';
UPDATE job_runs SET kind = 'tmdb.lists' WHERE kind = 'discover.lists';
UPDATE job_kinds_paused SET kind = 'tmdb.lists' WHERE kind = 'discover.lists';
UPDATE job_kind_checks SET kind = 'tmdb.lists' WHERE kind = 'discover.lists';
UPDATE job_kind_check_days SET kind = 'tmdb.lists' WHERE kind = 'discover.lists';
UPDATE schedule_runs SET name = 'tmdb.lists' WHERE name = 'discover.lists';

-- What each request asks for that can be watched, to tell whether a
-- profile has watched it all (automation.md#the-api): a film itself, or
-- every episode of the seasons asked for. A whole show, and a show's
-- coming episodes, have none: they're never all watched.
CREATE VIEW request_works (request_id, work_id) AS
    SELECT q.id, q.work_id FROM requests q JOIN works w ON w.id = q.work_id AND w.kind = 'movie'
    UNION ALL
    SELECT q.id, e.id FROM requests q
        JOIN works e ON e.root_id = q.work_id AND e.kind = 'episode'
        LEFT JOIN episode_numbers n ON n.work_id = e.id AND n."order" = 'aired'
        LEFT JOIN works s ON s.id = e.parent_id AND s.kind = 'season'
    WHERE q.episodes = 'seasons'
      AND coalesce(n.season, s."index") IN (SELECT value FROM json_each(q.seasons));

-- Top Unwatched starts on Home after Recently Added (catalog.md#built-in-
-- collections): each movie and show library's that isn't on Home yet goes
-- there once, after its library's Recently Added (or last, with that off
-- Home), and the rows are numbered again in order. Home holds at most 50
-- rows (catalog's ROWS_AT_MOST: keep the two alike), so none goes past
-- them; with too little room, those whose Recently Added is higher first.
WITH adding (id, library_id, nth) AS (
    SELECT t.id, t.library_id,
           row_number() OVER (ORDER BY (SELECT min(r.home_position) FROM collections r
                                        WHERE r.library_id = t.library_id AND r.builtin = 'recently_added')
                                       IS NULL,
                                       (SELECT min(r.home_position) FROM collections r
                                        WHERE r.library_id = t.library_id AND r.builtin = 'recently_added'),
                                       t.id)
    FROM collections t JOIN libraries l ON l.id = t.library_id
    WHERE t.builtin = 'top_unwatched' AND t.home_position IS NULL AND l.kind IN ('movies', 'shows')
),
placed (id, at) AS (
    SELECT id, CAST(home_position AS REAL) FROM collections WHERE home_position IS NOT NULL
    UNION ALL
    SELECT a.id, coalesce(
               (SELECT r.home_position + 0.5 FROM collections r
                WHERE r.library_id = a.library_id AND r.builtin = 'recently_added' AND r.home_position IS NOT NULL
                ORDER BY r.home_position LIMIT 1),
               (SELECT coalesce(max(home_position), 0) + 1 FROM collections))
    FROM adding a
    WHERE a.nth <= 50 - (SELECT count(*) FROM collections WHERE home_position IS NOT NULL)
),
numbered (id, n) AS (SELECT id, row_number() OVER (ORDER BY at, id) FROM placed)
UPDATE collections SET home_position = (SELECT n FROM numbered WHERE numbered.id = collections.id)
WHERE id IN (SELECT id FROM numbered);
