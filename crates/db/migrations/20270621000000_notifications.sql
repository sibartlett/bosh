-- Events are recorded with the change, including changes made outside the
-- web API. Rendering, access checks and network I/O belong to the worker.
CREATE TABLE notification_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    profile BLOB NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    subject BLOB,
    detail TEXT NOT NULL DEFAULT '',
    since INTEGER
);
CREATE INDEX notification_pending ON notification_events(profile, kind, subject);

CREATE VIEW notification_admins AS
    SELECT p.id FROM profiles p JOIN accounts a ON a.id = p.account_id
    WHERE p.main AND p.role IN (1, 2) AND NOT a.disabled;

CREATE TABLE notification_settings (
    profile BLOB PRIMARY KEY REFERENCES profiles(id) ON DELETE CASCADE,
    choices TEXT NOT NULL
);

CREATE TABLE notifications (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    profile BLOB NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    subject BLOB,
    detail TEXT NOT NULL,
    created INTEGER NOT NULL,
    changed INTEGER NOT NULL,
    amount INTEGER NOT NULL,
    seen INTEGER NOT NULL DEFAULT 0,
    bell INTEGER NOT NULL,
    urgent INTEGER NOT NULL,
    failed INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX notification_history ON notifications(profile, created DESC, id DESC);
CREATE INDEX notification_age ON notifications(created);

-- Forget queued pushes along with the story or the subscription.
CREATE TABLE notification_push (
    story INTEGER NOT NULL REFERENCES notifications(id) ON DELETE CASCADE,
    profile BLOB NOT NULL,
    device BLOB NOT NULL,
    due INTEGER NOT NULL,
    held INTEGER NOT NULL DEFAULT 0,
    tries INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(story, device),
    FOREIGN KEY(profile, device) REFERENCES push_subscriptions(profile_id, device_id) ON DELETE CASCADE
);
CREATE INDEX notification_due ON notification_push(due);
CREATE INDEX notification_subscription ON notification_push(profile, device);

CREATE TABLE notification_sends (
    profile BLOB NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    sent INTEGER NOT NULL,
    test INTEGER NOT NULL
);
CREATE INDEX notification_recent ON notification_sends(sent);

CREATE TABLE notification_failures (
    kind TEXT NOT NULL,
    subject BLOB NOT NULL,
    since INTEGER NOT NULL,
    told INTEGER NOT NULL,
    PRIMARY KEY(kind, subject)
);

CREATE TRIGGER notify_move AFTER UPDATE OF state ON moving_in_runs
WHEN NEW.state IN ('stopped', 'finished') AND NEW.state <> OLD.state
BEGIN
    INSERT INTO notification_events(profile, kind, subject, detail)
    SELECT id, 'move_finished', NEW.id, NEW.state FROM notification_admins;
END;

CREATE TRIGGER notify_invitation AFTER UPDATE OF used ON invitations
WHEN NEW.used IS NOT NULL AND OLD.used IS NULL
BEGIN
    INSERT INTO notification_events(profile, kind, since)
    SELECT id, 'invitation_used', NEW.used FROM notification_admins;
END;

CREATE TRIGGER notify_download AFTER UPDATE OF state ON downloads
WHEN NEW.state <> OLD.state AND (NEW.state = 'ready' OR
    (NEW.state = 'failed' AND NEW.error IN ('conversion','copy_gone')))
BEGIN
    INSERT INTO notification_events(profile, kind, subject, detail)
    VALUES (NEW.profile_id, 'download_ready', NEW.device_id, coalesce(NEW.error, 'ready'));
END;

CREATE TRIGGER notify_request AFTER UPDATE OF state ON wants
WHEN NEW.state = 'met' AND OLD.state <> 'met'
BEGIN
    -- As in the request listing, the last want makes the request available.
    INSERT INTO notification_events(profile, kind, subject, detail)
    SELECT r.profile_id, 'requests', r.work_id, hex(r.library_id) FROM want_requests wr
    JOIN requests r ON r.id = wr.request_id WHERE wr.want_id = NEW.id
      AND NOT EXISTS (SELECT 1 FROM want_requests other JOIN wants w ON w.id = other.want_id
                      WHERE other.request_id = r.id AND w.state <> 'met');
END;

CREATE TRIGGER notify_arrival AFTER INSERT ON my_list_moved
WHEN EXISTS (SELECT 1 FROM library_works WHERE work_id = NEW.work_id AND reachable > 0)
BEGIN
    INSERT INTO notification_events(profile, kind, subject)
    SELECT id, 'list_available', NEW.work_id FROM profiles WHERE id = NEW.profile_id;
END;

CREATE TRIGGER notify_listed AFTER INSERT ON library_works
WHEN NEW.reachable > 0 AND NEW.kind IN ('movie', 'show')
BEGIN
    -- The worker knows which of the previous copies this profile could see.
    INSERT INTO notification_events(profile, kind, subject, detail)
    SELECT w.profile_id, 'list_available', NEW.work_id,
        (SELECT json_group_array(hex(library_id)) FROM library_works WHERE work_id = NEW.work_id
         AND library_id <> NEW.library_id AND reachable > 0)
    FROM work_states w JOIN profiles p ON p.id = w.profile_id
    WHERE w.work_id = NEW.work_id AND w.listed IS NOT NULL;
END;

CREATE TRIGGER notify_available AFTER UPDATE OF reachable ON library_works
WHEN OLD.reachable = 0 AND NEW.reachable > 0 AND NEW.kind IN ('movie', 'show')
BEGIN
    -- The worker knows which of the previous copies this profile could see.
    INSERT INTO notification_events(profile, kind, subject, detail)
    SELECT w.profile_id, 'list_available', NEW.work_id,
        (SELECT json_group_array(hex(library_id)) FROM library_works WHERE work_id = NEW.work_id
         AND library_id <> NEW.library_id AND reachable > 0)
    FROM work_states w JOIN profiles p ON p.id = w.profile_id
    WHERE w.work_id = NEW.work_id AND w.listed IS NOT NULL;
END;

CREATE TRIGGER notify_password_changed AFTER UPDATE OF password_hash ON accounts
WHEN OLD.password_hash IS NOT NEW.password_hash
BEGIN
    INSERT INTO notification_events(profile, kind, detail)
    SELECT id, 'security', 'password_changed' FROM profiles WHERE main AND account_id = NEW.id;
END;

CREATE TRIGGER notify_disabled AFTER UPDATE OF disabled ON accounts
WHEN NEW.disabled AND NOT OLD.disabled
BEGIN
    INSERT INTO notification_events(profile, kind, detail)
    SELECT id, 'security', 'disabled' FROM profiles WHERE main AND account_id = NEW.id;
END;

CREATE TRIGGER notify_passkey_added AFTER INSERT ON passkeys
BEGIN
    INSERT INTO notification_events(profile, kind, detail)
    SELECT id, 'security', 'passkey_added' FROM profiles WHERE main AND account_id = NEW.account_id;
END;

CREATE TRIGGER notify_passkey_removed AFTER DELETE ON passkeys
BEGIN
    INSERT INTO notification_events(profile, kind, detail)
    SELECT id, 'security', 'passkey_removed' FROM profiles WHERE main AND account_id = OLD.account_id;
END;

CREATE TRIGGER notify_two_step_on AFTER INSERT ON two_step
BEGIN
    INSERT INTO notification_events(profile, kind, detail)
    SELECT id, 'security', 'two_step_on' FROM profiles WHERE main AND account_id = NEW.account_id;
END;

CREATE TRIGGER notify_two_step_off AFTER DELETE ON two_step
BEGIN
    INSERT INTO notification_events(profile, kind, detail)
    SELECT id, 'security', 'two_step_off' FROM profiles WHERE main AND account_id = OLD.account_id;
END;

CREATE TRIGGER notify_app_password AFTER INSERT ON app_passwords
BEGIN
    INSERT INTO notification_events(profile, kind, detail)
    SELECT id, 'security', 'app_password' FROM profiles WHERE main AND account_id = NEW.account_id;
END;

CREATE TRIGGER notify_appointed AFTER UPDATE OF role ON profiles
WHEN OLD.role <> NEW.role AND NEW.role = 2 AND NEW.main
BEGIN
    INSERT INTO notification_events(profile, kind, subject)
    SELECT id, 'new_administrator', NEW.id FROM notification_admins;
END;

CREATE TRIGGER notify_administrator AFTER INSERT ON profiles
WHEN NEW.role = 2 AND NEW.main
BEGIN
    INSERT INTO notification_events(profile, kind, subject)
    SELECT id, 'new_administrator', NEW.id FROM notification_admins;
END;

CREATE TRIGGER notify_unreadable AFTER UPDATE OF unreadable ON locations
WHEN NEW.unreadable IS NOT OLD.unreadable AND EXISTS (
    SELECT value FROM json_each(NEW.unreadable) EXCEPT SELECT value FROM json_each(OLD.unreadable)
)
BEGIN
    INSERT INTO notification_events(profile, kind)
    SELECT id, 'scan_problems' FROM notification_admins;
END;

CREATE TRIGGER notify_problem AFTER INSERT ON files
WHEN (NEW.probe_error IS NOT NULL OR NEW.probe_tries > 0)
BEGIN
    INSERT INTO notification_events(profile, kind)
    SELECT id, 'scan_problems' FROM notification_admins;
END;

CREATE TRIGGER notify_broken AFTER UPDATE OF probe_error, probe_tries ON files
WHEN OLD.probe_error IS NULL AND OLD.probe_tries = 0 AND (NEW.probe_error IS NOT NULL OR NEW.probe_tries > 0)
BEGIN
    INSERT INTO notification_events(profile, kind)
    SELECT id, 'scan_problems' FROM notification_admins;
END;

CREATE TRIGGER forget_notification_device AFTER DELETE ON account_devices
BEGIN
    DELETE FROM push_subscriptions WHERE device_id = OLD.id AND profile_id IN
        (SELECT id FROM profiles WHERE account_id = OLD.account_id);
END;

-- A request and a list entry can arrive in either order during a scan.
CREATE VIEW notification_inbox AS
    SELECT e.*, CASE WHEN kind = 'list_available' AND EXISTS (
        SELECT 1 FROM requests r WHERE r.profile_id = e.profile AND r.work_id = e.subject
    ) THEN 'superseded' ELSE kind END AS category FROM notification_events e;

CREATE TABLE notification_updates (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    enabled INTEGER NOT NULL DEFAULT 0,
    checked INTEGER,
    announced TEXT
);
INSERT INTO notification_updates(id) VALUES(1);

ALTER TABLE push_subscriptions ADD COLUMN downloads INTEGER NOT NULL DEFAULT 1;
