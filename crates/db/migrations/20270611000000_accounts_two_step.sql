-- Two-step sign-in (accounts.md#two-step-sign-in), requiring it of
-- everyone, and password sign-in turned off while single sign-on is on
-- (accounts.md#password-sign-in).

-- An account's two-step sign-in: a row while it's on. The authenticator
-- app's secret is sealed with a key from secret.key (ops.md#keys), bound
-- to the account; a code works once (the step of the last one taken is
-- kept). Its columns are NULL for an account whose second steps are its
-- passkeys alone (SEC7).
CREATE TABLE two_step (
    account_id BLOB PRIMARY KEY NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    created INTEGER NOT NULL,              -- when it was turned on
    app_nonce BLOB,
    app_sealed BLOB,
    app_added INTEGER,                     -- when the app was set up
    app_last_step INTEGER NOT NULL DEFAULT -1,
    -- Wrong codes in a row: at 100 the app's codes stop, until an app is
    -- set up again, and only a recovery code (or a passkey) follows the
    -- password.
    wrong_in_a_row INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;

-- Ten recovery codes while two-step is on, each used once: only their
-- SHA-256 (with the account's id), as they're 80 random bits.
CREATE TABLE recovery_codes (
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    code_hash BLOB NOT NULL,
    PRIMARY KEY (account_id, code_hash)
) WITHOUT ROWID;

-- How people sign in, server-wide: two-step sign-in required of every
-- account with a password, and whether passwords sign in to the web
-- client (off only while single sign-on is on). One row.
CREATE TABLE sign_in_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    two_step_required INTEGER NOT NULL DEFAULT 0,
    password_sign_in INTEGER NOT NULL DEFAULT 1
);

INSERT INTO sign_in_settings (id) VALUES (1);

-- The accounts that set two-step sign-in up before anything else: while
-- it's required, every account with a password and no second step. The
-- one place the rule is written, read wherever a session is.
CREATE VIEW two_step_setup_needed AS
SELECT a.id AS account_id
FROM accounts a JOIN sign_in_settings s ON s.id = 1
WHERE s.two_step_required = 1 AND a.password_hash IS NOT NULL
  AND NOT EXISTS (SELECT 1 FROM two_step t WHERE t.account_id = a.id);

-- The accounts, other than the owner's, that sign in only with a password:
-- no link through a provider that's on. Password sign-in stays on while
-- there are any, so nobody is locked out. A disabled account signs in no
-- way, so it doesn't count.
CREATE VIEW password_only_accounts AS
SELECT a.id AS account_id, a.name
FROM accounts a
WHERE a.password_hash IS NOT NULL AND a.disabled = 0
  AND NOT EXISTS (SELECT 1 FROM profiles p WHERE p.account_id = a.id AND p.role = 1)
  AND NOT EXISTS (SELECT 1 FROM sign_in_links l JOIN sign_in_providers sp ON sp.id = l.provider_id
                  WHERE l.account_id = a.id AND sp.enabled = 1);

-- Password sign-in stays on, whatever is stored, while it couldn't be
-- turned off: no single sign-on provider is on, or some account would sign
-- in only with a password. A row then.
CREATE VIEW password_sign_in_stays_on AS
SELECT 1 AS stays
WHERE NOT EXISTS (SELECT 1 FROM sign_in_providers WHERE kind = 'oidc' AND enabled = 1)
   OR EXISTS (SELECT 1 FROM password_only_accounts);
