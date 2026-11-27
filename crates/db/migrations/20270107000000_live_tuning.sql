-- The `live` part, tuning (live.md#tuning): the pause buffer's settings,
-- and feeds that didn't play when tuned, offline until they play again.

-- The pause buffer every tuner keeps: 1 to 60 minutes, held on disk in
-- the cache, at most this many megabytes a tuner.
ALTER TABLE live_settings ADD COLUMN buffer_minutes INTEGER NOT NULL DEFAULT 5;
ALTER TABLE live_settings ADD COLUMN buffer_megabytes INTEGER NOT NULL DEFAULT 4096;

-- When a feed was tuned and gave nothing (no answer, a 404, no data):
-- offline until it plays, tried again in the background. Apart from
-- `offline_since`, which a lapsed account sets and a refresh clears.
ALTER TABLE live_feeds ADD COLUMN unplayable_since INTEGER;
-- When a feed that didn't play was last tried again in the background.
ALTER TABLE live_feeds ADD COLUMN unplayable_tried INTEGER;
