-- The `jobs` part (overview.md#work-and-the-scheduler): what a run that
-- ended `waiting` waits for, as its job names it (`files`, `plex`,
-- `sign_in`, `backup`, `provider`, `sources`), for History to say so
-- (web.md#activity). NULL where it named none, and for other outcomes.
ALTER TABLE job_runs ADD COLUMN waiting_for TEXT;
