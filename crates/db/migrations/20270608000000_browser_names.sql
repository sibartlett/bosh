-- Browsers' names (web.md#casting-and-remote-control): the name the person
-- gave a browser of the account, under Account, shown wherever it's listed
-- as a player in place of its browser and system ("Safari on Mac"). Keyed
-- by the account and the browser's own id, the one it plays with, so one
-- account's word about a browser never reaches another's. A browser with
-- no row has its own name. An account keeps 64 at most: naming another
-- gives the one named longest ago back its own (a browser whose storage
-- was cleared can't clear its own row).
CREATE TABLE browser_names (
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    id BLOB NOT NULL,
    name TEXT NOT NULL,
    named INTEGER NOT NULL,                -- when it was named
    PRIMARY KEY (account_id, id)
) WITHOUT ROWID;
