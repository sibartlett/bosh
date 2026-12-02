-- The `catalog` part: the folders in a location its last scan couldn't
-- read, as a JSON array of paths (1,000 at most), so the next scan knows
-- which have just become unreadable and records them as failures
-- (scanning.md#scans). NULL until a scan has read the location.
ALTER TABLE locations ADD COLUMN unreadable TEXT;
