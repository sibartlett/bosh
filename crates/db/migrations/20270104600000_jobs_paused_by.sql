-- The `jobs` part: who paused a kind (specs/web.md#activity, Tasks says
-- who paused it and when). A kind paused before this step names no one.
ALTER TABLE job_kinds_paused ADD COLUMN paused_by BLOB; -- the profile's id; NULL when not known
