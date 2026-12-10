-- The `accounts` part: a profile's audio language (playback.md#audio).
-- 'original' is the work's original language, then the profile's own,
-- then the file's default; NULL, as a new profile has it, is the
-- profile's own language (its titles'), then the file's default.
--
-- Before, NULL was labelled "The original language" but played the
-- file's default track: profiles left on it move to the original rule
-- the label promised.
UPDATE profiles SET audio_language = 'original' WHERE audio_language IS NULL;
