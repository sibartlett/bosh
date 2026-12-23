-- What a device playing is called, kept for each profile it plays as
-- rather than by its id alone: browsers of two accounts may say the same
-- id, and one's plays took the other's name in History. Only plays under
-- way read it, and each is described as it's asked for, so nothing is
-- carried over.
DROP TABLE play_devices;

CREATE TABLE play_devices (
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    id BLOB NOT NULL,                      -- playback's id for the device
    kind TEXT NOT NULL,                    -- browser, jellyfin, cast, airplay
    name TEXT NOT NULL,
    app TEXT NOT NULL DEFAULT '',
    app_version TEXT NOT NULL DEFAULT '',
    seen INTEGER NOT NULL,
    PRIMARY KEY (profile_id, id)
) WITHOUT ROWID;
