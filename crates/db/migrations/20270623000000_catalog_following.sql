-- Each reason a profile follows a show. Readers supply the cutoff for
-- recent watches and take a show once, however many reasons it has.
CREATE VIEW show_follows(profile, show, watched_at) AS
    SELECT s.profile_id, s.work_id, NULL
    FROM work_states s JOIN works w ON w.id = s.work_id AND w.kind = 'show'
    WHERE s.following = 1 OR (s.following IS NULL AND s.listed IS NOT NULL)
    UNION ALL
    SELECT s.profile_id, e.root_id, s.last_watched
    FROM work_states s JOIN works e ON e.id = s.work_id AND e.kind = 'episode'
    WHERE s.last_watched IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM work_states f WHERE f.profile_id = s.profile_id
        AND f.work_id = e.root_id AND f.following = 0)
    UNION ALL
    SELECT r.profile_id, e.root_id, NULL
    FROM live_recordings r JOIN works e ON e.id = r.work_id AND e.kind = 'episode'
    WHERE r.rule_id IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM work_states f WHERE f.profile_id = r.profile_id
        AND f.work_id = e.root_id AND f.following = 0);
