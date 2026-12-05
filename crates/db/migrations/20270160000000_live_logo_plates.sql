-- The plate a channel's logo sits on (live.md#logos), read from the logo's
-- outer edge once it's fetched: 'dark', 'light', 'panel' or 'mid'. NULL
-- until it's fetched; logos fetched before this are read at start, from
-- the copies kept in blobs/.
ALTER TABLE live_channels ADD COLUMN logo_plate TEXT;
