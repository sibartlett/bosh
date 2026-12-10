-- The `catalog` part: a work's original language, kept in its details
-- (`$.original_language`) from its provider, for "The original language"
-- audio (playback.md#audio). Works matched before it was kept are asked
-- for once more, as the match run asks for movies matched before credits
-- (`credits_refreshed` NULL) and shows it hasn't filled (`refreshed`
-- NULL): each is written with what the provider has, its original
-- language among it. A show is filled so only from a library of its
-- text's language. Works locked against refreshes are left as they are:
-- they keep to the profile's own language until unlocked and refreshed.
UPDATE works SET credits_refreshed = NULL
WHERE kind = 'movie' AND origin = 'provider' AND refresh_locked = 0
  AND (CASE WHEN json_valid(details) THEN json_extract(details, '$.original_language') END) IS NULL;

UPDATE works SET refreshed = NULL
WHERE kind = 'show' AND origin = 'provider' AND refresh_locked = 0
  AND (CASE WHEN json_valid(details) THEN json_extract(details, '$.original_language') END) IS NULL;
