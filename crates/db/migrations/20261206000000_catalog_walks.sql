-- The `catalog` part: walking locations on a schedule
-- (scanning.md#finding-changes).

-- When a scan of the whole location last began, in milliseconds since 1970:
-- a watched location is walked again a day after, one that isn't after
-- six hours.
ALTER TABLE locations ADD COLUMN walked_at INTEGER;
