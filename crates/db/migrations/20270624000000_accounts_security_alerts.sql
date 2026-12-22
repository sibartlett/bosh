-- Forgetting a session mustn't make its next sign-in look like a new
-- browser. Keep only a hash of the browser cookie or app's device id.
CREATE TABLE sign_in_devices (
    account BLOB NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    device BLOB NOT NULL,
    seen INTEGER NOT NULL,
    PRIMARY KEY(account, device)
);
CREATE INDEX sign_in_devices_age ON sign_in_devices(seen);

ALTER TABLE sessions ADD COLUMN sign_in_device BLOB;
ALTER TABLE jellyfin_tokens ADD COLUMN sign_in_device BLOB;

CREATE TRIGGER browser_seen AFTER UPDATE OF last_used ON sessions
WHEN NEW.last_used > OLD.last_used
BEGIN
    UPDATE sign_in_devices SET seen = NEW.last_used
    WHERE account = NEW.account_id AND device = NEW.sign_in_device AND seen < NEW.last_used;
END;

-- An app token can still be used after its device aged out at 90 days.
CREATE TRIGGER app_seen AFTER UPDATE OF last_used ON jellyfin_tokens
WHEN NEW.last_used > OLD.last_used AND NEW.sign_in_device IS NOT NULL
BEGIN
    INSERT INTO sign_in_devices(account, device, seen)
    VALUES (NEW.account_id, NEW.sign_in_device, NEW.last_used)
    ON CONFLICT(account, device) DO UPDATE SET seen = MAX(seen, excluded.seen);
END;
