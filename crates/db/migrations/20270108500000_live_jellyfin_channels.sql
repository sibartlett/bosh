-- The `live` part, for Jellyfin's apps (jellyfin.md#live-tv): which
-- channels they list, set in Settings → Live TV. 'all': every channel the
-- profile may watch; 'favorites_and_pins': only its Favorites and the
-- channels of its pinned groups (or, until it pins any, of the groups its
-- administrators picked to start on).
ALTER TABLE live_settings ADD COLUMN jellyfin_channels TEXT NOT NULL DEFAULT 'all'
    CHECK (jellyfin_channels IN ('all', 'favorites_and_pins'));
