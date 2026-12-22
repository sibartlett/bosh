-- The address the server's environment set at the last start, as JSON; none
-- when what's saved here was in use (remote.md#from-the-environment). The
-- checks kept are of the address in use, so a start with another clears them.
ALTER TABLE away_address ADD COLUMN configured TEXT;
