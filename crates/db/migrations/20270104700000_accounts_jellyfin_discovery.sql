-- Answering Jellyfin apps that look for servers on the local network
-- (jellyfin.md#discovery), on UDP 7359: on by default, turned off in
-- Settings → Other apps.
ALTER TABLE jellyfin_settings ADD COLUMN discovery INTEGER NOT NULL DEFAULT 1;
