-- The `catalog` part: since when a location has been offline, and when its
-- last scan that read it to the end began, for Settings → Libraries and
-- Home (scanning.md#progress). `offline_since` is NULL while it's online,
-- and for one already offline before this step, until it's back and goes
-- again. `scanned_at` is NULL until a scan finishes: a location without
-- one is having its first. Locations walked before this step, with files
-- found, have had theirs, as far as can be told.
ALTER TABLE locations ADD COLUMN offline_since INTEGER;
ALTER TABLE locations ADD COLUMN scanned_at INTEGER;
UPDATE locations SET scanned_at = walked_at
WHERE walked_at IS NOT NULL AND EXISTS (SELECT 1 FROM files f WHERE f.location_id = locations.id);

-- The candidates' posters Bosh has served (scanning.md#needs-a-match), by
-- the provider and the picture's name the address ends in: fetched once,
-- and served from the blob store after.
CREATE TABLE candidate_posters (
    provider TEXT NOT NULL,                -- 'tmdb'
    file TEXT NOT NULL,                    -- 'abc.jpg'
    blob TEXT NOT NULL,                    -- its hash in the blob store
    PRIMARY KEY (provider, file)
);
