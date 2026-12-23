-- The server's environment can set the single sign-on provider
-- (accounts.md#from-the-environment). Links belong to a provider's row, so
-- one it sets has a row too, without its client secret.
--
-- `saved` is 1 when Settings saved the provider, 0 when only the
-- environment ever set it. `in_use` is 0 while another provider of its kind
-- is used instead: its links are kept, and sign nobody in.
ALTER TABLE sign_in_providers ADD COLUMN saved INTEGER NOT NULL DEFAULT 1;
ALTER TABLE sign_in_providers ADD COLUMN in_use INTEGER NOT NULL DEFAULT 1;

-- The providers that sign people in: the one place that rule is written.
CREATE VIEW sign_in_providers_on AS
SELECT id, kind FROM sign_in_providers WHERE enabled = 1 AND in_use = 1;

DROP VIEW password_sign_in_stays_on;
DROP VIEW password_only_accounts;
DROP VIEW admin_grants;

-- As they were, but for the providers that are on now.
CREATE VIEW admin_grants AS
SELECT l.account_id, l.admin_until
FROM sign_in_links l JOIN sign_in_providers_on p ON p.id = l.provider_id
WHERE l.admin_until IS NOT NULL;

CREATE VIEW password_only_accounts AS
SELECT a.id AS account_id, a.name
FROM accounts a
WHERE a.password_hash IS NOT NULL AND a.disabled = 0
  AND NOT EXISTS (SELECT 1 FROM profiles p WHERE p.account_id = a.id AND p.role = 1)
  AND NOT EXISTS (SELECT 1 FROM sign_in_links l JOIN sign_in_providers_on sp ON sp.id = l.provider_id
                  WHERE l.account_id = a.id)
  AND NOT EXISTS (SELECT 1 FROM working_passkeys k WHERE k.account_id = a.id);

CREATE VIEW password_sign_in_stays_on AS
SELECT 1 AS stays
WHERE NOT EXISTS (SELECT 1 FROM sign_in_providers_on WHERE kind = 'oidc')
   OR EXISTS (SELECT 1 FROM password_only_accounts);
