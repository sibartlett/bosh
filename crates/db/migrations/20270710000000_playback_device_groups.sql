-- A group belongs to the whole account. Keep its small, ordered selection
-- even after a browser's device record expires or a TV goes away.
CREATE TABLE playback_device_groups (
    id BLOB PRIMARY KEY NOT NULL,
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 40),
    name_key TEXT NOT NULL,
    version INTEGER NOT NULL,
    members TEXT NOT NULL CHECK (json_array_length(members) BETWEEN 2 AND 10),
    UNIQUE (account_id, name_key)
);
