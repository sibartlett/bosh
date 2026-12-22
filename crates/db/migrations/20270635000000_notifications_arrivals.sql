-- The work a copy was last playable as in its library: NULL before it first
-- plays. A work with one of these isn't new there, so a share coming back,
-- a file returning and one replaced by a better copy tell no one again
-- (notifications.md#for-everyone). A copy merged or moved into another work
-- names the one before, until it plays as the new one.
ALTER TABLE copies ADD COLUMN arrived_as BLOB;
UPDATE copies SET arrived_as = work_id;

-- Where each copy that has played is, as its work's or as another's: one
-- with its files offline or just gone too.
CREATE VIEW arrived_copies (work_id, library_id, arrived_as, added) AS
SELECT c.work_id, l.library_id, c.arrived_as, c.added FROM copies c
JOIN copy_parts p ON p.copy_id = c.id
JOIN files f ON f.id = p.file_id
JOIN locations l ON l.id = f.location_id
WHERE c.arrived_as IS NOT NULL;

-- The catalog tells these itself now, where it knows a first arrival from a
-- return (crates/catalog/src/follows.rs).
DROP TRIGGER notify_listed;
DROP TRIGGER notify_available;

-- An owner who hands the server over was an administrator already.
DROP TRIGGER notify_appointed;
CREATE TRIGGER notify_appointed AFTER UPDATE OF role ON profiles
WHEN OLD.role NOT IN (1, 2) AND NEW.role = 2 AND NEW.main
BEGIN
    INSERT INTO notification_events(profile, kind, subject)
    SELECT id, 'new_administrator', NEW.id FROM notification_admins;
END;

-- A request takes the place of a My List notice only for a profile that
-- hears of its requests on some channel: with those off it heard of neither.
DROP VIEW notification_inbox;
CREATE VIEW notification_inbox AS
    SELECT e.*, CASE WHEN kind = 'list_available' AND EXISTS (
        SELECT 1 FROM requests r WHERE r.profile_id = e.profile AND r.work_id = e.subject
    ) AND NOT EXISTS (
        SELECT 1 FROM notification_settings s WHERE s.profile = e.profile
        AND json_type(s.choices, '$.kinds.requests') = 'object'
        AND NOT EXISTS (SELECT 1 FROM json_each(s.choices, '$.kinds.requests') WHERE value)
    ) THEN 'superseded' ELSE kind END AS category FROM notification_events e;

-- A canceled recording is no reason to follow its show: canceling each of a
-- rule's kept it followed.
DROP VIEW show_follows;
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
    WHERE r.rule_id IS NOT NULL AND r.state <> 'canceled' AND NOT EXISTS (
        SELECT 1 FROM work_states f WHERE f.profile_id = r.profile_id
        AND f.work_id = e.root_id AND f.following = 0);
