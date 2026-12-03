-- The `live` part, recordings (live.md#recordings): a movie's rule back in
-- a movies library.
--
-- 20270134000000 folded a profile's rules for one program into the oldest,
-- keeping its library: where that was a shows library's program rule and
-- the newer a movies library's movie rule, the movie's recordings from then
-- on went into the shows library. A one-program or movie rule recording
-- into a shows library whose recordings went into a movies library (only
-- the fold makes one so) takes that library back (the latest
-- recording's); what it has scheduled goes there too.
CREATE TEMP TABLE live_rules_moved AS
SELECT r.id AS id,
       (SELECT x.library_id FROM live_recordings x JOIN libraries l ON l.id = x.library_id
        WHERE x.rule_id = r.id AND l.kind = 'movies'
        ORDER BY x.created DESC, x.id DESC LIMIT 1) AS library
FROM live_rules r
WHERE r.kind IN ('program', 'movie')
  AND EXISTS (SELECT 1 FROM libraries l WHERE l.id = r.library_id AND l.kind = 'shows');
DELETE FROM live_rules_moved WHERE library IS NULL;
UPDATE live_rules SET library_id = (SELECT m.library FROM live_rules_moved m WHERE m.id = live_rules.id)
WHERE id IN (SELECT id FROM live_rules_moved);
UPDATE live_recordings SET library_id = (SELECT m.library FROM live_rules_moved m WHERE m.id = live_recordings.rule_id)
WHERE state IN ('scheduled', 'conflict') AND rule_id IN (SELECT id FROM live_rules_moved);
DROP TABLE live_rules_moved;
