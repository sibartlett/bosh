-- The `live` part, for searching channels and programs by name
-- (jellyfin.md#live-tv): each name in lower case as Rust writes it, so
-- capitals beyond ASCII match, which SQLite's lower() leaves as they are.
-- NULL until the channel or program is next written; searches read
-- lower(name) till then.
ALTER TABLE live_channels ADD COLUMN search_name TEXT;
ALTER TABLE live_programs ADD COLUMN search_title TEXT;
