-- Playback's: the quality a profile last chose on each of its devices
-- (playback.md#quality). A device without one plays at Automatic. The
-- profile and the device are plain columns, as the catalog's people's
-- data is: the device id is the player's own word.
CREATE TABLE playback_qualities (
    profile_id BLOB NOT NULL,
    device_id BLOB NOT NULL,
    quality TEXT NOT NULL,      -- original, auto, 30m, 15m, 20m, 12m, 8m, 4m, 2m
    chosen INTEGER NOT NULL,    -- unix seconds
    PRIMARY KEY (profile_id, device_id)
) WITHOUT ROWID;

CREATE INDEX playback_qualities_by_time ON playback_qualities (profile_id, chosen);
