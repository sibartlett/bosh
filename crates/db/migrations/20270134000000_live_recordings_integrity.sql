-- The `live` part, recordings (live.md#recordings): one rule a program or
-- series per profile, kept by the database, and recordings that follow
-- their work when the catalog merges or prunes it.

-- What a rule records, as its profile can have it once: one program or
-- movie by its program key, whatever its kind; a series, or its new
-- episodes, by the guide's series id, else by its title (ASCII's case
-- aside, as the schedule compares titles). With `only_channel`, the
-- unique index below.
ALTER TABLE live_rules ADD COLUMN rule_key TEXT NOT NULL DEFAULT '';
UPDATE live_rules SET rule_key = CASE
    WHEN kind IN ('series', 'new') THEN kind || ':' || COALESCE('id:' || NULLIF(series_id, ''), 't:' || lower(title))
    ELSE 'one:' || COALESCE(program_key, '')
END;

-- Duplicates made before fold into the oldest: what they recorded,
-- deleted or scheduled is its now (the schedule drops a second recording
-- of one program at its next working out), with the highest priority, the
-- widest padding and the keeping that deletes least among them, so
-- nothing records less, or keeps less, than it did: one keeping as all
-- did keeps the same (the latest as many as theirs together, since it
-- holds what each kept; all past 1,000); else all.
CREATE TEMP TABLE live_rules_folded AS
SELECT r.id AS id,
       (SELECT k.id FROM live_rules k
        WHERE k.profile_id = r.profile_id AND k.rule_key = r.rule_key AND k.only_channel IS r.only_channel
        ORDER BY k.created, k.id LIMIT 1) AS keeper
FROM live_rules r;
DELETE FROM live_rules_folded WHERE id = keeper;
UPDATE live_rules SET
    priority = MAX(priority, (SELECT MAX(o.priority) FROM live_rules o JOIN live_rules_folded f ON f.id = o.id
                              WHERE f.keeper = live_rules.id)),
    padding_before = MAX(padding_before, (SELECT MAX(o.padding_before) FROM live_rules o
                                          JOIN live_rules_folded f ON f.id = o.id WHERE f.keeper = live_rules.id)),
    padding_after = MAX(padding_after, (SELECT MAX(o.padding_after) FROM live_rules o
                                        JOIN live_rules_folded f ON f.id = o.id WHERE f.keeper = live_rules.id))
WHERE id IN (SELECT keeper FROM live_rules_folded);
CREATE TEMP TABLE live_rules_kept AS
SELECT k.id AS id,
       EXISTS (SELECT 1 FROM live_rules o JOIN live_rules_folded f ON f.id = o.id
               WHERE f.keeper = k.id AND o.keep != k.keep) AS mixed,
       k.keep_count + (SELECT SUM(o.keep_count) FROM live_rules o JOIN live_rules_folded f ON f.id = o.id
                       WHERE f.keeper = k.id) AS together
FROM live_rules k WHERE k.id IN (SELECT keeper FROM live_rules_folded);
UPDATE live_rules SET
    keep = CASE WHEN x.mixed OR (live_rules.keep = 'latest' AND x.together > 1000) THEN 'all' ELSE live_rules.keep END,
    keep_count = CASE
        WHEN x.mixed OR (live_rules.keep = 'latest' AND x.together > 1000) THEN NULL
        WHEN live_rules.keep = 'latest' THEN x.together
        ELSE live_rules.keep_count END
FROM live_rules_kept x WHERE x.id = live_rules.id;
DROP TABLE live_rules_kept;
UPDATE live_recordings SET rule_id = (SELECT f.keeper FROM live_rules_folded f WHERE f.id = live_recordings.rule_id)
WHERE rule_id IN (SELECT id FROM live_rules_folded);
UPDATE wants SET rule_id = (SELECT f.keeper FROM live_rules_folded f WHERE f.id = wants.rule_id)
WHERE reason = 'recording' AND rule_id IN (SELECT id FROM live_rules_folded);
DELETE FROM live_rules WHERE id IN (SELECT id FROM live_rules_folded);
DROP TABLE live_rules_folded;

CREATE UNIQUE INDEX live_rules_one ON live_rules (profile_id, rule_key, IFNULL(only_channel, X''));

-- Nothing reads a series' title key any more: a series falls back to its
-- title (`rule_key`).
ALTER TABLE live_rules DROP COLUMN title_key;

-- A recording's work, when the catalog removes it: the work its copy or
-- want moved to (a merge moves both before the work goes), else none
-- (pruned). The catalog keeps works' ids; this follows them, as
-- `profiles_data_goes` follows profiles.
CREATE TRIGGER live_recordings_work_goes AFTER DELETE ON works
BEGIN
    UPDATE live_recordings SET work_id = COALESCE(
        (SELECT c.work_id FROM copies c WHERE c.id = live_recordings.copy_id AND c.work_id != old.id),
        (SELECT w.work_id FROM wants w WHERE w.id = live_recordings.want_id AND w.work_id != old.id)
    )
    WHERE work_id = old.id;
END;

-- Those already gone the same way.
UPDATE live_recordings SET work_id = COALESCE(
    (SELECT c.work_id FROM copies c WHERE c.id = live_recordings.copy_id),
    (SELECT w.work_id FROM wants w WHERE w.id = live_recordings.want_id)
)
WHERE work_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM works WHERE works.id = live_recordings.work_id);
