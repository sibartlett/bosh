-- The `proxies` part: the reverse proxies the owner trusts, from Settings →
-- Network (specs/remote.md#named-proxies). Unused when the config file, the
-- environment or a flag sets `trusted_proxies`. Times are milliseconds since
-- 1970.
CREATE TABLE proxies_trusted (
    network      TEXT PRIMARY KEY NOT NULL,  -- an address (`127.0.0.1`) or a network (`172.18.0.0/16`), its bits past the prefix zero
    added        INTEGER NOT NULL,
    confirmed_by BLOB,                       -- for one on the internet: the profile that confirmed it
    confirmed_at INTEGER
);
