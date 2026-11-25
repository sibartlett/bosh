-- The `catalog` part: what a probe found wrong with a file
-- (scanning.md#errors), and finding the files still to probe.

-- Why the transcoder couldn't read the file, when its probe failed for
-- good (FFprobe rejected it). `probe_version` is then the prober that
-- failed, so the file isn't probed again until it changes, a scan is
-- asked for, or a newer prober comes; `probe` stays NULL.
ALTER TABLE files ADD COLUMN probe_error TEXT;

-- A file that couldn't be probed now (gone, a share asleep): how many
-- times in a row, and when it's tried again, which holds while the file's
-- `change_seq` is `probe_retry_seq` (a change tries it at once).
ALTER TABLE files ADD COLUMN probe_tries INTEGER NOT NULL DEFAULT 0;
ALTER TABLE files ADD COLUMN probe_retry_at INTEGER;
ALTER TABLE files ADD COLUMN probe_retry_seq INTEGER;

-- The probe job looks for files with no probe, or an older prober's, by
-- location.
CREATE INDEX files_by_probe ON files (location_id, probe_version);
