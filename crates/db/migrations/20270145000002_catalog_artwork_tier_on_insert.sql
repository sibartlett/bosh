-- The `catalog` part: a picture's fetch tier (catalog.md#artwork) is
-- written as the picture is recorded, by the catalog's own inserts. The
-- trigger that wrote it after each insert stays for any other, but only
-- writes when the tier given isn't the one it works out: a second write
-- for every picture recorded is saved.
DROP TRIGGER artwork_fetch_tier_recorded;

CREATE TRIGGER artwork_fetch_tier_recorded AFTER INSERT ON artwork
WHEN new.fetch_tier IS NOT CASE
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
