-- Browsers' names (web.md#casting-and-remote-control): the name the person
-- gave a browser of the account, under Account, shown wherever it's listed
-- as a player in place of its browser and system ("Safari on Mac"). Keyed
-- by the account and the browser's own id, the one it plays with, so one
-- account's word about a browser never reaches another's. A browser with
-- no row has its own name.
CREATE TABLE browser_names (
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    id BLOB NOT NULL,
    name TEXT NOT NULL,
    PRIMARY KEY (account_id, id)
) WITHOUT ROWID;
