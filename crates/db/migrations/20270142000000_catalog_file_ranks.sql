-- The `catalog` part: the order every per-file background job goes in
-- (scanning.md#the-order), files most likely to be played next first.
-- Kept, not worked out for each page: ranked again as what it depends on
-- changes (the triggers below mark the title), and all of it once a day.

-- Each file's place: its tier (1 Next up and Continue Watching, 2 My List,
-- 3 played in the last 30 days, 4 recently added, 5 the rest), and a key
-- that sorts in the order, within a location, as text: the tier, a time
-- (the newest file's for tier 4), the title, then its episodes in order.
-- A job reads past the last key it did, so it pages by keyset.
-- The title it was ranked with (NULL for a file in no copy), so a file
-- that leaves its title is ranked again with it.
CREATE TABLE file_ranks (
    file_id           BLOB PRIMARY KEY REFERENCES files (id) ON DELETE CASCADE,
    location_id       BLOB NOT NULL,
    root_id           BLOB,
    tier              INTEGER NOT NULL,
    key               TEXT NOT NULL
) WITHOUT ROWID;
CREATE INDEX file_ranks_in_order ON file_ranks (location_id, key);
CREATE INDEX file_ranks_by_root ON file_ranks (root_id) WHERE root_id IS NOT NULL;

-- Titles (works at the top of their tree, or a file in no copy, its own
-- title) whose files are to be ranked again: marked as they play, as My List and watched marks change, and as
-- their files come and go; the `background.rank` job ranks them again.
--
-- The triggers mark with a plain INSERT guarded by NOT IN, not INSERT OR
-- IGNORE: a statement's own conflict clause (an UPSERT, INSERT OR
-- REPLACE) takes the place of a trigger's, so OR IGNORE wouldn't hold.
CREATE TABLE ranks_changed (
    root_id           BLOB PRIMARY KEY
) WITHOUT ROWID;

-- A new file is ranked last, by its path, until its title is ranked.
-- The key's layout is the catalog's (`ranks.rs`): tier, 16 digits of
-- time, the title (its path, ASCII lower case, without the separator), a
-- separator, the title's id, its place in the title (59 characters), the
-- file's id.
CREATE TRIGGER file_ranks_file_added AFTER INSERT ON files
BEGIN
    DELETE FROM file_ranks WHERE file_id = new.id;
    INSERT INTO file_ranks (file_id, location_id, root_id, tier, key)
    VALUES (new.id, new.location_id, NULL, 5,
            '5' || '0000000000000000' || replace(lower(new.path), char(1), '') || char(1) || lower(hex(new.id))
                || '00000000000000000000000000000000000000000000000000000000000' || lower(hex(new.id)));
END;

-- A file's own date changed, or its path: its titles are marked, and a
-- file in no copy, whose path is its title, marks itself.
CREATE TRIGGER ranks_file_changed AFTER UPDATE OF modified, path ON files
WHEN old.modified IS NOT new.modified OR old.path IS NOT new.path
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT DISTINCT w.root_id FROM copy_parts p JOIN copies c ON c.id = p.copy_id JOIN works w ON w.id = c.work_id
    WHERE p.file_id = new.id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
    INSERT INTO ranks_changed (root_id)
    SELECT new.id WHERE NOT EXISTS (SELECT 1 FROM copy_parts p WHERE p.file_id = new.id)
        AND new.id NOT IN (SELECT root_id FROM ranks_changed);
END;

CREATE TRIGGER ranks_part_added AFTER INSERT ON copy_parts
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM copies c JOIN works w ON w.id = c.work_id WHERE c.id = new.copy_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;

CREATE TRIGGER ranks_part_moved AFTER UPDATE OF position ON copy_parts
WHEN old.position IS NOT new.position
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM copies c JOIN works w ON w.id = c.work_id WHERE c.id = new.copy_id
        AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;

CREATE TRIGGER ranks_part_removed AFTER DELETE ON copy_parts
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM copies c JOIN works w ON w.id = c.work_id WHERE c.id = old.copy_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;

CREATE TRIGGER ranks_copy_moved AFTER UPDATE OF work_id ON copies
WHEN old.work_id IS NOT new.work_id
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT DISTINCT w.root_id FROM works w WHERE w.id IN (old.work_id, new.work_id) AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;

-- A copy removed whole: its parts go after it, when its work can't be
-- found from them any more.
CREATE TRIGGER ranks_copy_removed AFTER DELETE ON copies
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = old.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;

CREATE TRIGGER ranks_work_changed AFTER UPDATE OF root_id, parent_id, sort_title, "index", disc, kind ON works
WHEN old.root_id IS NOT new.root_id OR old.parent_id IS NOT new.parent_id
  OR old.sort_title IS NOT new.sort_title OR old."index" IS NOT new."index"
  OR old.disc IS NOT new.disc OR old.kind IS NOT new.kind
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT root FROM (SELECT old.root_id AS root UNION SELECT new.root_id)
    WHERE root NOT IN (SELECT root_id FROM ranks_changed);
END;

-- A work removed, its copies with it: its title's files, in no copy now,
-- are ranked on their own.
CREATE TRIGGER ranks_work_removed AFTER DELETE ON works
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT old.root_id WHERE old.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;

CREATE TRIGGER ranks_progress_added AFTER INSERT ON progress
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = new.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;

CREATE TRIGGER ranks_progress_changed AFTER UPDATE ON progress
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = new.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;

CREATE TRIGGER ranks_progress_removed AFTER DELETE ON progress
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = old.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;

CREATE TRIGGER ranks_state_added AFTER INSERT ON work_states
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = new.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;

CREATE TRIGGER ranks_state_changed AFTER UPDATE OF watched, last_watched, listed, hidden ON work_states
WHEN old.watched IS NOT new.watched OR old.last_watched IS NOT new.last_watched
  OR old.listed IS NOT new.listed OR old.hidden IS NOT new.hidden
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = new.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;

CREATE TRIGGER ranks_state_removed AFTER DELETE ON work_states
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = old.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;

CREATE TRIGGER ranks_unplayed AFTER DELETE ON history
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = old.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;

CREATE TRIGGER ranks_played AFTER INSERT ON history
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = new.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;

-- What's there now: every file last, by its path, until the first daily
-- ranking (soon after start, as it hasn't run) ranks them all.
INSERT INTO file_ranks (file_id, location_id, root_id, tier, key)
SELECT id, location_id, NULL, 5,
       '5' || '0000000000000000' || replace(lower(path), char(1), '') || char(1) || lower(hex(id))
           || '00000000000000000000000000000000000000000000000000000000000' || lower(hex(id))
FROM files;
