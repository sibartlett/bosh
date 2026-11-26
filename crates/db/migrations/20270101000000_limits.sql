-- The `limits` part: each profile's limits (accounts.md#limits), as the
-- administrator or the account's main profile set them. Read whole for a
-- profile and turned into what the catalog's queries filter on, so the
-- limits themselves are a JSON value: nothing filters or sorts on them.
-- No row is no limits. Administrators' profiles have none, whatever a
-- row says.
CREATE TABLE profile_limits (
    profile_id        BLOB PRIMARY KEY NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    -- {"libraries": [...] | null, "age": {...} | null, "unrated": bool,
    --  "hidden": [...], "shown": [...], "show": "as_well" | "instead", ...}
    limits            TEXT NOT NULL,
    updated           INTEGER NOT NULL
) WITHOUT ROWID;

-- Labels are works' tags of kind 'label' (catalog's work_tags); age
-- limits read works.min_age, which the catalog now fills from each work's
-- rating. Works rated before this step get theirs at the next start.
