-- The `live` part (live.md#the-lineup): the lineup editor's list, quick on
-- a large lineup. Every channel in lineup order, a page read without
-- sorting them all; a provider's channels, found from its feeds; and how
-- many channels of each state, counted from an index rather than the
-- channels' rows.
CREATE INDEX live_channels_order ON live_channels (rank);
CREATE INDEX live_feeds_provider_channel ON live_feeds (provider, channel_id);
CREATE INDEX live_channels_state ON live_channels (shown, offline, guide);
