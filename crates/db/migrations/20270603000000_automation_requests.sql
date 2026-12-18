-- Requests through Radarr and Sonarr (automation.md#phase-7-requests-through-radarr-and-sonarr).

-- A want's progress while its copy is on its way: how much of its download
-- is done (0 to 1), and when the download client expects it done.
ALTER TABLE wants ADD COLUMN progress REAL;
ALTER TABLE wants ADD COLUMN done_at INTEGER;

-- A connection's wants by state; it covers the rule's own index.
DROP INDEX wants_by_rule;
CREATE INDEX wants_by_rule_state ON wants (rule_id, state) WHERE rule_id IS NOT NULL;

-- A profile's request: a movie, or a show's seasons, all of it or its
-- coming episodes, into a library. Its wants are the movie's, or the
-- show's episodes', shared with others who asked for them into the same
-- library (`want_requests`). One a profile, work and library: asking again
-- widens it. Its work has no foreign key: as the catalog merges works, it
-- follows the work its wants moved to (`requests_work_goes`).
CREATE TABLE requests (
    id                BLOB PRIMARY KEY,
    profile_id        BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    -- The movie or show asked for.
    work_id           BLOB NOT NULL,
    library_id        BLOB NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    -- The Radarr or Sonarr connection it was sent to: the library's import
    -- target then. No foreign key: one removed leaves it to be removed in
    -- Bosh alone.
    connection_id     BLOB NOT NULL,
    -- all (a movie, or the whole show), coming, seasons
    episodes          TEXT NOT NULL,
    -- With `seasons`: the season numbers, as a JSON array.
    seasons           TEXT,
    made              INTEGER NOT NULL,
    seq               INTEGER NOT NULL
);

CREATE UNIQUE INDEX requests_one ON requests (profile_id, work_id, library_id);

CREATE INDEX requests_by_work ON requests (work_id, library_id);

CREATE INDEX requests_by_library ON requests (library_id);

-- Which requests a want is for: its `by` is their profiles.
CREATE TABLE want_requests (
    want_id           BLOB NOT NULL REFERENCES wants (id) ON DELETE CASCADE,
    request_id        BLOB NOT NULL REFERENCES requests (id) ON DELETE CASCADE,
    PRIMARY KEY (want_id, request_id)
) WITHOUT ROWID;

CREATE INDEX want_requests_by_request ON want_requests (request_id, want_id);

-- What requests did to a Radarr or Sonarr title, so removing the last of
-- them undoes only that: whether a request added it (taken out once its last
-- want goes, while it has no file), and what it monitored before any request
-- (never unmonitored), as JSON: {"monitored": bool, "seasons": [n, ...]}.
-- Episodes Sonarr didn't list yet, to monitor once it does, as JSON
-- [[season, number], ...].
CREATE TABLE automation_titles (
    connection_id     BLOB NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    title_id          INTEGER NOT NULL,
    added             INTEGER NOT NULL CHECK (added IN (0, 1)),
    prior             TEXT NOT NULL DEFAULT '{}',
    pending           TEXT,
    PRIMARY KEY (connection_id, title_id)
) WITHOUT ROWID;

-- How far each connection's history has been read.
CREATE TABLE automation_reads (
    connection_id     BLOB PRIMARY KEY NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    history_since     INTEGER NOT NULL
) WITHOUT ROWID;

-- A request's work, when the catalog removes it: the work its wants' works
-- belong to now (a merge moves wants before the work goes: a movie's, or a
-- show's episodes', whose show is their root), placed in the request's
-- library; else the request goes with it. A profile's request that meets its
-- own of that work there gives it its wants and what it asked for, and goes.
CREATE TRIGGER requests_work_goes AFTER DELETE ON works
BEGIN
    INSERT OR IGNORE INTO want_requests (want_id, request_id)
        SELECT wr.want_id, o.id FROM requests r
        JOIN want_requests wr ON wr.request_id = r.id
        JOIN requests o ON o.profile_id = r.profile_id AND o.library_id = r.library_id AND o.work_id = (
            SELECT x.root_id FROM want_requests v JOIN wants w ON w.id = v.want_id JOIN works x ON x.id = w.work_id
            WHERE v.request_id = r.id AND x.root_id != old.id LIMIT 1)
        WHERE r.work_id = old.id;
    UPDATE requests SET
        episodes = CASE WHEN requests.episodes = 'all' OR r.episodes = 'all' THEN 'all'
                        WHEN requests.episodes = 'coming' OR r.episodes = 'coming' THEN 'coming'
                        ELSE 'seasons' END,
        seasons = CASE WHEN requests.episodes = 'all' OR r.episodes = 'all' THEN NULL
                       ELSE (SELECT json_group_array(v) FROM (
                                 SELECT value AS v FROM json_each(COALESCE(requests.seasons, '[]'))
                                 UNION SELECT value FROM json_each(COALESCE(r.seasons, '[]')) ORDER BY 1)) END
        FROM requests AS r
        WHERE r.work_id = old.id AND requests.profile_id = r.profile_id AND requests.library_id = r.library_id
          AND requests.work_id = (
            SELECT x.root_id FROM want_requests v JOIN wants w ON w.id = v.want_id JOIN works x ON x.id = w.work_id
            WHERE v.request_id = r.id AND x.root_id != old.id LIMIT 1);
    INSERT OR IGNORE INTO library_works (library_id, work_id, parent_id, root_id, kind, copies)
        SELECT r.library_id, n.id, n.parent_id, n.root_id, n.kind, 0 FROM requests r
        JOIN works n ON n.id = (
            SELECT x.root_id FROM want_requests v JOIN wants w ON w.id = v.want_id JOIN works x ON x.id = w.work_id
            WHERE v.request_id = r.id AND x.root_id != old.id LIMIT 1)
        WHERE r.work_id = old.id;
    UPDATE OR IGNORE requests SET work_id = (
        SELECT x.root_id FROM want_requests wr JOIN wants w ON w.id = wr.want_id JOIN works x ON x.id = w.work_id
        WHERE wr.request_id = requests.id AND x.root_id != old.id LIMIT 1)
    WHERE work_id = old.id AND EXISTS (
        SELECT 1 FROM want_requests wr JOIN wants w ON w.id = wr.want_id JOIN works x ON x.id = w.work_id
        WHERE wr.request_id = requests.id AND x.root_id != old.id);
    DELETE FROM requests WHERE work_id = old.id;
END;

-- A request going, however (its profile or library removed with it), takes
-- the wants no other request has and that aren't met.
CREATE TRIGGER requests_wants_go BEFORE DELETE ON requests
BEGIN
    DELETE FROM wants
    WHERE id IN (SELECT want_id FROM want_requests WHERE request_id = old.id)
      AND state NOT IN ('met', 'missed')
      AND NOT EXISTS (SELECT 1 FROM want_requests o WHERE o.want_id = wants.id AND o.request_id != old.id);
END;
