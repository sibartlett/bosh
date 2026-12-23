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
