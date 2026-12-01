-- The `playback` part: History paged by keyset (api.md#listings), the
-- newest first, then by id.
DROP INDEX history_by_profile;
CREATE INDEX history_by_profile ON history (profile_id, started DESC, id DESC);
DROP INDEX history_by_time;
CREATE INDEX history_by_time ON history (started DESC, id DESC);
