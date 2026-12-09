-- The `playback` part: the disk budget for converted downloads'
-- `conversions/` (playback.md#converted-downloads, Settings → Playback),
-- in GB (1,000,000,000 bytes), in place of the 50 GB for everyone. Past
-- it, a new conversion first evicts the oldest file no device is
-- collecting.
ALTER TABLE playback_settings ADD COLUMN conversions_budget_gb INTEGER NOT NULL DEFAULT 50;

-- Ended downloads, by when they ended: removed 30 days after.
CREATE INDEX downloads_by_ended ON downloads (ended) WHERE ended IS NOT NULL;
-- Files by when they were made, for the grace period and the budget.
CREATE INDEX download_files_by_ready ON download_files (state, ready);
