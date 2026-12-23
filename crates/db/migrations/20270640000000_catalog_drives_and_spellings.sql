-- Drives mounted inside a location (scanning.md#finding-changes): a scan
-- finds a folder on another file system than its parent's, and keeps which.
-- One folder has several when drives take turns at it.
CREATE TABLE location_drives (
    id                BLOB PRIMARY KEY,
    location_id       BLOB NOT NULL REFERENCES locations (id) ON DELETE CASCADE,
    -- The folder it's mounted at, from the location's root.
    path              TEXT NOT NULL,
    -- What tells it from another drive at the same folder (sources.md);
    -- NULL where its file system doesn't say.
    identity          TEXT,
    -- Whether the last scan found it there: a new file under its folder is
    -- on it.
    present           INTEGER NOT NULL
) WITHOUT ROWID;

CREATE INDEX location_drives_by_location ON location_drives (location_id, path);

-- The drive a file was last seen on. A missing file that still has one is
-- held: its drive is away, so it isn't taken for gone. A scan that finds
-- the drive without the file clears it.
ALTER TABLE files ADD COLUMN drive_id BLOB REFERENCES location_drives (id);

CREATE INDEX files_by_drive ON files (drive_id) WHERE drive_id IS NOT NULL;

-- Whoever writes a file there (a scan, a recording), it's on the drive last
-- found mounted deepest above it.
CREATE TRIGGER file_on_drive_added AFTER INSERT ON files
WHEN EXISTS (SELECT 1 FROM location_drives d WHERE d.location_id = new.location_id AND d.present = 1) BEGIN
    UPDATE files SET drive_id = (
        SELECT d.id FROM location_drives d
        WHERE d.location_id = new.location_id AND d.present = 1
          AND substr(new.path, 1, length(d.path) + 1) = d.path || '/'
        ORDER BY length(d.path) DESC LIMIT 1
    ) WHERE id = new.id;
END;

CREATE TRIGGER file_on_drive_moved AFTER UPDATE OF path, location_id ON files
WHEN new.drive_id IS NOT NULL
    OR EXISTS (SELECT 1 FROM location_drives d WHERE d.location_id = new.location_id AND d.present = 1) BEGIN
    UPDATE files SET drive_id = (
        SELECT d.id FROM location_drives d
        WHERE d.location_id = new.location_id AND d.present = 1
          AND substr(new.path, 1, length(d.path) + 1) = d.path || '/'
        ORDER BY length(d.path) DESC LIMIT 1
    ) WHERE id = new.id;
END;

-- The files that hide their copies: a whole drive's held files, which may
-- be away for months, aren't read to find them, nor is any file's row.
CREATE INDEX files_hidden ON files (missing_since, location_id, id, drive_id)
WHERE missing_since IS NOT NULL AND drive_id IS NULL;

-- As 20270631120000_catalog_visible_copies.sql has it, but for held files:
-- they show as missing, never hidden.
DROP VIEW visible_copies;
DROP VIEW hidden_copies;
CREATE VIEW hidden_copies (copy_id) AS
SELECT DISTINCT p.copy_id FROM files f
CROSS JOIN locations l ON l.id = f.location_id
CROSS JOIN copy_parts p ON p.file_id = f.id
WHERE f.missing_since IS NOT NULL AND f.drive_id IS NULL AND l.holding = 0;
CREATE VIEW visible_copies AS
SELECT * FROM copies WHERE id NOT IN (SELECT copy_id FROM hidden_copies);

-- A name as search spells it: the letters FTS5 keeps as they are and people
-- also write with plain ones ("cœur" as "coeur", "Straße" as "Strasse")
-- are written so. `plain` in crates/catalog/src/search.rs spells a query's
-- the same way.
ALTER TABLE search_names ADD COLUMN words TEXT GENERATED ALWAYS AS (
    replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(name,
        'œ', 'oe'), 'Œ', 'oe'), 'æ', 'ae'), 'Æ', 'ae'), 'ß', 'ss'), 'ẞ', 'ss'), 'ł', 'l'), 'Ł', 'l'),
        'ø', 'o'), 'Ø', 'o'), 'đ', 'd'), 'Đ', 'd'), 'ı', 'i')
) VIRTUAL;

-- The indexes read that instead of the name, those of names already here
-- included.
DROP TRIGGER search_names_added;
DROP TRIGGER search_names_removed;
DROP TRIGGER search_names_changed;
DROP TABLE search_words;
DROP TABLE search_chars;

CREATE VIRTUAL TABLE search_words USING fts5 (
    words,
    content = 'search_names',
    content_rowid = 'rowid',
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE VIRTUAL TABLE search_chars USING fts5 (
    words,
    content = 'search_names',
    content_rowid = 'rowid',
    tokenize = 'trigram'
);

INSERT INTO search_words (search_words) VALUES ('rebuild');
INSERT INTO search_chars (search_chars) VALUES ('rebuild');

CREATE TRIGGER search_names_added AFTER INSERT ON search_names BEGIN
    INSERT INTO search_words (rowid, words) VALUES (new.rowid, new.words);
    INSERT INTO search_chars (rowid, words) VALUES (new.rowid, new.words);
END;

CREATE TRIGGER search_names_removed AFTER DELETE ON search_names BEGIN
    INSERT INTO search_words (search_words, rowid, words) VALUES ('delete', old.rowid, old.words);
    INSERT INTO search_chars (search_chars, rowid, words) VALUES ('delete', old.rowid, old.words);
END;

CREATE TRIGGER search_names_changed AFTER UPDATE OF name ON search_names BEGIN
    INSERT INTO search_words (search_words, rowid, words) VALUES ('delete', old.rowid, old.words);
    INSERT INTO search_chars (search_chars, rowid, words) VALUES ('delete', old.rowid, old.words);
    INSERT INTO search_words (rowid, words) VALUES (new.rowid, new.words);
    INSERT INTO search_chars (rowid, words) VALUES (new.rowid, new.words);
END;

-- People's names are kept folded, in lower case already.
UPDATE people SET folded =
    replace(replace(replace(replace(replace(replace(replace(folded,
        'œ', 'oe'), 'æ', 'ae'), 'ß', 'ss'), 'ł', 'l'), 'ø', 'o'), 'đ', 'd'), 'ı', 'i')
WHERE folded GLOB '*[œæßłøđı]*';
