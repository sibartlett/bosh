-- Collections and playlists as they're built (catalog.md#collections-and-playlists):
-- the first migration's tables, with what building them needed.

-- The tool that keeps a collection, by its token: the token's id and its
-- name when it last made or changed the collection, so administrators read
-- "Kept by <name>" (the token may have ended since). NULL for one made in
-- the web client.
ALTER TABLE collections ADD COLUMN kept_by BLOB;
ALTER TABLE collections ADD COLUMN kept_by_name TEXT;
-- A built-in collection's title is translated for each profile until an
-- administrator renames it; then it's this.
ALTER TABLE collections ADD COLUMN renamed INTEGER NOT NULL DEFAULT 0;
CREATE INDEX collections_on_library_home ON collections (library_id, library_position)
    WHERE library_position IS NOT NULL;
CREATE INDEX collections_by_category ON collections (category_id);

-- Whether a library's built-in categories and collections were made:
-- once, so one an administrator deletes stays deleted.
ALTER TABLE libraries ADD COLUMN collections_made INTEGER NOT NULL DEFAULT 0;

-- The box set a work is in, as its provider says (TMDB's
-- `belongs_to_collection`), written with the work's metadata. A movie
-- library's box sets are made from these, unless it has "Make
-- collections from TMDB" off.
CREATE TABLE work_box_sets (
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    provider          TEXT NOT NULL,
    value             TEXT NOT NULL,
    title             TEXT NOT NULL,
    PRIMARY KEY (work_id, provider)
) WITHOUT ROWID;
CREATE INDEX work_box_sets_by_value ON work_box_sets (provider, value);

-- When a playlist last changed: its title, its rule or its entries.
ALTER TABLE playlists ADD COLUMN updated INTEGER NOT NULL DEFAULT 0;

-- A collection's name leaves search as it goes, however it goes (deleted,
-- or with its library).
CREATE TRIGGER collections_leave_search AFTER DELETE ON collections
BEGIN
    DELETE FROM search_names WHERE kind = 'collection' AND id = OLD.id;
END;
