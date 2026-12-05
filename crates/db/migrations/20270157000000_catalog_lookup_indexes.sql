-- The `catalog` part: indexes for the lookups a large library makes most
-- (ops.md#the-databases-statistics).
--
-- Lookups by work that read a column beside the work's id (whether a copy
-- is a part of another; whether a library has copies of it) find it in the
-- index, without reading the row. A library's shows filtered by what's
-- watched make such lookups for every episode. `reachable`, which changes
-- whenever a disk sleeps or wakes, is left out.
DROP INDEX copies_by_work;
CREATE INDEX copies_by_work ON copies (work_id, part_of);
DROP INDEX library_works_by_work;
CREATE INDEX library_works_by_work ON library_works (work_id, copies);
-- Home's latest arrivals: movies and shows newest first, across libraries,
-- read until there are enough.
CREATE INDEX library_works_arrivals ON library_works (added DESC, work_id DESC)
    WHERE parent_id IS NULL AND kind IN ('movie', 'show') AND added IS NOT NULL;
