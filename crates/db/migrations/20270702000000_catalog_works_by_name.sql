-- Finds a new movie or show by its title, in capitals or not (A to Z only, as
-- `NOCASE` has it), during a scan (scanning.md). Seasons and episodes are left
-- out: many share a name, and they're looked for within their show.
CREATE INDEX works_by_name ON works (title COLLATE NOCASE, kind) WHERE parent_id IS NULL;
