-- Whether a location's last scan found so many files missing that it took
-- none for gone (scanning.md#finding-changes): its missing files stay
-- listed, as missing, until they're back, a scan finds few enough missing,
-- or an administrator forgets them. While it's 0, a missing file's copy is
-- hidden at once, as if it had gone, and is removed after a day.
ALTER TABLE locations ADD COLUMN holding INTEGER NOT NULL DEFAULT 0;
