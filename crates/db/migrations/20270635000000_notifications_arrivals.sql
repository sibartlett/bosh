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
