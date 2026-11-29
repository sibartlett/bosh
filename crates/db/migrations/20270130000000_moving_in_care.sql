-- Moving in from Plex, part 2 (moving-in.md#the-librarys-care): the
-- moving-in part's tables for collections, playlists, edits, artwork,
-- markers and recording rules.

-- An episode's show and season, by Plex's rating keys, so a collection or
-- an edit of a show or a season finds its work through the episodes found.
ALTER TABLE moving_in_titles ADD COLUMN show_key TEXT;
ALTER TABLE moving_in_titles ADD COLUMN season_key TEXT;
CREATE INDEX moving_in_titles_by_show ON moving_in_titles (run_id, show_key);
CREATE INDEX moving_in_titles_by_season ON moving_in_titles (run_id, season_key);

-- What a move brought from a Plex server, so moving in again finds it and
-- brings nothing twice: per Plex server, what it was (`collection`,
-- `playlist`, `edit`, `picture`, `collection_picture`, `rule`), Plex's key
-- for it (a rating key, or a work and a field), what it became here, and
-- the value brought, where an override made here since must stay.
CREATE TABLE moving_in_brought (
    server_id         TEXT NOT NULL,
    kind              TEXT NOT NULL,
    plex_key          TEXT NOT NULL,
    -- The collection, playlist, work or recording rule here.
    target            BLOB,
    -- The value brought (an edit's, as JSON; a picture's hash).
    value             TEXT,
    PRIMARY KEY (server_id, kind, plex_key)
) WITHOUT ROWID;
