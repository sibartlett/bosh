-- The `live` part: follow-ups to the providers (#276).

-- A provider whose feeds come from a tuner, as its capabilities say: its
-- channels are matched to a guide's stations by number and call sign.
-- Kept at each refresh; until then, the only tuner there is.
ALTER TABLE live_providers ADD COLUMN tuner INTEGER NOT NULL DEFAULT 0;
UPDATE live_providers SET tuner = 1
    WHERE connection_id IN (SELECT id FROM connections WHERE integration = 'hdhomerun');

-- Refreshes that failed in a row, and when the last did: the next is
-- tried later each time, not at every due check.
ALTER TABLE live_providers ADD COLUMN failures INTEGER NOT NULL DEFAULT 0;
ALTER TABLE live_providers ADD COLUMN failed INTEGER;
ALTER TABLE live_guides ADD COLUMN failures INTEGER NOT NULL DEFAULT 0;
ALTER TABLE live_guides ADD COLUMN failed INTEGER;

-- The guide a playlist names that didn't open: how many times in a row,
-- when it was last tried, and which address (the SHA-256, as hex, of its
-- scheme, host, port and path: never its credentials or query). It's
-- tried again later each time; a playlist that names another is tried at
-- once.
ALTER TABLE live_providers ADD COLUMN header_guide_failures INTEGER NOT NULL DEFAULT 0;
ALTER TABLE live_providers ADD COLUMN header_guide_tried INTEGER;
ALTER TABLE live_providers ADD COLUMN header_guide_tried_address TEXT;

-- A guide channel's other names (an XMLTV channel's other display names),
-- as match keys, JSON: they match feeds by name too.
ALTER TABLE live_guide_channels ADD COLUMN other_keys TEXT NOT NULL DEFAULT '[]';

-- A large provider's group left out of its choice, though another
-- provider lists it too: the group stays as it was for the other, and this
-- provider's feeds in it aren't shown.
ALTER TABLE live_group_sources ADD COLUMN left_out INTEGER NOT NULL DEFAULT 0;
