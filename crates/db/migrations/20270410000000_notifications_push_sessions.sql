-- The `notifications` part: the session each push subscription was made
-- with, or its profile last checked in with on the device
-- (notifications.md#downloads-by-web-push). Once that session ends (signed
-- out there or from another device, or expired), the subscription goes
-- with it, so a browser no one is signed in on is told nothing. Those made
-- before, or by a sign-in that isn't a session, have none, and stay.
ALTER TABLE push_subscriptions ADD COLUMN session_id BLOB REFERENCES sessions (id) ON DELETE CASCADE;

CREATE INDEX push_subscriptions_by_session ON push_subscriptions (session_id) WHERE session_id IS NOT NULL;
