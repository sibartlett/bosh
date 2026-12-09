-- A movie's NFO written as an episode's (`<episodedetails>`, as some tools
-- write beside every video they save) describes the movie now
-- (scanning.md#sidecars). Earlier scans read such a file as saying nothing,
-- and a scan reads an NFO again only when its size or time changes: a size
-- no file has makes the next scan read again each movie's NFO that gave
-- nothing (no ids, no title, no fields). Shows' libraries read NFOs as
-- they did.
UPDATE files
SET sidecars = (
    SELECT json_group_array(json(CASE
        WHEN json_extract(e.value, '$.kind') = 'nfo'
            AND json_extract(e.value, '$.said') IS NOT 1
            AND json_extract(e.value, '$.title') IS NULL
            AND json_array_length(json_extract(e.value, '$.ids')) = 0
        THEN json_set(e.value, '$.size', -1)
        ELSE e.value
    END) ORDER BY e.key)
    FROM json_each(files.sidecars) AS e
)
WHERE location_id IN (
    SELECT l.id FROM locations l JOIN libraries b ON b.id = l.library_id WHERE b.kind <> 'shows'
)
-- Files with an NFO alone; one that gave something is written back as it was.
AND sidecars LIKE '%"nfo"%';
