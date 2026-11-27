-- The `live` part: Live TV's providers, groups, feeds and channels, its
-- guides, and each profile's favorites, pins and recently watched
-- (live.md). A provider is a connection (`connections`) with the
-- LiveProvider role; its address and credentials stay there, as secrets.

-- How Live TV uses each provider, in the administrators' order.
CREATE TABLE live_providers (
    connection_id BLOB PRIMARY KEY NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,              -- the administrators' order
    connection_limit INTEGER,               -- set by hand; null: the provider's own
    reserve INTEGER NOT NULL DEFAULT 0,     -- connections kept for local viewers
    sort_groups INTEGER NOT NULL DEFAULT 0, -- Sort groups A to Z
    refresh_hours INTEGER NOT NULL DEFAULT 24,
    large INTEGER NOT NULL DEFAULT 0,       -- its first refresh was large
    choosing INTEGER NOT NULL DEFAULT 0,    -- large, and nothing chosen yet
    subscription TEXT,                      -- 'active', 'trial', 'expired', 'disabled'
    expires INTEGER,                        -- ms since 1970
    refreshed INTEGER,                      -- its lineup's last refresh, ms
    refresh_error TEXT,                     -- why the last refresh failed, an i18n key
    -- The XMLTV connection made for the guide its playlist names.
    header_guide BLOB REFERENCES connections (id) ON DELETE SET NULL,
    -- The playlist's guide was made once: one an administrator removes
    -- isn't made again.
    header_guide_offered INTEGER NOT NULL DEFAULT 0,
    added INTEGER NOT NULL
) STRICT;

-- Groups, as people see them: one for each cleaned name and region, from
-- any provider, until an administrator renames or merges them.
CREATE TABLE live_groups (
    id BLOB PRIMARY KEY NOT NULL,           -- UUIDv7
    name TEXT NOT NULL,                     -- cleaned of its region, or as renamed
    region TEXT,                            -- 'UK', from the prefix cleaned off
    renamed INTEGER NOT NULL DEFAULT 0,
    hidden INTEGER NOT NULL DEFAULT 0,
    is_new INTEGER NOT NULL DEFAULT 0,      -- a large provider's, since the choice
    start_here INTEGER NOT NULL DEFAULT 0,  -- where profiles without pins start
    admin_position INTEGER,                 -- the administrators' order, if dragged
    rank INTEGER NOT NULL DEFAULT 0,        -- its place in Group order
    channels INTEGER NOT NULL DEFAULT 0     -- its shown channels
) STRICT;
CREATE INDEX live_groups_rank ON live_groups (rank);

