-- The `backups` part: why a backup failed, as a code the client words
-- (api.md#languages), with what goes in its words as a JSON object of
-- text (`folder`, and `said`: what the system said), beside `error`,
-- which keeps it in English for logs and tools. NULL for a run that
-- worked, or one that failed before codes: shown by `error`.
ALTER TABLE backup_runs ADD COLUMN error_code TEXT;
ALTER TABLE backup_runs ADD COLUMN error_values TEXT;
