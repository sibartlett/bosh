-- The `backups` part (ops.md#backups): the backups this database was
-- restored from, noted in it as each restore puts it in place, so what
-- the server was doing as the backup was made (a move from Plex at its
-- own backup) can tell it was restored, not stopped. `made` is when the
-- backup was made, `kind` why (`daily`, `before_moving_in`…), as its own
-- table said. A restore of a backup from before this table writes it
-- first, so it may be there already.
CREATE TABLE IF NOT EXISTS restored_backups (
    made INTEGER NOT NULL,
    kind TEXT
);
