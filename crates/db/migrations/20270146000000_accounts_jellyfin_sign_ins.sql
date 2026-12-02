-- The `accounts` part: Jellyfin sign-ins' follow-ups (jellyfin.md,
-- accounts.md#quick-connect-approval).
--
-- What a Jellyfin app last said it can do (`/Sessions/Capabilities`), as
-- the jellyfin part writes it (JSON), kept with its sign-in: a restart, or
-- an app forgotten from memory, doesn't lose it until the app says it again.
ALTER TABLE jellyfin_tokens ADD COLUMN capabilities TEXT;

-- The network a Quick Connect code was asked from (an IPv4 address's /24,
-- an IPv6 address's /48; empty when unknown): codes waiting are bounded
-- per network, so a flood from one can't use up everyone's.
ALTER TABLE quick_connect_requests ADD COLUMN network TEXT NOT NULL DEFAULT '';
-- Asked from away from home (not a local network's address): only these
-- count toward the bound on codes waiting in all.
ALTER TABLE quick_connect_requests ADD COLUMN away INTEGER NOT NULL DEFAULT 1;

CREATE INDEX quick_connect_requests_by_network ON quick_connect_requests (network);
