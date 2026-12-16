-- Single sign-on's identity layer (accounts.md#the-identity-layer): the
-- providers people sign in through, and the links from each provider's
-- people to accounts here. The settings show one provider of each kind;
-- the schema allows several.

-- A way in besides a password: its kind (`oidc`; `tailscale` later) and its
-- settings. A provider is code in Bosh: there are no plugins.
CREATE TABLE sign_in_providers (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7; a new issuer is a new provider
    kind TEXT NOT NULL,                    -- 'oidc'
    name TEXT NOT NULL,                    -- for its button: "Sign in with <name>"
    enabled INTEGER NOT NULL DEFAULT 1,    -- off keeps the settings and the links
    -- The kind's own settings, as JSON (an OpenID Connect provider's issuer
    -- and client id).
    settings TEXT NOT NULL DEFAULT '{}',
    -- This server's saved address, where sign-ins through it start and end
    -- and where linking and confirming happen (accounts.md#openid-connect).
    address TEXT NOT NULL DEFAULT '',
    -- Its client secret, a secret of the server's, sealed with a key from
    -- secret.key (ops.md#keys); never shown again.
    secret_nonce BLOB,
    secret_sealed BLOB,
    -- Who gets an account at a first sign-in: 'nobody', 'anyone' or 'group'
    -- (new_accounts_group), and what they start with, as JSON
    -- (accounts::sso::StartingLimits). Always members.
    new_accounts TEXT NOT NULL DEFAULT 'nobody',
    new_accounts_group TEXT,
    new_accounts_limits TEXT NOT NULL DEFAULT '{}',
    -- People in this group are administrators while it says so: a grant
    -- of 4 hours from its last answer, never a stored role.
    admin_group TEXT,
    -- Signing out of Bosh signs out at the provider too, where it can.
    sign_out_there INTEGER NOT NULL DEFAULT 0,
    -- How it last answered: 'working', 'unreachable' or 'turned_down', and when.
    state TEXT,
    state_at INTEGER,
    created INTEGER NOT NULL
);

-- An identity at a provider, linked to one account. The subject is the
-- provider's stable id for the person (OpenID Connect's `sub`), never an
-- email address or a name.
CREATE TABLE sign_in_links (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    provider_id BLOB NOT NULL REFERENCES sign_in_providers (id) ON DELETE CASCADE,
    subject TEXT NOT NULL,
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    name TEXT NOT NULL DEFAULT '',         -- the provider's name for them, as last said ("Linked as priya")
    created INTEGER NOT NULL,
    last_used INTEGER,
    -- Administration by the provider's group: until when it lasts.
    admin_until INTEGER,
    -- Whether the provider's last sign-in used a second factor (its `amr`):
    -- kept, and asks nothing until Bosh's own two-step sign-in is built.
    second_factor INTEGER NOT NULL DEFAULT 0,
    UNIQUE (provider_id, subject),
    UNIQUE (provider_id, account_id)
);

CREATE INDEX sign_in_links_by_account ON sign_in_links (account_id);

-- Administration by a provider's group, while the provider is on: the one
-- place the rule is written, read wherever a role is.
CREATE VIEW admin_grants AS
SELECT l.account_id, l.admin_until
FROM sign_in_links l JOIN sign_in_providers p ON p.id = l.provider_id
WHERE p.enabled = 1 AND l.admin_until IS NOT NULL;

-- Which link signed each session in, if one did, so unlinking can sign
-- those out; and whether administration was last confirmed through a
-- provider, which is the only way an administrator by a provider's group
-- confirms. The sign-out hint (OpenID Connect's ID token) is for signing
-- out at the provider too.
ALTER TABLE sessions ADD COLUMN link_id BLOB REFERENCES sign_in_links (id) ON DELETE SET NULL;
ALTER TABLE sessions ADD COLUMN confirmed_by_link INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN sign_out_hint TEXT;

CREATE INDEX sessions_by_link ON sessions (link_id);
