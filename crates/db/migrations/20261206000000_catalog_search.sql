-- The `catalog` part: works' names in search (catalog.md#search).
--
-- `search_names` and its indexes are in the catalog's first migration; the
-- triggers here keep a work's names in it as the work and its aliases
-- change, so no writer of works can forget them.

-- A work's names, as searched: its title, its sort and original titles and
-- its aliases where they're more than the title in another case, each
-- without apostrophes, so "Captain's Log" is found by "captains log" as
-- by "captain's log".
CREATE VIEW work_search_names (id, name) AS
SELECT DISTINCT id, replace(replace(replace(name, '''', ''), '’', ''), 'ʼ', '') FROM (
    SELECT id, title AS name FROM works
    UNION ALL SELECT id, sort_title FROM works WHERE lower(sort_title) <> lower(title)
    UNION ALL SELECT id, original_title FROM works
        WHERE original_title IS NOT NULL AND lower(original_title) <> lower(title)
    UNION ALL SELECT a.work_id, a.title FROM work_aliases a JOIN works w ON w.id = a.work_id
        WHERE lower(a.title) <> lower(w.title)
)
WHERE trim(name) <> '';

CREATE TRIGGER works_search_added AFTER INSERT ON works BEGIN
    INSERT INTO search_names (kind, id, name) SELECT 'work', id, name FROM work_search_names WHERE id = new.id;
END;

CREATE TRIGGER works_search_changed AFTER UPDATE OF title, sort_title, original_title ON works
WHEN old.title IS NOT new.title OR old.sort_title IS NOT new.sort_title
  OR old.original_title IS NOT new.original_title
BEGIN
    DELETE FROM search_names WHERE kind = 'work' AND id = new.id;
    INSERT INTO search_names (kind, id, name) SELECT 'work', id, name FROM work_search_names WHERE id = new.id;
END;

CREATE TRIGGER works_search_removed AFTER DELETE ON works BEGIN
    DELETE FROM search_names WHERE kind = 'work' AND id = old.id;
END;

CREATE TRIGGER work_aliases_search_added AFTER INSERT ON work_aliases BEGIN
    DELETE FROM search_names WHERE kind = 'work' AND id = new.work_id;
    INSERT INTO search_names (kind, id, name) SELECT 'work', id, name FROM work_search_names WHERE id = new.work_id;
END;

CREATE TRIGGER work_aliases_search_changed AFTER UPDATE ON work_aliases BEGIN
    DELETE FROM search_names WHERE kind = 'work' AND id IN (old.work_id, new.work_id);
    INSERT INTO search_names (kind, id, name)
        SELECT 'work', id, name FROM work_search_names WHERE id IN (old.work_id, new.work_id);
END;

CREATE TRIGGER work_aliases_search_removed AFTER DELETE ON work_aliases BEGIN
    DELETE FROM search_names WHERE kind = 'work' AND id = old.work_id;
    INSERT INTO search_names (kind, id, name) SELECT 'work', id, name FROM work_search_names WHERE id = old.work_id;
END;

-- The works already there.
DELETE FROM search_names WHERE kind = 'work';
INSERT INTO search_names (kind, id, name) SELECT 'work', id, name FROM work_search_names;
