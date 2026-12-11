-- A job that failed for good, whose failure its handler couldn't record on
-- its subject (overview.md#work-and-the-scheduler): how many times recording
-- it has failed, 0 for a job that isn't giving up. The row stays, with the
-- job's error in last_error, and the queue tries recording it again at
-- not_before, in place of running the job. Queued again meanwhile, it runs
-- as new instead.
ALTER TABLE jobs ADD COLUMN giving_up INTEGER NOT NULL DEFAULT 0;
