-- When a download's file was first seen converting, this time (ms since
-- 1970), and how far it had come then, so how long it has left is said
-- from the rate it has gone at since (playback.md#converted-downloads);
-- NULL until the transcoder says it has begun.
ALTER TABLE download_files ADD COLUMN started INTEGER;
ALTER TABLE download_files ADD COLUMN started_progress REAL;
