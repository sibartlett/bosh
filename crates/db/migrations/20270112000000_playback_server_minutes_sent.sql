-- What Bosh sent its clients, for Activity's network chart
-- (specs/web.md#activity, specs/ops.md#metrics): the bytes of the answers'
-- bodies in each minute, added up, at home and away from home. NULL in the
-- minutes kept before they were counted.
ALTER TABLE server_minutes ADD COLUMN sent_home INTEGER;
ALTER TABLE server_minutes ADD COLUMN sent_away INTEGER;
