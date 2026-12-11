-- The `catalog` part: a work's original language, kept in its details
-- (`$.original_language`, '' when asked and not known) from its
-- provider, for "The original language" audio (playback.md#audio).
-- Movies matched before it was kept are asked for once more, as the match
-- run asks for movies matched before credits (`credits_refreshed` NULL),
-- each written with what the provider has, its original language among
-- it. Shows without one are asked for by the match run as it fills shows
-- (catalog.md#refreshing), with no mark needed. Works locked against
-- refreshes are left as they are.
UPDATE works SET credits_refreshed = NULL
WHERE kind = 'movie' AND origin = 'provider' AND refresh_locked = 0
  AND (CASE WHEN json_valid(details) THEN json_extract(details, '$.original_language') END) IS NULL;
