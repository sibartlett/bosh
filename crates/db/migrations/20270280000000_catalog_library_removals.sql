-- The change number of the last removal from a library (catalog.md#changes):
-- a movie, show, season or episode that left it, or lost a copy there, or
-- a collection of it deleted. What
-- left isn't kept, so a client told what changed in a library since a number
-- (a Jellyfin app's socket that fell behind) reads it again only when this is
-- past that number. Written here, so every path that removes (a scan, a
-- match, a show split, a library's location dropped, a collection deleted)
-- counts.
ALTER TABLE libraries ADD COLUMN removed_seq INTEGER NOT NULL DEFAULT 0;

CREATE TRIGGER library_works_removed AFTER DELETE ON library_works
WHEN old.kind IN ('movie', 'show', 'season', 'episode')
BEGIN
    UPDATE catalog_seq SET value = value + 1 WHERE id = 1;
    UPDATE libraries SET removed_seq = (SELECT value FROM catalog_seq WHERE id = 1) WHERE id = old.library_id;
END;

CREATE TRIGGER library_works_copy_removed AFTER UPDATE OF copies ON library_works
WHEN new.copies < old.copies AND old.kind IN ('movie', 'show', 'season', 'episode')
BEGIN
    UPDATE catalog_seq SET value = value + 1 WHERE id = 1;
    UPDATE libraries SET removed_seq = (SELECT value FROM catalog_seq WHERE id = 1) WHERE id = old.library_id;
END;

-- A collection gone: changed collections carry their own number.
CREATE TRIGGER collections_removed AFTER DELETE ON collections
BEGIN
    UPDATE catalog_seq SET value = value + 1 WHERE id = 1;
    UPDATE libraries SET removed_seq = (SELECT value FROM catalog_seq WHERE id = 1) WHERE id = old.library_id;
END;
