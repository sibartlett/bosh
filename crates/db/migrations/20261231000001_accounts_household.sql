-- The `accounts` part, phase 1b: the household (specs/accounts.md). Home
-- and disabling on accounts; each profile's picture, languages and PIN;
-- and invitations. Times are milliseconds since 1970.

-- Home: the household living with the server, who cast to its network's
-- devices (accounts.md#accounts-and-profiles). The owner's always is.
ALTER TABLE accounts ADD COLUMN home INTEGER NOT NULL DEFAULT 0;
UPDATE accounts SET home = 1 WHERE id IN (SELECT account_id FROM profiles WHERE role = 1);
-- When it was disabled; NULL while it isn't. `disabled` stays the flag.
ALTER TABLE accounts ADD COLUMN disabled_at INTEGER;
-- Set by an administrator's password (making the account, or a new
-- password for it): the person chooses their own at their next sign-in.
ALTER TABLE accounts ADD COLUMN password_change_needed INTEGER NOT NULL DEFAULT 0;

-- What a profile watches in (web.md#account): titles and summaries' language
-- (NULL for the server's), audio's (NULL for a work's original), and when
-- subtitles show: off, foreign (when the audio isn't the profile's
-- language) or always, in subtitle_language (NULL for the profile's).
ALTER TABLE profiles ADD COLUMN language TEXT;
ALTER TABLE profiles ADD COLUMN audio_language TEXT;
ALTER TABLE profiles ADD COLUMN subtitles TEXT NOT NULL DEFAULT 'foreign';
ALTER TABLE profiles ADD COLUMN subtitle_language TEXT;
-- A PIN of 4 to 6 digits, Argon2id like passwords; NULL without one.
ALTER TABLE profiles ADD COLUMN pin_hash TEXT;
-- Wrong PINs in a row: at 100 the PIN stops working until it's set again.
ALTER TABLE profiles ADD COLUMN pin_wrong INTEGER NOT NULL DEFAULT 0;

-- A profile's picture, as uploaded (PNG, JPEG or WebP, checked by its
-- first bytes, at most 1 MiB).
CREATE TABLE profile_pictures (
    profile_id BLOB PRIMARY KEY NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    bytes BLOB NOT NULL,
    content_type TEXT NOT NULL,
    updated INTEGER NOT NULL
);

-- Invitations (accounts.md#invitations): each makes one account. The code
-- itself is never stored, only its SHA-256.
CREATE TABLE invitations (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    code_hash BLOB NOT NULL UNIQUE,
    made_by BLOB REFERENCES profiles (id) ON DELETE SET NULL,
    note TEXT NOT NULL DEFAULT '',         -- who it's for, for administrators
    role INTEGER NOT NULL,                 -- 2 Administrator, 3 Member
    home INTEGER NOT NULL DEFAULT 0,       -- the new account lives here
    -- The new main profile's limits, as JSON (accounts::InvitationLimits):
    -- given to the limits' part when the invitation is accepted.
    limits TEXT NOT NULL DEFAULT '{}',
    created INTEGER NOT NULL,
    expires INTEGER NOT NULL,
    used INTEGER,                          -- when it made its account
    account_id BLOB REFERENCES accounts (id) ON DELETE SET NULL,
    used_by TEXT,                          -- that account's sign-in name, kept if it goes
    withdrawn INTEGER                      -- when an administrator withdrew it
);

CREATE INDEX invitations_by_time ON invitations (created DESC);

-- A profile's data goes with it (accounts.md#disabling-and-deleting): the
-- other parts keep it in plain columns, so it's removed here, whether the
-- profile is deleted alone or with its account.
CREATE TRIGGER profiles_data_goes AFTER DELETE ON profiles
BEGIN
    DELETE FROM playlists WHERE profile_id = old.id;
    DELETE FROM profile_seq WHERE profile_id = old.id;
    DELETE FROM work_states WHERE profile_id = old.id;
    DELETE FROM progress WHERE profile_id = old.id;
    DELETE FROM history WHERE profile_id = old.id;
    DELETE FROM profile_libraries WHERE profile_id = old.id;
    DELETE FROM playback_qualities WHERE profile_id = old.id;
END;
