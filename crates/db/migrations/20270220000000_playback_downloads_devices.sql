-- The `playback` part: devices renamed and removed, "remove downloads once
-- watched", Jellyfin apps' devices, no time limit on a download kept on a
-- device, every download for one device (playback.md#converted-downloads);
-- and each profile's
-- download permissions (accounts.md#limits).

-- The name the person gave a device, kept apart from the one it sends of
-- itself (`name`), which never replaces it; NULL for its own.
ALTER TABLE download_devices ADD COLUMN chosen TEXT;
-- 1 when the device removes a download once it's watched there.
ALTER TABLE download_devices ADD COLUMN remove_watched INTEGER NOT NULL DEFAULT 0;
-- A Jellyfin app's device (jellyfin.md#downloads): the app, as it names
-- itself ("Swiftfin"); NULL for a browser. One a profile's downloads may be
-- limited to, which never collects converted downloads (`keeps` is 0).
ALTER TABLE download_devices ADD COLUMN app TEXT;
-- The app's own `DeviceId`, as it signs in with it: removing the device
-- signs the app out there (jellyfin.md#downloads). NULL for a browser.
ALTER TABLE download_devices ADD COLUMN app_device_id TEXT;

-- Since when a conversion waits for a disk that can't hold its file even
-- with every other converted file gone; it fails after a day of it.
ALTER TABLE download_files ADD COLUMN no_room_since INTEGER;

-- A download on a device no longer runs out: one that did is a failure of
-- its device's, listed until 30 days after it ended, as failures are.
UPDATE downloads SET state = 'failed', error = 'device', remove = 0, ended = IFNULL(ended, asked)
WHERE state = 'expired';

-- A download canceled while its device collected it went on to wait for the
-- device to say it was gone, which it never would: it goes now, as one
-- canceled does, and the daily clear-up lets its file go.
DELETE FROM downloads
WHERE remove = 1 AND state IN ('queued', 'converting', 'ready', 'collecting', 'waiting');

-- A download is always for one device: none is for "any of my devices"
-- any more (none was asked for so).
DELETE FROM downloads WHERE device_id IS NULL;
ALTER TABLE downloads DROP COLUMN collector;

-- The three download permissions (accounts.md#limits), from the one switch
-- before, never switching anything on: a main profile has all three; any
-- other keeps downloads as it had them (off when unset, the old default),
-- on any device, and neither sends nor manages until its limits say.
UPDATE profile_limits
SET limits = json_set(limits,
    '$.downloads', json(IIF((SELECT main FROM profiles WHERE id = profile_limits.profile_id) = 1
        OR json_extract(limits, '$.downloads') = 1, 'true', 'false')),
    '$.download_devices', json('null'),
    '$.send_downloads', json(IIF((SELECT main FROM profiles WHERE id = profile_limits.profile_id) = 1, 'true', 'false')),
    '$.manage_downloads', json(IIF((SELECT main FROM profiles WHERE id = profile_limits.profile_id) = 1, 'true', 'false')));
