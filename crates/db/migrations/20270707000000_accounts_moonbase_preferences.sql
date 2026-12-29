-- Keep one projection per profile. json_patch removes the null (inherited)
-- switches. SQLite integers must become JSON Booleans, including false.
ALTER TABLE moonbase_settings RENAME TO moonbase_switches;

CREATE TABLE moonbase_settings (
    profile_id BLOB PRIMARY KEY REFERENCES profiles (id) ON DELETE CASCADE,
    updated INTEGER NOT NULL,
    settings TEXT NOT NULL CHECK (json_valid(settings) AND json_type(settings) = 'object')
) STRICT, WITHOUT ROWID;

INSERT INTO moonbase_settings (profile_id, updated, settings)
SELECT profile_id, updated, json_patch('{}', json_object(
    'global', json_object(
        'use24HourClock', json(CASE global_clock WHEN 1 THEN 'true' WHEN 0 THEN 'false' END),
        'autoplayNextEpisode', json(CASE global_autoplay WHEN 1 THEN 'true' WHEN 0 THEN 'false' END)),
    'desktop', json_object(
        'use24HourClock', json(CASE desktop_clock WHEN 1 THEN 'true' WHEN 0 THEN 'false' END),
        'autoplayNextEpisode', json(CASE desktop_autoplay WHEN 1 THEN 'true' WHEN 0 THEN 'false' END)),
    'mobile', json_object(
        'use24HourClock', json(CASE mobile_clock WHEN 1 THEN 'true' WHEN 0 THEN 'false' END),
        'autoplayNextEpisode', json(CASE mobile_autoplay WHEN 1 THEN 'true' WHEN 0 THEN 'false' END)),
    'tv', json_object(
        'use24HourClock', json(CASE tv_clock WHEN 1 THEN 'true' WHEN 0 THEN 'false' END),
        'autoplayNextEpisode', json(CASE tv_autoplay WHEN 1 THEN 'true' WHEN 0 THEN 'false' END))
)) FROM moonbase_switches;

DROP TABLE moonbase_switches;
