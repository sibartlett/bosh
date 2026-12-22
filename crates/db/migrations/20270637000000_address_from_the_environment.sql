-- The address the server's environment set at the last start, as JSON; none
-- when what's saved here was in use (remote.md#from-the-environment). The
-- checks kept are of the address in use, so a start with another clears them.
ALTER TABLE away_address ADD COLUMN configured TEXT;

-- 1 when the owner chose another address for passkeys than Bosh's: they
-- stay at it when Bosh's changes (accounts.md#passkeys). Until now nothing
-- told that from passkeys left behind: it's taken for a choice where some
-- were made there, as those stay either way.
ALTER TABLE sign_in_settings ADD COLUMN passkeys_own_address INTEGER NOT NULL DEFAULT 0;
UPDATE sign_in_settings SET passkeys_own_address = 1
WHERE EXISTS (SELECT 1 FROM working_passkeys)
  AND EXISTS (SELECT 1 FROM away_address a
              WHERE a.id = 1 AND a.way <> 'home' AND 'https://' || a.name <> passkeys_address);
