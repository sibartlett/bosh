-- The `accounts` part: Jellyfin's Quick Connect (jellyfin.md#quick-connect,
-- accounts.md#quick-connect-approval). A Jellyfin app asks for a code, a
-- signed-in person approves it in the web client as one of the account's
-- profiles, and the app signs in with its secret. Only the secret's SHA-256
-- is kept. A request lasts 10 minutes and is used once. Never in a backup.
CREATE TABLE quick_connect_requests (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    code TEXT NOT NULL UNIQUE,             -- the 6 digits the app shows
    secret_hash BLOB NOT NULL UNIQUE,
    app TEXT NOT NULL DEFAULT '',          -- as the app's `Authorization` header names it
    device TEXT NOT NULL DEFAULT '',
    device_id TEXT NOT NULL,               -- only this device signs in with the secret
    version TEXT NOT NULL DEFAULT '',
    address TEXT NOT NULL DEFAULT '',      -- where it was asked from
    created INTEGER NOT NULL,
    expires INTEGER NOT NULL,
    -- Once approved: the profile it signs in as, and who approved it.
    account_id BLOB REFERENCES accounts (id) ON DELETE CASCADE,
    profile_id BLOB REFERENCES profiles (id) ON DELETE CASCADE,
    approved_by BLOB REFERENCES profiles (id) ON DELETE CASCADE,
    approved INTEGER
);

CREATE INDEX quick_connect_requests_by_expiry ON quick_connect_requests (expires);

-- How a Jellyfin token was made, for Apps and devices ("Quick Connect, as
-- Alex"): `password` (a name and password) or `quick_connect`, and for
-- Quick Connect the profile whose session approved it.
ALTER TABLE jellyfin_tokens ADD COLUMN made_by TEXT NOT NULL DEFAULT 'password';
ALTER TABLE jellyfin_tokens ADD COLUMN approved_by BLOB REFERENCES profiles (id) ON DELETE SET NULL;

-- The Jellyfin-compatible API's settings (Settings → Other apps): Quick
-- Connect, on by default.
CREATE TABLE jellyfin_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    quick_connect INTEGER NOT NULL DEFAULT 1
);
INSERT INTO jellyfin_settings (id) VALUES (1);
