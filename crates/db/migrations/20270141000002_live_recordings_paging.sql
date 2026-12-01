-- The `live` part: the recordings that have ended paged by keyset
-- (api.md#listings), the latest first, then by id.
DROP INDEX live_recordings_state;
CREATE INDEX live_recordings_state ON live_recordings (state, start DESC, id DESC);
DROP INDEX live_recordings_profile;
CREATE INDEX live_recordings_profile ON live_recordings (profile_id, start DESC, id DESC);
