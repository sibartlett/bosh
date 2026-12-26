-- Finds a new movie or show by its title, in any case, during a scan
-- (scanning.md). Seasons and episodes are left out: many share a name, and
-- they're looked for within their show. The title comes first so that SQLite
-- doesn't pick this index for queries by kind alone.
CREATE INDEX works_by_name ON works (title COLLATE NOCASE, kind) WHERE parent_id IS NULL;
