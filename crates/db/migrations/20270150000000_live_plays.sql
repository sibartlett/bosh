-- The `live` part: how often each channel was watched in the home, a day
-- at a time, for the first look's "Watched most in your home this week"
-- (specs/live.md#a-large-lineup). Not whose: only the home's count. Days
-- are counted from 1970 (milliseconds / 86,400,000); those past a week go.
CREATE TABLE live_plays (
    channel_id BLOB NOT NULL REFERENCES live_channels (id) ON DELETE CASCADE,
    day INTEGER NOT NULL,
    plays INTEGER NOT NULL,
    PRIMARY KEY (channel_id, day)
) STRICT;
