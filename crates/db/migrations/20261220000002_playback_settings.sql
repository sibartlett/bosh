-- The `playback` part: the server's playback settings (web.md#administration,
-- Settings → Playback). One row.
CREATE TABLE playback_settings (
    id                INTEGER PRIMARY KEY CHECK (id = 1),
    -- The limits an administrator set; NULL follows the transcoder's
    -- hardware (playback.md#the-transcoder).
    video_conversions INTEGER,
    streams           INTEGER,
    -- Whether video is converted for devices that can't play it (0 or 1).
    convert_video     INTEGER NOT NULL DEFAULT 1,
    -- Picture subtitles a player can't draw: `burn` or `off`.
    picture_subtitles TEXT NOT NULL DEFAULT 'burn'
);
INSERT INTO playback_settings (id) VALUES (1);
