-- Each Radarr or Sonarr connection's webhook key (automation.md#security):
-- 128 bits the server made, in the address the service calls. Made when an
-- administrator first asks for the address, and again when they ask for a
-- new one; it goes with its connection.
CREATE TABLE automation_hooks (
    connection_id BLOB PRIMARY KEY NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    key BLOB NOT NULL,
    made INTEGER NOT NULL
) WITHOUT ROWID;
