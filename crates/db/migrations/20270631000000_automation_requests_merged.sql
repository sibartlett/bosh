-- What a merge leaves to send that the service answers unreadably is tried
-- again later, as a released request is (20270610000000).
ALTER TABLE requests_to_send ADD COLUMN tries INTEGER NOT NULL DEFAULT 0;
ALTER TABLE requests_to_send ADD COLUMN retry_at INTEGER;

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
