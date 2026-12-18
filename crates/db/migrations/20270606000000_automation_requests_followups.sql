-- Requests' follow-ups (automation.md#phase-7-requests-through-radarr-and-sonarr).

-- When a request first asked for a show's coming episodes (or all of it):
-- "coming" counts from then, not from when the request was first made, so
-- widening a request for some seasons to its coming episodes doesn't want
-- the episodes that aired in between. Requests made before this asked for
-- them when they were made.
ALTER TABLE requests ADD COLUMN coming_since INTEGER;
UPDATE requests SET coming_since = made WHERE episodes IN ('all', 'coming');

-- The Radarr or Sonarr title a request was sent to: requests for two works
-- of one title (kept apart until the catalog merges them) count as one
-- another's when either is removed. None for those made before this,
-- which count by their work.
ALTER TABLE requests ADD COLUMN title_id INTEGER;

CREATE INDEX requests_by_title ON requests (connection_id, title_id) WHERE title_id IS NOT NULL;

-- Requests are listed a page at a time, newest first, a profile's or
-- everyone's.
CREATE INDEX requests_by_made ON requests (made DESC, id);
CREATE INDEX requests_by_profile_made ON requests (profile_id, made DESC, id);

-- Requests that went with their profile or library, still to be taken
-- back in Radarr or Sonarr as removing them would have (the reads do it,
-- each through its connection): what each asked, of which title, and the
-- ids its work had then, as the work may go too.
CREATE TABLE requests_released (
    id                INTEGER PRIMARY KEY,
    connection_id     BLOB NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    title_id          INTEGER,
    work_id           BLOB NOT NULL,
    episodes          TEXT NOT NULL,
    seasons           TEXT,
    tmdb              TEXT,
    tvdb              TEXT,
    imdb              TEXT
);

CREATE INDEX requests_released_by_connection ON requests_released (connection_id);

-- A profile or library going takes its requests with it (their foreign
-- keys): each is kept to be released first. A request whose connection
-- is gone has nothing there to release.
CREATE VIEW requests_to_release AS
    SELECT r.profile_id, r.library_id, r.connection_id, r.title_id, r.work_id, r.episodes, r.seasons,
           max(CASE i.provider WHEN 'tmdb' THEN i.value END) AS tmdb,
           max(CASE i.provider WHEN 'tvdb' THEN i.value END) AS tvdb,
           max(CASE i.provider WHEN 'imdb' THEN i.value END) AS imdb
    FROM requests r
    LEFT JOIN work_ids i ON i.work_id = r.work_id
    WHERE EXISTS (SELECT 1 FROM connections c WHERE c.id = r.connection_id)
    GROUP BY r.id;

CREATE TRIGGER requests_released_with_profile BEFORE DELETE ON profiles
BEGIN
    INSERT INTO requests_released (connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb)
        SELECT connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb
        FROM requests_to_release WHERE profile_id = old.id;
END;

CREATE TRIGGER requests_released_with_library BEFORE DELETE ON libraries
BEGIN
    INSERT INTO requests_released (connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb)
        SELECT connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb
        FROM requests_to_release WHERE library_id = old.id;
END;

-- As 20270603000000's, and a request merged into another keeps the
-- earlier of their `coming_since`, and a title either was sent to through
-- the same connection.
DROP TRIGGER requests_work_goes;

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
                                 UNION SELECT value FROM json_each(COALESCE(r.seasons, '[]')) ORDER BY 1)) END,
        coming_since = COALESCE(min(requests.coming_since, r.coming_since), requests.coming_since, r.coming_since),
        title_id = CASE WHEN requests.connection_id = r.connection_id THEN COALESCE(requests.title_id, r.title_id)
                        ELSE requests.title_id END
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
