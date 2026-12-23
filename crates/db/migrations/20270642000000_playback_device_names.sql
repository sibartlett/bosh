-- Which naming of an account's device is the latest
-- (playback.md#an-accounts-devices): each time the person names a device,
-- or removes one, takes the next version here, and a device's record holds
-- its latest. The names shown while devices are connected go by it, so an
-- older one arriving late never replaces a newer. Kept apart from the
-- records so it never goes back: a device removed, then recorded and named
-- again, goes on from here.
CREATE TABLE account_device_names (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    version INTEGER NOT NULL
);
INSERT INTO account_device_names (id, version) VALUES (1, 0);

ALTER TABLE account_devices ADD COLUMN version INTEGER NOT NULL DEFAULT 0;
