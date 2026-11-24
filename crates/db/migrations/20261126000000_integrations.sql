-- The `integrations` part: connections to what's outside the server, their
-- settings, and their secrets, sealed with a key derived from secret.key
-- (specs/integrations.md#settings-and-secrets). Times are milliseconds
-- since 1970.

-- One configured use of an integration: these settings, these secrets.
CREATE TABLE connections (
    id BLOB PRIMARY KEY NOT NULL,   -- UUIDv7
    integration TEXT NOT NULL,      -- 'local', 'xtream', 'tmdb'
    name TEXT NOT NULL,             -- what the owner calls it
    roles TEXT NOT NULL,            -- JSON array of the roles turned on
    config TEXT NOT NULL,           -- JSON object: the settings that aren't secret
    created INTEGER NOT NULL,
    updated INTEGER NOT NULL
);

-- Each secret setting, sealed (XChaCha20-Poly1305) under the connection's id
-- and the setting's name, so a sealed value can't be moved to another.
CREATE TABLE connection_secrets (
    connection_id BLOB NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    nonce BLOB NOT NULL,
    sealed BLOB NOT NULL,
    PRIMARY KEY (connection_id, name)
);
