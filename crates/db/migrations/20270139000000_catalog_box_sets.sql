-- The `catalog` part: box sets (catalog.md#box-sets), TMDB's film series
-- as their own kind of thing, apart from collections. Nothing of the
-- collections the server used to make for them is kept
-- (catalog.md#from-collections-to-box-sets).

-- A box set: one for the whole server for each set its movies are in,
-- whatever libraries they're in. Its name and summary are the provider's,
-- as given; `hidden` is an administrator's; `parts_fetched` is when its
-- parts were last read from the provider (NULL until then, when it lists
-- the films the server has), and `stale` asks for them again: raised as a
-- film's metadata is written, so its parts follow its films' refreshes,
-- and cleared only when what was read answers the mark it was read for.
CREATE TABLE box_sets (
    id                BLOB PRIMARY KEY,
    -- `tmdb`, and the provider's own id for the set.
    provider          TEXT NOT NULL,
    provider_id       TEXT NOT NULL,
    name              TEXT NOT NULL,
    sort_name         TEXT NOT NULL,
    summary           TEXT,
    hidden            INTEGER NOT NULL DEFAULT 0,
    parts_fetched     INTEGER,
    stale             INTEGER NOT NULL DEFAULT 1,
    created           INTEGER NOT NULL,
    seq               INTEGER NOT NULL
);
CREATE UNIQUE INDEX box_sets_by_provider ON box_sets (provider, provider_id);
CREATE INDEX box_sets_stale ON box_sets (id) WHERE stale > 0;

-- Every film the provider lists in a box set, in release order (the
-- provider's where dates tie): its id there, title and release date. A
-- part the server has is found by `work_ids`; the rest are films it
-- doesn't have, kept without pictures.
CREATE TABLE box_set_parts (
    box_set_id        BLOB NOT NULL REFERENCES box_sets (id) ON DELETE CASCADE,
    position          INTEGER NOT NULL,
    provider_id       TEXT NOT NULL,
    title             TEXT NOT NULL,
    date              TEXT,
    PRIMARY KEY (box_set_id, position)
) WITHOUT ROWID;

-- The box sets, from what the movies' metadata says; their parts and
-- pictures come at the next refresh.
INSERT INTO box_sets (id, provider, provider_id, name, sort_name, created, seq)
SELECT randomblob(16), provider, value, title,
       CASE
           WHEN lower(title) LIKE 'the _%' THEN ltrim(substr(lower(trim(title)), 5))
           WHEN lower(title) LIKE 'a _%' THEN ltrim(substr(lower(trim(title)), 3))
           WHEN lower(title) LIKE 'an _%' THEN ltrim(substr(lower(trim(title)), 4))
           ELSE lower(trim(title))
       END,
       CAST(unixepoch('subsec') * 1000 AS INTEGER),
       (SELECT value FROM catalog_seq WHERE id = 1)
FROM (SELECT provider, value, min(title) AS title FROM work_box_sets GROUP BY provider, value);

-- A box set goes with the last of its films.
CREATE TRIGGER work_box_sets_removed AFTER DELETE ON work_box_sets
BEGIN
    DELETE FROM box_sets WHERE provider = old.provider AND provider_id = old.value
        AND NOT EXISTS (SELECT 1 FROM work_box_sets WHERE provider = old.provider AND value = old.value);
END;
CREATE TRIGGER work_box_sets_changed AFTER UPDATE OF provider, value ON work_box_sets
WHEN old.provider IS NOT new.provider OR old.value IS NOT new.value
BEGIN
    DELETE FROM box_sets WHERE provider = old.provider AND provider_id = old.value
        AND NOT EXISTS (SELECT 1 FROM work_box_sets WHERE provider = old.provider AND value = old.value);
END;

-- A box set's name in search, as a collection's is.
INSERT INTO search_names (kind, id, name) SELECT 'box_set', id, name FROM box_sets;
CREATE TRIGGER box_sets_leave_search AFTER DELETE ON box_sets
BEGIN
    DELETE FROM search_names WHERE kind = 'box_set' AND id = old.id;
END;

-- The collections the server made for box sets go, with their works, ids,
-- posters and row pins; the rows left keep their order.
DELETE FROM collections WHERE kind = 'provider';
UPDATE collections SET home_position = placed.n
FROM (SELECT id AS this, row_number() OVER (ORDER BY home_position, id) AS n
      FROM collections WHERE home_position IS NOT NULL) AS placed
WHERE collections.id = placed.this;
UPDATE collections SET library_position = placed.n
FROM (SELECT id AS this, row_number() OVER (PARTITION BY library_id ORDER BY library_position, id) AS n
      FROM collections WHERE library_position IS NOT NULL) AS placed
WHERE collections.id = placed.this;
-- Their category: one an administrator put another collection in leaves
-- it uncategorized.
DELETE FROM collection_categories WHERE builtin = 'box_sets';
-- "Make collections from TMDB".
UPDATE libraries SET settings = json_remove(settings, '$.collections.tmdb')
WHERE json_extract(settings, '$.collections.tmdb') IS NOT NULL;
UPDATE libraries SET settings = json_remove(settings, '$.collections')
WHERE json_extract(settings, '$.collections') = '{}';

-- A box set's poster and backdrop are rows of `artwork` as a work's are,
-- with the box set as their owner: fetched, chosen and stored the same
-- way. The table is made again for the owner, either a work or a box set.
DROP TRIGGER works_fetch_tier_changed;
CREATE TABLE artwork_owned (
    id                BLOB PRIMARY KEY,
    work_id           BLOB REFERENCES works (id) ON DELETE CASCADE,
    box_set_id        BLOB REFERENCES box_sets (id) ON DELETE CASCADE,
    -- A box set's poster an administrator chose from one of its films:
    -- that film's poster, whatever it is now, shown to whoever may see the
    -- film. Nothing of its own is kept.
    film_id           BLOB REFERENCES works (id) ON DELETE CASCADE,
    kind              TEXT NOT NULL,
    -- owner, local, embedded, provider, generated
    source            TEXT NOT NULL,
    language          TEXT,
    -- The picture, once fetched; NULL until then.
    blob              TEXT,
    -- Where a provider's comes from, to fetch it when it's chosen.
    url               TEXT,
    width             INTEGER,
    height            INTEGER,
    -- The provider's own rank within its kind, best first.
    rank              INTEGER NOT NULL DEFAULT 0,
    -- The one shown for its kind.
    chosen            INTEGER NOT NULL DEFAULT 0,
    fetch_tries       INTEGER NOT NULL DEFAULT 0,
    fetch_retry_at    INTEGER,
    fetch_error       TEXT,
    fetch_tier        INTEGER NOT NULL DEFAULT 4,
    CHECK ((work_id IS NULL) != (box_set_id IS NULL)),
    CHECK (film_id IS NULL OR (box_set_id IS NOT NULL AND source = 'owner' AND blob IS NULL))
);
INSERT INTO artwork_owned (id, work_id, kind, source, language, blob, url, width, height, rank, chosen,
                           fetch_tries, fetch_retry_at, fetch_error, fetch_tier)
SELECT id, work_id, kind, source, language, blob, url, width, height, rank, chosen,
       fetch_tries, fetch_retry_at, fetch_error, fetch_tier
FROM artwork;
DROP TABLE artwork;
ALTER TABLE artwork_owned RENAME TO artwork;

CREATE INDEX artwork_by_work ON artwork (work_id, kind, chosen DESC, rank);
CREATE INDEX artwork_by_box_set ON artwork (box_set_id, kind, chosen DESC, rank) WHERE box_set_id IS NOT NULL;
CREATE INDEX artwork_by_film ON artwork (film_id) WHERE film_id IS NOT NULL;
CREATE INDEX artwork_by_blob ON artwork (blob) WHERE blob IS NOT NULL;
CREATE INDEX artwork_to_take_over ON artwork (id) WHERE chosen = 1 AND source = 'provider' AND rank != 0;
CREATE INDEX artwork_by_provider_rank ON artwork (work_id, kind, rank, id) WHERE source = 'provider';
CREATE INDEX artwork_to_fetch ON artwork (fetch_tier, id, fetch_retry_at)
WHERE chosen = 1 AND blob IS NULL AND url IS NOT NULL;

-- Each picture's tier (catalog.md#artwork), as before, with a box set's
-- beside the top-level works': its poster with their posters, its
-- backdrop with their other pictures.
CREATE TRIGGER artwork_fetch_tier_recorded AFTER INSERT ON artwork
BEGIN
    UPDATE artwork SET fetch_tier = CASE
        WHEN new.box_set_id IS NOT NULL THEN CASE WHEN new.kind = 'poster' THEN 0 ELSE 1 END
        ELSE coalesce((
            SELECT CASE
                     WHEN w.parent_id IS NULL AND new.kind IN ('poster', 'square') THEN 0
                     WHEN w.parent_id IS NULL THEN 1
                     WHEN w.kind IN ('season', 'album', 'video_group') AND new.kind IN ('poster', 'square') THEN 2
                     WHEN w.kind IN ('season', 'album', 'video_group') THEN 3
                     ELSE 4
                   END
            FROM works w WHERE w.id = new.work_id), 4)
        END
    WHERE id = new.id;
END;

CREATE TRIGGER artwork_fetch_tier_changed AFTER UPDATE OF work_id, box_set_id, kind ON artwork
WHEN old.work_id IS NOT new.work_id OR old.box_set_id IS NOT new.box_set_id OR old.kind IS NOT new.kind
BEGIN
    UPDATE artwork SET fetch_tier = CASE
        WHEN new.box_set_id IS NOT NULL THEN CASE WHEN new.kind = 'poster' THEN 0 ELSE 1 END
        ELSE coalesce((
            SELECT CASE
                     WHEN w.parent_id IS NULL AND new.kind IN ('poster', 'square') THEN 0
                     WHEN w.parent_id IS NULL THEN 1
                     WHEN w.kind IN ('season', 'album', 'video_group') AND new.kind IN ('poster', 'square') THEN 2
                     WHEN w.kind IN ('season', 'album', 'video_group') THEN 3
                     ELSE 4
                   END
            FROM works w WHERE w.id = new.work_id), 4)
        END
    WHERE id = new.id;
END;

CREATE TRIGGER works_fetch_tier_changed AFTER UPDATE OF kind, parent_id ON works
WHEN old.kind IS NOT new.kind OR old.parent_id IS NOT new.parent_id
BEGIN
    UPDATE artwork SET fetch_tier = CASE
             WHEN new.parent_id IS NULL AND artwork.kind IN ('poster', 'square') THEN 0
             WHEN new.parent_id IS NULL THEN 1
             WHEN new.kind IN ('season', 'album', 'video_group') AND artwork.kind IN ('poster', 'square') THEN 2
             WHEN new.kind IN ('season', 'album', 'video_group') THEN 3
             ELSE 4
           END
    WHERE work_id = new.id;
END;
