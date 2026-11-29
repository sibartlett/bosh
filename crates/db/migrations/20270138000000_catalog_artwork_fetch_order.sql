-- The `catalog` part: the order pictures are fetched in
-- (catalog.md#artwork), what's seen first, first. Each picture keeps its
-- tier, from its work's kind and place:
--   0  a poster or cover of a work at the top of its tree (movie, show…)
--   1  that work's other pictures (backdrop, logo…)
--   2  a poster or cover of a work that holds others (season, album, group)
--   3  that work's other pictures
--   4  the rest (episodes' stills, tracks, extras)
-- Kept here, so every path that records a picture, or moves a work, keeps
-- it; the fetch job reads the pictures to fetch by it, through an index,
-- instead of sorting them all on every page.
ALTER TABLE artwork ADD COLUMN fetch_tier INTEGER NOT NULL DEFAULT 4;

UPDATE artwork SET fetch_tier = coalesce((
    SELECT CASE
             WHEN w.parent_id IS NULL AND artwork.kind IN ('poster', 'square') THEN 0
             WHEN w.parent_id IS NULL THEN 1
             WHEN w.kind IN ('season', 'album', 'video_group') AND artwork.kind IN ('poster', 'square') THEN 2
             WHEN w.kind IN ('season', 'album', 'video_group') THEN 3
             ELSE 4
           END
    FROM works w WHERE w.id = artwork.work_id), 4);

CREATE TRIGGER artwork_fetch_tier_recorded AFTER INSERT ON artwork
BEGIN
    UPDATE artwork SET fetch_tier = coalesce((
        SELECT CASE
                 WHEN w.parent_id IS NULL AND new.kind IN ('poster', 'square') THEN 0
                 WHEN w.parent_id IS NULL THEN 1
                 WHEN w.kind IN ('season', 'album', 'video_group') AND new.kind IN ('poster', 'square') THEN 2
                 WHEN w.kind IN ('season', 'album', 'video_group') THEN 3
                 ELSE 4
               END
        FROM works w WHERE w.id = new.work_id), 4)
    WHERE id = new.id;
END;

CREATE TRIGGER artwork_fetch_tier_changed AFTER UPDATE OF work_id, kind ON artwork
WHEN old.work_id IS NOT new.work_id OR old.kind IS NOT new.kind
BEGIN
    UPDATE artwork SET fetch_tier = coalesce((
        SELECT CASE
                 WHEN w.parent_id IS NULL AND new.kind IN ('poster', 'square') THEN 0
                 WHEN w.parent_id IS NULL THEN 1
                 WHEN w.kind IN ('season', 'album', 'video_group') AND new.kind IN ('poster', 'square') THEN 2
                 WHEN w.kind IN ('season', 'album', 'video_group') THEN 3
                 ELSE 4
               END
        FROM works w WHERE w.id = new.work_id), 4)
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

-- The pictures to fetch, in the order they're fetched; their waits too, so
-- those waiting are passed over in the index alone.
DROP INDEX artwork_to_fetch;
CREATE INDEX artwork_to_fetch ON artwork (fetch_tier, id, fetch_retry_at)
WHERE chosen = 1 AND blob IS NULL AND url IS NOT NULL;
