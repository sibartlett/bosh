-- The `jobs` part (overview.md#work-and-the-scheduler): a job hurried
-- while it ran (`Jobs::hurry`, what it waited for has come) doesn't wait
-- out the `Done::After` or `Done::Held` its run ends with, but runs again
-- at once. One that ends otherwise isn't run again for it.
ALTER TABLE jobs ADD COLUMN hurried INTEGER NOT NULL DEFAULT 0 CHECK (hurried IN (0, 1));
