-- The `catalog` part: what a probe found wrong with a file
-- (scanning.md#errors), and finding the files still to probe.

-- Why the transcoder couldn't read the file, when its probe failed for
-- good (FFprobe rejected it). `probe_version` is then the prober that
-- failed, so the file isn't probed again until it changes or a newer
-- prober comes; `probe` stays NULL.
ALTER TABLE files ADD COLUMN probe_error TEXT;

-- The probe job looks for files with no probe, or an older prober's, by
-- location.
CREATE INDEX files_by_probe ON files (location_id, probe_version);
