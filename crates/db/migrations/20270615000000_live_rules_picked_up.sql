-- Live TV (live.md#as-built-recordings): when a one-program or movie rule
-- with nothing left to record was asked for again, from another airing, and
-- took it up (ms). What it recorded, deleted or had taken off before then
-- no longer keeps it from recording the program again.
ALTER TABLE live_rules ADD COLUMN picked_up INTEGER;
