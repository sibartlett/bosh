-- The `playback` part: a converted file kept once no download needs it,
-- so another download of the same kind, for another device, takes it
-- without a second conversion (playback.md#converted-downloads).

-- When the last download that needed the file reached its device or
-- ended; NULL while one needs it. A kept file goes first to keep to the
-- budget or for disk space, oldest kept first, and after 30 days.
ALTER TABLE download_files ADD COLUMN kept INTEGER;

-- The copy's file it was made from, as it was then: its id, size and
-- time, `{file}:{size}:{modified}`. A kept file whose copy's file is no
-- longer so (replaced, or written again) isn't taken, and goes.
ALTER TABLE download_files ADD COLUMN source TEXT;

CREATE INDEX download_files_by_kept ON download_files (kept) WHERE kept IS NOT NULL;
