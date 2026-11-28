-- The `playback` part: when background work that can wait runs
-- (scanning.md#background-work, Settings → Libraries → Background work).
-- One row, for the whole server.
CREATE TABLE quiet_hours (
    id                INTEGER PRIMARY KEY CHECK (id = 1),
    -- The administrator's own hours, from and to, on the server's clock
    -- (0 to 23, `to` not included); both NULL while they're learned from
    -- when things play.
    from_hour         INTEGER CHECK (from_hour BETWEEN 0 AND 23),
    to_hour           INTEGER CHECK (to_hour BETWEEN 0 AND 23),
    CHECK ((from_hour IS NULL) = (to_hour IS NULL))
);
INSERT INTO quiet_hours (id) VALUES (1);