-- Each provider's group names, and the group each is part of.
CREATE TABLE live_group_sources (
    provider BLOB NOT NULL REFERENCES live_providers (connection_id) ON DELETE CASCADE,
    source_name TEXT NOT NULL,              -- as the provider names it, '' for none
    group_id BLOB NOT NULL REFERENCES live_groups (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,              -- in the provider's order
    missing_since INTEGER,
    PRIMARY KEY (provider, source_name)
) STRICT;
CREATE INDEX live_group_sources_group ON live_group_sources (group_id);

-- Channels: one or more feeds of one channel, with one name, number, logo,
-- group and guide. `name`, `number`, `group_id` and `logo_*` are what
-- applies, from the first feed or as set by hand (`set_*`).
CREATE TABLE live_channels (
    id BLOB PRIMARY KEY NOT NULL,           -- UUIDv7
    name TEXT NOT NULL,
    number TEXT,
    number_key INTEGER,                     -- the number, to sort by
    group_id BLOB REFERENCES live_groups (id) ON DELETE SET NULL,
    set_name TEXT,
    set_number TEXT,
    set_group BLOB REFERENCES live_groups (id) ON DELETE SET NULL,
    hidden INTEGER NOT NULL DEFAULT 0,      -- by hand
    -- The guide chosen by hand, and the one that applies.
    set_guide BLOB REFERENCES connections (id) ON DELETE SET NULL,
    set_guide_channel TEXT,
    guide BLOB REFERENCES connections (id) ON DELETE SET NULL,
    guide_channel TEXT,
    logo_provider BLOB,                     -- whose feed's logo it shows
    logo_url TEXT,                          -- that logo, fetched through its provider
    logo_hash TEXT,                         -- in blobs/, once fetched and checked
    quality TEXT,                           -- the best of its feeds'
    shown INTEGER NOT NULL DEFAULT 0,       -- not hidden, in a shown group, with a feed
    offline INTEGER NOT NULL DEFAULT 0,     -- every feed missing or offline
    rank INTEGER NOT NULL DEFAULT 0,        -- its place: group, number, name
    created INTEGER NOT NULL
) STRICT;
CREATE INDEX live_channels_rank ON live_channels (shown, rank);
CREATE INDEX live_channels_group ON live_channels (group_id, rank);

-- Feeds: one provider's stream of one channel. Kept by the provider's own
-- id, so choices by hand survive refreshes.
CREATE TABLE live_feeds (
    provider BLOB NOT NULL REFERENCES live_providers (connection_id) ON DELETE CASCADE,
    feed_id TEXT NOT NULL,
    name TEXT NOT NULL,
    number TEXT,
    source_group TEXT NOT NULL DEFAULT '',
    logo TEXT,
    guide_id TEXT,
    quality TEXT,
    divider INTEGER NOT NULL DEFAULT 0,
    position INTEGER NOT NULL,
    missing_since INTEGER,
    offline_since INTEGER,
    channel_id BLOB REFERENCES live_channels (id) ON DELETE SET NULL,
    -- Put in its channel by hand (merged, split off, kept apart): never
    -- moved by a refresh.
    pinned INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (provider, feed_id)
) STRICT;
CREATE INDEX live_feeds_channel ON live_feeds (channel_id);
CREATE INDEX live_feeds_group ON live_feeds (provider, source_group);

-- Channels kept apart for good, for the lineup editor to show and undo.
CREATE TABLE live_apart (
    channel_a BLOB NOT NULL REFERENCES live_channels (id) ON DELETE CASCADE,
    channel_b BLOB NOT NULL REFERENCES live_channels (id) ON DELETE CASCADE,
    PRIMARY KEY (channel_a, channel_b)
) STRICT;

-- Guides: every connection with the GuideSource role Live TV reads.
CREATE TABLE live_guides (
    connection_id BLOB PRIMARY KEY NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    refreshed INTEGER,
    refresh_error TEXT
) STRICT;

CREATE TABLE live_guide_channels (
    guide BLOB NOT NULL REFERENCES live_guides (connection_id) ON DELETE CASCADE,
    channel TEXT NOT NULL,                  -- the guide's own id
    name TEXT NOT NULL,
    match_key TEXT NOT NULL,                -- its name, for matching feeds by name
    call_sign TEXT,                         -- a broadcast station's: "WLS"
    numbers TEXT NOT NULL DEFAULT '[]',     -- JSON: the numbers it's on, "7.1"
    affiliate TEXT,
    PRIMARY KEY (guide, channel)
) STRICT;
CREATE INDEX live_guide_channels_key ON live_guide_channels (match_key);

CREATE TABLE live_programs (
    guide BLOB NOT NULL REFERENCES live_guides (connection_id) ON DELETE CASCADE,
    channel TEXT NOT NULL,
    start INTEGER NOT NULL,
    stop INTEGER NOT NULL,
    title TEXT NOT NULL,
    subtitle TEXT,
    description TEXT,
    categories TEXT NOT NULL DEFAULT '[]',  -- JSON
    image TEXT,
    season INTEGER,
    episode INTEGER,
    year INTEGER,
    series_id TEXT,
    episode_id TEXT,
    original_air_date TEXT,
    new INTEGER NOT NULL DEFAULT 0,
    live INTEGER NOT NULL DEFAULT 0,
    rating TEXT,
    -- The refresh that last read it: older ones go when a refresh ends.
    seen INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (guide, channel, start)
) STRICT, WITHOUT ROWID;

-- Live TV's settings: one row.
CREATE TABLE live_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    days_ahead INTEGER NOT NULL DEFAULT 7
) STRICT;
INSERT INTO live_settings (id) VALUES (1);

-- Each profile's own: kept with its other data, gone with it.
CREATE TABLE live_favorites (
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    channel_id BLOB NOT NULL REFERENCES live_channels (id) ON DELETE CASCADE,
    added INTEGER NOT NULL,
    PRIMARY KEY (profile_id, channel_id)
) STRICT;

CREATE TABLE live_pins (
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    group_id BLOB NOT NULL REFERENCES live_groups (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    PRIMARY KEY (profile_id, group_id)
) STRICT;

CREATE TABLE live_recent (
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    channel_id BLOB NOT NULL REFERENCES live_channels (id) ON DELETE CASCADE,
    watched INTEGER NOT NULL,
    PRIMARY KEY (profile_id, channel_id)
) STRICT;
