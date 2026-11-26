-- The `accounts` part: app passwords (accounts.md#apps-and-tools). A
-- profile makes one for itself in the web client, named for the app it's
-- for ("Home Assistant"); typed as the password in a Jellyfin app's
-- name-and-password sign-in, it signs in to a Jellyfin token for that
-- profile. The password is shown once: only its SHA-256 is kept (it is 120
-- random bits, so a slow hash adds nothing). Kept in backups, as accounts'
-- passwords are; the tokens it signed in to aren't.
CREATE TABLE app_passwords (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    password_hash BLOB NOT NULL UNIQUE,
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    name TEXT NOT NULL,                    -- what it's for, as its profile named it
    created INTEGER NOT NULL,
    last_used INTEGER                      -- its last sign-in; none before the first
);

CREATE INDEX app_passwords_by_account ON app_passwords (account_id);
CREATE INDEX app_passwords_by_profile ON app_passwords (profile_id);

-- The app password a Jellyfin token signed in with (`made_by`
-- `app_password`): ending the app password ends its tokens.
ALTER TABLE jellyfin_tokens ADD COLUMN app_password_id BLOB REFERENCES app_passwords (id) ON DELETE CASCADE;

CREATE INDEX jellyfin_tokens_by_app_password ON jellyfin_tokens (app_password_id);
