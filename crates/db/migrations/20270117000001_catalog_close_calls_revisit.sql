-- The `catalog` part (scanning.md#needs-a-match): a close call settled
-- without the copy's runtime (by votes, popularity, the provider's order,
-- or taken by its title alone by the year) while the probe was yet to read
-- its files is decided again once it has, as it would have been had the
-- runtime been known. What the work was searched for as (its files' names)
-- is kept for that. Close calls kept before this have none, and aren't.
ALTER TABLE match_close_calls ADD COLUMN asked_title TEXT;
ALTER TABLE match_close_calls ADD COLUMN asked_year INTEGER;
-- 1 while it waits to be decided again.
ALTER TABLE match_close_calls ADD COLUMN revisit INTEGER NOT NULL DEFAULT 0 CHECK (revisit IN (0, 1));
CREATE INDEX match_close_calls_to_revisit ON match_close_calls (work_id) WHERE revisit = 1;
