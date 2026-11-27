-- The `accounts` part: a profile's autoplay (playback.md#the-queue), in its
-- `playing` settings: what's next in a session's queue plays after a
-- 10-second count at the credits. Its own, set only by itself, as its
-- appearance is; on by default.
ALTER TABLE profiles ADD COLUMN autoplay INTEGER NOT NULL DEFAULT 1;
