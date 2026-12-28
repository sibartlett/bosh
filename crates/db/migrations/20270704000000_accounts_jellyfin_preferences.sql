-- App display settings belong to a profile across sign-ins. They never
-- take part in Bosh's Home layout or in library access.
CREATE TABLE jellyfin_preferences (
    profile_id    BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    client        TEXT NOT NULL,
    preference_id TEXT NOT NULL,
    settings      TEXT NOT NULL,
    PRIMARY KEY (profile_id, client, preference_id)
) STRICT, WITHOUT ROWID;
