-- The `cast` part: casting to Google Cast and AirPlay devices
-- (specs/casting.md). Times are milliseconds since 1970.

-- Settings → Network. One row: casting is off until an administrator turns
-- it on.
CREATE TABLE cast_settings (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    casting INTEGER NOT NULL DEFAULT 0      -- 0 or 1
);
INSERT INTO cast_settings (id) VALUES (1);

-- Devices an administrator added by address, for networks mDNS doesn't
-- cross: checked as they were added, and kept until forgotten.
CREATE TABLE cast_devices (
    id        BLOB PRIMARY KEY NOT NULL,    -- UUIDv7
    address   TEXT NOT NULL UNIQUE,         -- the IP address and port it answered on
    protocol  TEXT NOT NULL,                -- 'cast' or 'airplay'
    device_id TEXT NOT NULL,                -- the id it announces
    name      TEXT NOT NULL,
    model     TEXT,
    added     INTEGER NOT NULL
);

-- The server's pairings with AirPlay devices: the device's pairing id and
-- public key, sealed (XChaCha20-Poly1305, under a key derived from
-- secret.key) and bound to the device's id. Kept until forgotten.
CREATE TABLE cast_airplay_pairings (
    device_id TEXT PRIMARY KEY NOT NULL,    -- the id the device announces
    name      TEXT NOT NULL,                -- its name when paired
    nonce     BLOB NOT NULL,
    sealed    BLOB NOT NULL,
    paired    INTEGER NOT NULL
);
