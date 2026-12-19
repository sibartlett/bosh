-- Requests' third follow-ups (automation.md#phase-7-requests-through-radarr-and-sonarr).

-- A released request whose service answers something that can't be read
-- is tried again later, each time twice as long after (`retry_at`, in
-- milliseconds), and let go after its last try (`tries`).
ALTER TABLE requests_released ADD COLUMN tries INTEGER NOT NULL DEFAULT 0;
ALTER TABLE requests_released ADD COLUMN retry_at INTEGER;

-- As 20270606000000's, and a request folded into the profile's own of
-- the work it moved to, sent through another connection, is released
-- through its own: nothing else would take its title back there. Its
-- work's ids are gone with it, so those of the work it moved to are kept.
-- Released, what it asked for there goes with it: its wants and seasons
-- aren't the other's, which its own connection wouldn't fetch.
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
            SELECT x.root_id FROM want_requests v JOIN wants w ON w.id = v.want_id JOIN works x ON x.id = w.work_id
            WHERE v.request_id = r.id AND x.root_id != old.id LIMIT 1)
        WHERE r.work_id = old.id
          AND EXISTS (SELECT 1 FROM connections c WHERE c.id = r.connection_id)
          AND EXISTS (SELECT 1 FROM requests o WHERE o.profile_id = r.profile_id AND o.library_id = r.library_id
                      AND o.work_id = n.id AND o.connection_id != r.connection_id);
    INSERT OR IGNORE INTO want_requests (want_id, request_id)
        SELECT wr.want_id, o.id FROM requests r
        JOIN want_requests wr ON wr.request_id = r.id
        JOIN requests o ON o.profile_id = r.profile_id AND o.library_id = r.library_id AND o.work_id = (
            SELECT x.root_id FROM want_requests v JOIN wants w ON w.id = v.want_id JOIN works x ON x.id = w.work_id
            WHERE v.request_id = r.id AND x.root_id != old.id LIMIT 1)
        WHERE r.work_id = old.id
          AND (o.connection_id = r.connection_id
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
            SELECT x.root_id FROM want_requests v JOIN wants w ON w.id = v.want_id JOIN works x ON x.id = w.work_id
            WHERE v.request_id = r.id AND x.root_id != old.id LIMIT 1)
          AND (requests.connection_id = r.connection_id
               OR NOT EXISTS (SELECT 1 FROM connections c WHERE c.id = r.connection_id));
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
