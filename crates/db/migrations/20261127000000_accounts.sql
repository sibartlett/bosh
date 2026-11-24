-- The `accounts` part: who can sign in, who is watching, and the web
-- client's sessions (specs/accounts.md). Times are milliseconds since 1970.

-- A way in: a sign-in name and a password.
CREATE TABLE accounts (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    name TEXT NOT NULL COLLATE NOCASE,     -- the sign-in name, unique whatever its case
    password_hash TEXT,                    -- Argon2id, as a PHC string; NULL for single sign-on only
    disabled INTEGER NOT NULL DEFAULT 0,
    created INTEGER NOT NULL,
    UNIQUE (name)
);

-- Who is watching: each account has a main profile, and more as its
-- household needs.
CREATE TABLE profiles (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    role INTEGER NOT NULL,                 -- 1 Owner, 2 Administrator, 3 Member
    main INTEGER NOT NULL DEFAULT 0,       -- 1 for the account holder's own
    created INTEGER NOT NULL
);

CREATE INDEX profiles_by_account ON profiles (account_id);
-- One main profile an account, and one owner a server.
CREATE UNIQUE INDEX profiles_main ON profiles (account_id) WHERE main = 1;
CREATE UNIQUE INDEX profiles_owner ON profiles (role) WHERE role = 1;

-- The web client's sign-ins, each one device's. The token itself is never
-- stored: only its SHA-256.
CREATE TABLE sessions (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    token_hash BLOB NOT NULL UNIQUE,
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    created INTEGER NOT NULL,              -- it ends a year after this, whatever its use
    last_used INTEGER NOT NULL,            -- and 30 days after this
    confirmed_until INTEGER NOT NULL DEFAULT 0, -- administration confirmed until
    user_agent TEXT NOT NULL DEFAULT '',
    address TEXT NOT NULL DEFAULT ''
);

CREATE INDEX sessions_by_account ON sessions (account_id);
