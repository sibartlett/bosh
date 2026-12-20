-- Passkeys (accounts.md#passkeys): signing in with one by itself, and one
-- as the second step after a password.

-- An account's passkeys, at most 10 each. What's kept is webauthn-rs's
-- record of it (its public key, its counter and its flags), never anything
-- that could sign in by itself. A passkey works only at the name it was
-- made at (`rp_id`): one made at a name passkeys no longer belong to stays
-- listed, so it can be removed, and signs in nowhere.
CREATE TABLE passkeys (
    id BLOB PRIMARY KEY NOT NULL,
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    -- The authenticator's id for it: one account's only.
    credential_id BLOB NOT NULL UNIQUE,
    rp_id TEXT NOT NULL,
    name TEXT NOT NULL,
    credential TEXT NOT NULL,              -- webauthn-rs's Passkey, as JSON
    added INTEGER NOT NULL,
    last_used INTEGER,
    -- The session it last signed in, for "used to sign in here".
    last_session BLOB
) WITHOUT ROWID;

CREATE INDEX passkeys_by_account ON passkeys (account_id);

-- Where passkeys belong: the address they're made and used at, and its
-- name (the WebAuthn relying party's id). None until one is chosen; the
-- away address becomes the default once there is one (SEC5).
ALTER TABLE sign_in_settings ADD COLUMN passkeys_address TEXT;
ALTER TABLE sign_in_settings ADD COLUMN passkeys_rp_id TEXT;

-- Two-step turned on for an account by Require, with its passkeys as its
-- second step: its ten recovery codes are made and shown at its next
-- sign-in.
ALTER TABLE two_step ADD COLUMN recovery_codes_due INTEGER NOT NULL DEFAULT 0;

-- The passkeys that work: made at the name passkeys belong to now.
CREATE VIEW working_passkeys AS
SELECT k.*
FROM passkeys k JOIN sign_in_settings s ON s.id = 1
WHERE k.rp_id = s.passkeys_rp_id;

-- The accounts with a second step: two-step sign-in on, or a passkey that
-- works.
CREATE VIEW accounts_with_second_step AS
SELECT a.id AS account_id
FROM accounts a
WHERE EXISTS (SELECT 1 FROM two_step t WHERE t.account_id = a.id)
   OR EXISTS (SELECT 1 FROM working_passkeys k WHERE k.account_id = a.id);

-- An account with a passkey that works has a way in besides its password,
-- as a provider's link is: password sign-in can go off with it.
DROP VIEW password_only_accounts;
CREATE VIEW password_only_accounts AS
SELECT a.id AS account_id, a.name
FROM accounts a
WHERE a.password_hash IS NOT NULL AND a.disabled = 0
  AND NOT EXISTS (SELECT 1 FROM profiles p WHERE p.account_id = a.id AND p.role = 1)
  AND NOT EXISTS (SELECT 1 FROM sign_in_links l JOIN sign_in_providers sp ON sp.id = l.provider_id
                  WHERE l.account_id = a.id AND sp.enabled = 1)
  AND NOT EXISTS (SELECT 1 FROM working_passkeys k WHERE k.account_id = a.id);
