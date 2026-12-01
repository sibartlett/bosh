-- The `catalog` part: lists paged by keyset (api.md#listings). Each order
-- a list offers ends with the id, so a page's place is one row, and an
-- index walks it.

-- A playlist's entries, by place, then id.
DROP INDEX playlist_entries_in_order;
CREATE INDEX playlist_entries_in_order ON playlist_entries (playlist_id, position, id);

-- A library's collections: by name, the newest made first, the last changed first.
DROP INDEX collections_by_library;
CREATE INDEX collections_by_library ON collections (library_id, sort_title, id);
CREATE INDEX collections_by_created ON collections (library_id, created DESC, sort_title, id);
CREATE INDEX collections_by_updated ON collections (library_id, updated DESC, sort_title, id);

-- Box sets by name.
CREATE INDEX box_sets_by_name ON box_sets (sort_name, id);

-- Close calls, the latest first.
DROP INDEX match_close_calls_by_decided;
CREATE INDEX match_close_calls_by_decided ON match_close_calls (decided, work_id);

-- The files with problems, by location and path.
CREATE INDEX files_with_problems ON files (location_id, path, id)
    WHERE missing_since IS NULL AND (probe_error IS NOT NULL OR probe_tries > 0);
