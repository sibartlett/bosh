-- The `playback` part: a converted file kept once no download needs it,
-- so another download of the same kind, for another device, takes it
-- without a second conversion (playback.md#converted-downloads).

-- When the last download that needed the file reached its device or
-- ended; NULL while one needs it. A kept file goes first to keep to the
-- budget or for disk space, oldest kept first, and after 30 days.
ALTER TABLE download_files ADD COLUMN kept INTEGER;

CREATE INDEX download_files_by_kept ON download_files (kept) WHERE kept IS NOT NULL;
