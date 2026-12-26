-- Finds the files in a folder, whatever its case, without reading every path
-- of the location: a new episode's show is looked for by its folder
-- (scanning.md). The path comes first, so that queries for a location's files
-- keep to the smaller indexes that begin with it.
CREATE INDEX files_by_folder ON files (path COLLATE NOCASE, location_id);
