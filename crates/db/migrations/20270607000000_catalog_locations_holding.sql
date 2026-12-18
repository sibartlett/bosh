-- Whether a location's last scan found so many files missing that it took
-- none for gone (scanning.md#finding-changes): its missing files stay
-- listed, as missing, until they're back, a scan finds few enough missing,
-- or an administrator forgets them. While it's 0, a missing file's copy is
-- hidden at once, as if it had gone, and is removed after a day.
ALTER TABLE locations ADD COLUMN holding INTEGER NOT NULL DEFAULT 0;

-- The copies that count as none (catalog.md#when-works-go): one of their
-- files is missing from a location that isn't holding. What's listed,
-- offered to play, counted and taken as here for requests leaves them out.
CREATE VIEW hidden_copies (copy_id) AS
SELECT DISTINCT p.copy_id FROM files f
JOIN locations l ON l.id = f.location_id
JOIN copy_parts p ON p.file_id = f.id
WHERE f.missing_since IS NOT NULL AND l.holding = 0;
