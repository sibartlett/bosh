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
-- was sent to. Shared, once the last of those there goes (removed, merged,
-- or gone with its profile or library), it's another's to get, from the
-- start.
CREATE TRIGGER wants_follow_requests AFTER DELETE ON want_requests
BEGIN
    UPDATE wants SET state = 'wanted', note = NULL, progress = NULL, done_at = NULL, ended = NULL,
                     seq = (SELECT value FROM catalog_seq WHERE id = 1),
                     rule_id = (SELECT r.connection_id FROM want_requests v JOIN requests r ON r.id = v.request_id
                                JOIN connections c ON c.id = r.connection_id
                                WHERE v.want_id = old.want_id ORDER BY r.made, r.id LIMIT 1)
    WHERE id = old.want_id AND reason = 'request' AND state NOT IN ('met', 'missed')
      AND EXISTS (SELECT 1 FROM want_requests v JOIN requests r ON r.id = v.request_id
                  JOIN connections c ON c.id = r.connection_id WHERE v.want_id = old.want_id)
      AND NOT EXISTS (SELECT 1 FROM want_requests v JOIN requests r ON r.id = v.request_id
                      JOIN connections c ON c.id = r.connection_id
                      WHERE v.want_id = old.want_id AND r.connection_id = wants.rule_id);
END;
