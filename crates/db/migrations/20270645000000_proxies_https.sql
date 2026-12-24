-- When a page on HTTPS last came from each address, in milliseconds since
-- 1970 and to within the hour (accounts.md#password-sign-in): where a proxy
-- is. Read as the server starts, then kept in memory and written back.
-- The latest 256, for 30 days. Never in a backup (ops.md#backups): they
-- belong to the network the server is on.
CREATE TABLE proxies_https (
    address TEXT PRIMARY KEY NOT NULL,
    at      INTEGER NOT NULL
) WITHOUT ROWID;
