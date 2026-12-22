-- What a merge leaves to send that the service answers unreadably is tried
-- again later, as a released request is (20270610000000).
ALTER TABLE requests_to_send ADD COLUMN tries INTEGER NOT NULL DEFAULT 0;
ALTER TABLE requests_to_send ADD COLUMN retry_at INTEGER;
-- The open wants the merge gave the request, as a JSON array of ids: its
-- service may not have been asked for them by any part of it (episodes
-- coming when they were asked for, and out since).
ALTER TABLE requests_to_send ADD COLUMN wants TEXT NOT NULL DEFAULT '[]';

-- The catalog moves the requests of a work it merges itself, before the
-- work goes (requests_merged.rs), where it knows which work they go to. A
-- work removed any other way takes its requests with it, each kept to be
-- released first, as with a profile or library.
DROP TRIGGER requests_work_goes;
DROP VIEW request_roots;

CREATE TRIGGER requests_work_goes BEFORE DELETE ON works
BEGIN
    INSERT INTO requests_released (connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb)
        SELECT connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb
        FROM requests_to_release WHERE work_id = old.id;
    DELETE FROM requests WHERE work_id = old.id;
END;

-- An open want is got through a connection one of the requests it's for
-- was sent to: the one it has, while a request there is left, else
-- another's, one still there first. Once the last on its own goes
-- (removed, merged, or gone with its profile or library), it's wanted
-- anew on that one.
CREATE VIEW want_connections AS
SELECT v.want_id, r.connection_id,
       row_number() OVER (PARTITION BY v.want_id
                          ORDER BY c.id IS NULL, r.connection_id != w.rule_id, r.made, r.id) AS nth
FROM want_requests v JOIN wants w ON w.id = v.want_id JOIN requests r ON r.id = v.request_id
LEFT JOIN connections c ON c.id = r.connection_id;

CREATE TRIGGER wants_follow_requests AFTER DELETE ON want_requests
BEGIN
    UPDATE wants SET rule_id = n.connection_id, state = 'wanted', note = NULL, progress = NULL, done_at = NULL,
                     ended = NULL, since = CAST(unixepoch('subsec') * 1000 AS INTEGER),
                     seq = (SELECT value FROM catalog_seq WHERE id = 1)
    FROM (SELECT connection_id FROM want_connections WHERE want_id = old.want_id AND nth = 1) n
    WHERE id = old.want_id AND reason = 'request' AND state NOT IN ('met', 'missed')
      AND rule_id != n.connection_id;
END;
