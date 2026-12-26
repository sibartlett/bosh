-- A request is ready for a profile by the episodes that profile sees, which
-- only the notification worker can tell: each want met is an event for the
-- requests it's for, with when it was met.
DROP TRIGGER notify_request;
CREATE TRIGGER notify_request AFTER UPDATE OF state ON wants
WHEN NEW.state = 'met' AND OLD.state <> 'met'
BEGIN
    INSERT INTO notification_events(profile, kind, subject, detail, since)
    SELECT r.profile_id, 'requests', r.work_id, hex(r.library_id), NEW.ended FROM want_requests wr
    JOIN requests r ON r.id = wr.request_id WHERE wr.want_id = NEW.id;
END;

-- Those waiting came with a request's last want, met before now.
UPDATE notification_events SET since = 0 WHERE kind = 'requests';
