-- The `accounts` part: Jellyfin tokens, which apps signed in through the
-- Jellyfin-compatible API hold (accounts.md#apps-and-tools). Each is for one
-- profile, and works on that API only. The token itself is never stored:
-- only its SHA-256.
CREATE TABLE jellyfin_tokens (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    token_hash BLOB NOT NULL UNIQUE,
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    app TEXT NOT NULL DEFAULT '',          -- as the app names itself ("Swiftfin")
    device TEXT NOT NULL DEFAULT '',       -- and its device ("Living room")
    device_id TEXT NOT NULL DEFAULT '',    -- the app's own id for the device
    version TEXT NOT NULL DEFAULT '',
    created INTEGER NOT NULL,
    last_used INTEGER NOT NULL,            -- it ends 180 days after this
    address TEXT NOT NULL DEFAULT ''       -- where it was last used from
);

CREATE INDEX jellyfin_tokens_by_profile ON jellyfin_tokens (profile_id, last_used);
CREATE INDEX jellyfin_tokens_by_account ON jellyfin_tokens (account_id);
