CREATE TABLE moonbase_keys (
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    target TEXT NOT NULL CHECK (target IN ('global', 'desktop', 'mobile', 'tv')),
    field TEXT NOT NULL CHECK (field IN ('tmdbApiKey', 'mdblistApiKey')),
    nonce BLOB NOT NULL CHECK (length(nonce) = 24),
    sealed BLOB NOT NULL CHECK (length(sealed) BETWEEN 17 AND 2064),
    PRIMARY KEY (profile_id, target, field)
) STRICT, WITHOUT ROWID;

-- A slow upload can outlive even a reset of an empty device.
CREATE TABLE moonbase_resets (
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    target TEXT NOT NULL CHECK (target IN ('global', 'desktop', 'mobile', 'tv')),
    generation INTEGER NOT NULL,
    PRIMARY KEY (profile_id, target)
) STRICT, WITHOUT ROWID;
