-- Pictures in the blob store that nothing names, kept a while before they go
-- (catalog.md#artwork): one an administrator added and hasn't chosen yet,
-- and one the daily clear-up found nothing naming. A picture that was already
-- unnamed before this step is noted by the first clear-up, and has as long.
-- Backups leave it empty: a restored server starts each wait again.
CREATE TABLE pictures_waiting (
    -- Its SHA-256, as the blob store names it.
    hash    TEXT PRIMARY KEY,
    -- When an administrator last added or chose it, in milliseconds; NULL for
    -- one nobody added.
    added   INTEGER,
    -- Since when each clear-up has found nothing naming it; NULL when the last
    -- one found something, or none has looked yet.
    unnamed INTEGER
) STRICT, WITHOUT ROWID;

-- How a composed cover is laid out: `poster` (2:3, a collection's or a box
-- set's) or `square` (a playlist's).
ALTER TABLE composed_covers ADD COLUMN shape TEXT NOT NULL DEFAULT 'poster';
