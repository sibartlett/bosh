-- The `playback` part: whether a download holds something on the server
-- (playback.md#converted-downloads): queued, converting, ready, collecting
-- or waiting. Counted against a profile's downloads, and keeping its file.
-- Said once here for every query that asks, as `State::holds` says it in
-- the code.
ALTER TABLE downloads ADD COLUMN holds INTEGER NOT NULL
    GENERATED ALWAYS AS (state IN ('queued', 'converting', 'ready', 'collecting', 'waiting')) VIRTUAL;
