-- The `accounts` part: the server's name, as people see it signing in and
-- on invitations (web.md#signing-in). NULL until setup or Settings names
-- it. One row.
CREATE TABLE server_name (
    id   INTEGER PRIMARY KEY CHECK (id = 1),
    name TEXT
);
INSERT INTO server_name (id, name) VALUES (1, NULL);
