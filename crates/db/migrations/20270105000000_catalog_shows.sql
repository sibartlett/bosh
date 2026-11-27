-- The `catalog` part: shows, their seasons and episodes (catalog.md#kinds,
-- scanning.md#names).

-- A double episode in one file is two copies, one per episode, each with
-- the same file as its part (catalog.md#copies). The second episode's copy
-- names the first's, which the scanner keeps and regroups: it follows the
-- first's parts, and goes with it.
ALTER TABLE copies ADD COLUMN part_of BLOB REFERENCES copies (id) ON DELETE CASCADE;
CREATE INDEX copies_part_of ON copies (part_of) WHERE part_of IS NOT NULL;

-- A show the owner matched by hand (Fix the match, a close call said
-- right): its folders stay its whatever ids their names give. A movie's
-- choice is kept on its copies; a show's copies are its episodes', which
-- still move between episodes as their names say.
ALTER TABLE works ADD COLUMN match_by_owner INTEGER NOT NULL DEFAULT 0;

-- A season's name ("Season 1") finds nothing worth finding: search looks
-- for shows and episodes (catalog.md#search).
DROP VIEW work_search_names;
CREATE VIEW work_search_names (id, name) AS
SELECT DISTINCT id, replace(replace(replace(name, '''', ''), '’', ''), 'ʼ', '') FROM (
    SELECT id, title AS name FROM works WHERE kind <> 'season'
    UNION ALL SELECT id, sort_title FROM works WHERE kind <> 'season' AND lower(sort_title) <> lower(title)
    UNION ALL SELECT id, original_title FROM works
        WHERE kind <> 'season' AND original_title IS NOT NULL AND lower(original_title) <> lower(title)
    UNION ALL SELECT a.work_id, a.title FROM work_aliases a JOIN works w ON w.id = a.work_id
        WHERE w.kind <> 'season' AND lower(a.title) <> lower(w.title)
)
WHERE trim(name) <> '';

DELETE FROM search_names WHERE kind = 'work' AND id IN (SELECT id FROM works WHERE kind = 'season');

-- A show's episodes by their air dates, for daily shows' files
-- (scanning.md#names) and for what airs next.
CREATE INDEX works_by_root_date ON works (root_id, date) WHERE kind = 'episode';
