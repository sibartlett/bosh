-- Channels' names cleaned of their region, as groups' are
-- (live.md#channels-and-feeds): "CA| A&E HD" is "A&E HD", region CA. The
-- provider's own name stays on the feeds (`live_feeds.name`), and matching
-- and search read that.
ALTER TABLE live_channels ADD COLUMN region TEXT;  -- 'CA', from the prefix cleaned off; NULL when renamed
-- Another shown channel has the same name from another region ("BBC 1 HD"
-- from UK and from CA): people are shown the region beside it.
ALTER TABLE live_channels ADD COLUMN twin INTEGER NOT NULL DEFAULT 0;
-- The rule channels' names were last cleaned by (0: none yet; the server
-- knows its own): lineups made by an earlier one are made again once, at
-- start, without waiting for a refresh.
ALTER TABLE live_settings ADD COLUMN names_cleaned INTEGER NOT NULL DEFAULT 0;
