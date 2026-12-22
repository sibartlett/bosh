-- The same copies as before (20270607000000_catalog_locations_holding.sql),
-- found from the missing files, which are few, by their index. Left to
-- choose, SQLite reads every copy's parts instead while it has no
-- statistics, as during a first scan: some 400 ms for each page of a large
-- library. CROSS JOIN keeps the order written.
DROP VIEW hidden_copies;
CREATE VIEW hidden_copies (copy_id) AS
SELECT DISTINCT p.copy_id FROM files f
CROSS JOIN locations l ON l.id = f.location_id
CROSS JOIN copy_parts p ON p.file_id = f.id
WHERE f.missing_since IS NOT NULL AND l.holding = 0;

-- The copies that count: all but the hidden ones. A query of what's
-- listed, offered to play or counted reads these in place of `copies`, so
-- none forgets to leave the hidden ones out.
CREATE VIEW visible_copies AS
SELECT * FROM copies WHERE id NOT IN (SELECT copy_id FROM hidden_copies);

-- A requested title's row stays in its library when its last file goes, and
-- kept saying it had one that plays. Nothing works it out again without a
-- file, so those left that way are put right here.
UPDATE library_works SET copies = 0, reachable = 0, added = NULL
WHERE copies > 0
  AND EXISTS (SELECT 1 FROM requests r WHERE r.work_id = library_works.work_id AND r.library_id = library_works.library_id)
  AND NOT EXISTS (SELECT 1 FROM visible_copies c JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id
                  JOIN locations l ON l.id = f.location_id
                  WHERE c.work_id = library_works.work_id AND l.library_id = library_works.library_id)
  AND NOT EXISTS (SELECT 1 FROM library_works e WHERE e.library_id = library_works.library_id
                  AND e.root_id = library_works.work_id AND e.kind = 'episode' AND e.copies > 0);
