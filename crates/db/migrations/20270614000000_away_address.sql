-- Bosh's address (remote.md#one-address): the one HTTPS address the
-- household uses at home and away, how it's reached, and the last result of
-- each check (remote.md#the-check). One row, made here as Home only. The
-- owner alone sets it.
CREATE TABLE away_address (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    way         TEXT NOT NULL,     -- home, home_https, tailscale, funnel or proxy
    name        TEXT,              -- `bosh.example.com`, a port where it needs one; none at Home only
    set_by      BLOB,              -- the profile that set it last
    set_at      INTEGER,
    away_check  TEXT,              -- the last check from away, as JSON
    home_check  TEXT,              -- the last check from home, as JSON
    home_public TEXT NOT NULL DEFAULT '[]' -- the home's public addresses, as the check from home found them (JSON)
);

INSERT INTO away_address (id, way) VALUES (1, 'home');
