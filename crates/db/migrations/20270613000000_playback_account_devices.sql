-- One record per device of an account (playback.md#an-accounts-devices):
-- every signed-in browser, as it connects, and each Jellyfin app, not only
-- those that keep downloads (`keeps`). Its one name, the one the person
-- gave it (`chosen`), is shown wherever it's listed: the cast menu,
-- Downloads, Activity and the queue.
ALTER TABLE download_devices RENAME TO account_devices;

-- Browsers' names, given under Account, move into their device's record.
-- A device named in both keeps the name it had there; one known only by
-- its name has no name of its own until it next connects, and was last
-- seen when it was named. Names are cut to the record's 40 characters, and
-- one that is the device's own name is none.
INSERT INTO account_devices (account_id, id, name, keeps, seen, chosen)
SELECT account_id, id, '', 0, named, NULLIF(rtrim(substr(trim(name), 1, 40)), '')
FROM browser_names WHERE true
ON CONFLICT (account_id, id) DO UPDATE
SET chosen = NULLIF(IFNULL(account_devices.chosen, excluded.chosen), account_devices.name)
WHERE account_devices.app IS NULL;

DROP TABLE browser_names;
