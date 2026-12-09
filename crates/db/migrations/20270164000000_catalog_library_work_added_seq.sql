-- The `catalog` part: the catalog's change number when a work first had a
-- copy in a library (its row here was made), so what was added since a
-- change number is told apart from what was updated by the same counter
-- that finds them (catalog.md#changes), not by the clock: a scan that
-- began before a Jellyfin app's mark but was written after it adds what
-- it found. Rows from before have none, as they were made before any
-- mark taken now.
ALTER TABLE library_works ADD COLUMN added_seq INTEGER;
