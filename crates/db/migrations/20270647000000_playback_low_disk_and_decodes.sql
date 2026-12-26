-- When a disk counts as low (ops.md#disk-space, Settings → Playback): less
-- free than this many GB (1,000,000,000 bytes), or than this share of it in
-- percent, whichever is less.
ALTER TABLE playback_settings ADD COLUMN low_disk_gb INTEGER NOT NULL DEFAULT 5;
ALTER TABLE playback_settings ADD COLUMN low_disk_percent INTEGER NOT NULL DEFAULT 5;

-- The video a browser says it plays from a file it keeps, beyond the H.264
-- every one does (playback.md#converted-downloads): a JSON array of `hevc`
-- and `hevc10`. Null where it hasn't said: none.
ALTER TABLE account_devices ADD COLUMN decodes TEXT;

-- What a converted file's video needs of its device, named as there, where it
-- was copied as it is: null for H.264.
ALTER TABLE download_files ADD COLUMN video TEXT;
