-- Finds a movie or a show by its title, whatever its case, without reading
-- every one: a scan looks for each new one so (scanning.md). Episodes and
-- seasons are left out: many share a name ("Episode 1"), and they're looked
-- for within their show. The title comes first, so that queries for a kind
-- keep to their own indexes.
CREATE INDEX works_by_name ON works (title COLLATE NOCASE, kind) WHERE parent_id IS NULL;
