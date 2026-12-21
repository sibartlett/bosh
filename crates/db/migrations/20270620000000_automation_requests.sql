-- A work left after a request was removed can be requested by TMDB
-- id again. Keep its identity and personal data for the next request.
CREATE VIEW titles_here AS
SELECT i.kind, i.value, i.work_id FROM work_ids i
WHERE i.provider = 'tmdb'
  AND (EXISTS (SELECT 1 FROM library_works l WHERE l.work_id = i.work_id)
       OR EXISTS (SELECT 1 FROM requests r WHERE r.work_id = i.work_id));

DROP VIEW titles_absent;
CREATE VIEW titles_absent AS
SELECT t.kind, t.tmdb, t.title, t.date, t.year, t.overview, t.poster_url,
       CASE WHEN t.poster_from IS t.poster_url THEN t.poster END AS poster, t.seasons, t.fetched
FROM titles_not_here t
WHERE NOT EXISTS (SELECT 1 FROM titles_here i WHERE i.kind = t.kind AND i.value = t.tmdb);

-- A merge can widen a request sent to another Sonarr. Keep the extra
-- parts until that Sonarr has monitored and searched for them, or the
-- request goes away. A new merge gets its own row even during a read.
CREATE TABLE requests_to_send (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    request_id BLOB NOT NULL REFERENCES requests (id) ON DELETE CASCADE,
    episodes TEXT NOT NULL,
    seasons TEXT NOT NULL
);
CREATE INDEX requests_to_send_by_request ON requests_to_send (request_id);

-- The destination of a merge is the root the request's wants moved to.
CREATE VIEW request_roots AS
SELECT v.request_id, x.root_id FROM want_requests v
JOIN wants w ON w.id = v.want_id JOIN works x ON x.id = w.work_id;

-- As in 20270610000000, releasing the old title on its own connection,
-- but a show keeps the seasons and wants across connections too.
DROP TRIGGER requests_work_goes;

CREATE TRIGGER requests_work_goes AFTER DELETE ON works
BEGIN
    INSERT INTO requests_released (connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb)
        SELECT r.connection_id, r.title_id, n.id, r.episodes, r.seasons,
               (SELECT value FROM work_ids WHERE work_id = n.id AND provider = 'tmdb'),
               (SELECT value FROM work_ids WHERE work_id = n.id AND provider = 'tvdb'),
               (SELECT value FROM work_ids WHERE work_id = n.id AND provider = 'imdb')
        FROM requests r
        JOIN works n ON n.id = (
            SELECT root_id FROM request_roots WHERE request_id = r.id AND root_id != old.id LIMIT 1)
        WHERE r.work_id = old.id
          AND EXISTS (SELECT 1 FROM connections c WHERE c.id = r.connection_id)
          AND EXISTS (SELECT 1 FROM requests o WHERE o.profile_id = r.profile_id AND o.library_id = r.library_id
                      AND o.work_id = n.id AND o.connection_id != r.connection_id);
    -- A second merge before the next read can fold a still-pending
    -- request into another on the same Sonarr. Keep its unsent parts.
    UPDATE requests_to_send SET request_id = o.id
        FROM requests r JOIN requests o ON o.profile_id = r.profile_id AND o.library_id = r.library_id
          AND o.work_id = (
            SELECT root_id FROM request_roots WHERE request_id = r.id AND root_id != old.id LIMIT 1)
        WHERE old.kind = 'show' AND r.work_id = old.id AND o.connection_id = r.connection_id
          AND requests_to_send.request_id = r.id;
    -- Only the parts the surviving request didn't already cover.
    INSERT INTO requests_to_send (request_id, episodes, seasons)
        SELECT o.id, CASE WHEN r.episodes = 'coming' AND o.episodes = 'coming' THEN 'seasons' ELSE r.episodes END,
               (SELECT json_group_array(value) FROM json_each(r.seasons)
                WHERE value NOT IN (SELECT value FROM json_each(o.seasons)))
        FROM requests r JOIN requests o ON o.profile_id = r.profile_id AND o.library_id = r.library_id
          AND o.work_id = (
            SELECT root_id FROM request_roots WHERE request_id = r.id AND root_id != old.id LIMIT 1)
        WHERE old.kind = 'show' AND r.work_id = old.id AND o.connection_id != r.connection_id
          AND o.episodes != 'all'
          AND (r.episodes = 'all' OR (r.episodes = 'coming' AND o.episodes != 'coming')
               OR EXISTS (SELECT value FROM json_each(r.seasons) EXCEPT SELECT value FROM json_each(o.seasons)));
    -- The open wants follow the request to the other Sonarr. A want
    -- shared with a request staying on the first can still be read there.
    UPDATE wants SET rule_id = o.connection_id, state = 'wanted', note = NULL,
                     progress = NULL, done_at = NULL, ended = NULL
        FROM requests r JOIN want_requests v ON v.request_id = r.id
        JOIN requests o ON o.profile_id = r.profile_id AND o.library_id = r.library_id
        WHERE old.kind = 'show' AND r.work_id = old.id AND o.connection_id != r.connection_id
          AND wants.id = v.want_id AND wants.rule_id = r.connection_id AND wants.state NOT IN ('met', 'missed')
          AND o.work_id = (SELECT root_id FROM works WHERE id = wants.work_id)
          AND NOT EXISTS (SELECT 1 FROM want_requests a JOIN requests b ON b.id = a.request_id
                          WHERE a.want_id = wants.id AND b.connection_id = r.connection_id AND b.work_id != old.id);
    INSERT OR IGNORE INTO want_requests (want_id, request_id)
        SELECT wr.want_id, o.id FROM requests r
        JOIN want_requests wr ON wr.request_id = r.id
        JOIN requests o ON o.profile_id = r.profile_id AND o.library_id = r.library_id AND o.work_id = (
            SELECT root_id FROM request_roots WHERE request_id = r.id AND root_id != old.id LIMIT 1)
        WHERE r.work_id = old.id
          AND (old.kind = 'show' OR o.connection_id = r.connection_id
               OR NOT EXISTS (SELECT 1 FROM connections c WHERE c.id = r.connection_id));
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
            SELECT root_id FROM request_roots WHERE request_id = r.id AND root_id != old.id LIMIT 1)
          AND (old.kind = 'show' OR requests.connection_id = r.connection_id
               OR NOT EXISTS (SELECT 1 FROM connections c WHERE c.id = r.connection_id));
    INSERT OR IGNORE INTO library_works (library_id, work_id, parent_id, root_id, kind, copies)
        SELECT r.library_id, n.id, n.parent_id, n.root_id, n.kind, 0 FROM requests r
        JOIN works n ON n.id = (
            SELECT root_id FROM request_roots WHERE request_id = r.id AND root_id != old.id LIMIT 1)
        WHERE r.work_id = old.id;
    UPDATE OR IGNORE requests SET work_id = (
        SELECT root_id FROM request_roots WHERE request_id = requests.id AND root_id != old.id LIMIT 1)
    WHERE work_id = old.id AND EXISTS (
        SELECT 1 FROM request_roots WHERE request_id = requests.id AND root_id != old.id);
    DELETE FROM requests WHERE work_id = old.id;
END;
