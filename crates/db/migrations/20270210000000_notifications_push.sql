-- The `notifications` part: web push (notifications.md#channels), built
-- for the download kinds alone (notifications.md#downloads-by-web-push).
-- Times are milliseconds since 1970. Keys and subscriptions are sealed
-- with a key derived from `secret.key` (ops.md#keys): without it they
-- can't be read, and browsers turn push on again.

-- The server's VAPID key pair (RFC 8292): its P-256 private key, sealed.
-- One row, made at first need.
CREATE TABLE push_keys (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    nonce BLOB NOT NULL,
    sealed BLOB NOT NULL,
    created INTEGER NOT NULL
);

-- A browser's push subscription, one per profile and device: its endpoint
-- and keys, sealed and bound to the pair. The device is one of the
-- account's download devices, and goes with it. With what the device was
-- last told, for the rules in notifications.md.
CREATE TABLE push_subscriptions (
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    device_id BLOB NOT NULL,
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    nonce BLOB NOT NULL,
    sealed BLOB NOT NULL,                  -- the endpoint, p256dh and auth, as JSON
    created INTEGER NOT NULL,
    ready_told INTEGER NOT NULL DEFAULT 0, -- ready downloads up to this time were told
    failed_told INTEGER NOT NULL DEFAULT 0,-- failed downloads up to this time were told
    sent INTEGER NOT NULL DEFAULT 0,       -- when anything was last sent
    nudged INTEGER NOT NULL DEFAULT 0,     -- when the last nudge was sent
    PRIMARY KEY (profile_id, device_id),
    FOREIGN KEY (account_id, device_id) REFERENCES download_devices (account_id, id) ON DELETE CASCADE
) WITHOUT ROWID;

CREATE INDEX push_subscriptions_by_device ON push_subscriptions (account_id, device_id);
