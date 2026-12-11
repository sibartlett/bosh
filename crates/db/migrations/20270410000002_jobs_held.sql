-- The `jobs` part: a job held in its class (`Done::HeldInClass`: a
-- download waiting for room) keeps its turn, but asks no running job to
-- stop for it, as what it waits for isn't what they hold
-- (overview.md#work-and-the-scheduler). Cleared when it next runs.
ALTER TABLE jobs ADD COLUMN held INTEGER NOT NULL DEFAULT 0;
