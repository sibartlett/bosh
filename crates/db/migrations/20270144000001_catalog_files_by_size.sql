-- The `catalog` part (moving-in.md#finding-plexs-titles): a file here
-- found by its location and size, when Plex spells its path in another
-- case or form than the disk.
CREATE INDEX files_by_size ON files (location_id, size) WHERE missing_since IS NULL;
