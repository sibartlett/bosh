-- The provider a work's audience rating is from is kept with it, in
-- `details.audience_provider` (catalog.md#fields), as a refresh writes it.
-- Every rating kept before it was is TMDB's, the only provider that has
-- given one.
UPDATE works SET details = json_set(details, '$.audience_provider', 'tmdb')
WHERE audience_rating IS NOT NULL AND json_valid(details)
  AND json_extract(details, '$.audience_provider') IS NULL;
