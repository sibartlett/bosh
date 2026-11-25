-- The `catalog` part: a title and year read from a file's name are
-- `generated` (catalog.md#where-values-come-from), not `local`, which is an
-- NFO's. Works scanned before were marked `local`; until NFOs are read
-- nothing else is, so on a work not yet identified both are the name's.
UPDATE works SET field_sources = json_set(field_sources, '$.title', 'generated')
WHERE origin = 'unidentified' AND json_valid(field_sources) AND json_extract(field_sources, '$.title') = 'local';

UPDATE works SET field_sources = json_set(field_sources, '$.year', 'generated')
WHERE origin = 'unidentified' AND json_valid(field_sources) AND json_extract(field_sources, '$.year') = 'local';
