-- Plays brought from Plex (moving-in.md#watch-state-and-history): each
-- is Plex's history entry, named by its server and its history id
-- (`<machine>:<id>`), so moving in again never brings one twice to a
-- profile. NULL for plays made here. Their `device_kind` is `plex`, their
-- `app` Plex.
ALTER TABLE history ADD COLUMN plex_play TEXT;
CREATE UNIQUE INDEX history_by_plex_play ON history (profile_id, plex_play) WHERE plex_play IS NOT NULL;
