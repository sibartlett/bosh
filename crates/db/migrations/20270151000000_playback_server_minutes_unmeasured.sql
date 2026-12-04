-- What Bosh sent is kept for each minute whether or not the processor and
-- memory could be read in it (specs/ops.md#metrics): on a computer where
-- they can't, the network chart still fills. Those columns may be NULL
-- now; SQLite changes a column's NOT NULL only by making the table again.
CREATE TABLE server_minutes_new (
    minute INTEGER PRIMARY KEY NOT NULL,   -- the minute's start
    cpu_computer REAL,                     -- 0 to 100, a share of every core; NULL unread
    cpu_bosh REAL,
    memory_used INTEGER,                   -- bytes
    memory_total INTEGER,
    memory_bosh INTEGER,
    streams INTEGER NOT NULL,              -- sessions through the transcoder, at most
    video INTEGER NOT NULL,                -- of them converting video, at most
    hardware INTEGER NOT NULL,             -- of those, with the hardware, at most
    sent_home INTEGER,                     -- bytes; NULL in minutes kept before they were counted
    sent_away INTEGER
) WITHOUT ROWID;

INSERT INTO server_minutes_new
    (minute, cpu_computer, cpu_bosh, memory_used, memory_total, memory_bosh, streams, video, hardware,
     sent_home, sent_away)
SELECT minute, cpu_computer, cpu_bosh, memory_used, memory_total, memory_bosh, streams, video, hardware,
       sent_home, sent_away
FROM server_minutes;

DROP TABLE server_minutes;
ALTER TABLE server_minutes_new RENAME TO server_minutes;

-- When Bosh began counting what it sent, where it ran before without
-- counting: Activity's network chart says so, as its first counted hour
-- or day may be counted only in part (specs/web.md#activity). One row; none
-- where every minute kept was counted. Taken from the first minute
-- counted, or, with none counted yet, from this minute.
CREATE TABLE server_sent_since (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    since INTEGER NOT NULL                 -- ms since 1970
);

INSERT INTO server_sent_since (id, since)
SELECT 1, COALESCE(
    (SELECT MIN(minute) FROM server_minutes WHERE sent_home IS NOT NULL OR sent_away IS NOT NULL),
    CAST(strftime('%s', 'now') AS INTEGER) / 60 * 60000)
WHERE EXISTS (SELECT 1 FROM server_minutes WHERE sent_home IS NULL AND sent_away IS NULL);
