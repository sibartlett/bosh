-- Sessions that ended without the person signing out, and why, so the web
-- client's sign-in page can say (accounts.md#sessions). Only the token's
-- SHA-256, as the sessions keep it; kept until the session would have
-- ended anyway, 30 days after it was last used. Never in a backup.
--
-- `IF NOT EXISTS`: a restore writes this table into a backup from an older
-- version before that backup is migrated (backups' `carry_ended_sessions`).
CREATE TABLE IF NOT EXISTS ended_sessions (
    token_hash BLOB PRIMARY KEY NOT NULL,
    reason TEXT NOT NULL,                  -- 'server_restored'
    last_used INTEGER NOT NULL             -- the session's last use
) WITHOUT ROWID;
