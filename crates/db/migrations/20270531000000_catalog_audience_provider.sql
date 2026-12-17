-- A rating from no votes (TMDB's 0 for a title nobody has rated, with a
-- count of 0 or none) is no score: it's no longer kept (catalog.md#fields).
UPDATE works SET audience_rating = NULL, audience_votes = NULL
WHERE audience_rating IS NOT NULL
  AND (audience_votes = 0 OR (audience_votes IS NULL AND audience_rating = 0));

-- The provider a work's audience rating is from is kept with it, in
-- `details.audience_provider`, as a refresh writes it. Every rating kept
-- before it was is TMDB's, the only provider that has given one.
UPDATE works SET details = json_set(details, '$.audience_provider', 'tmdb')
WHERE audience_rating IS NOT NULL AND json_valid(details)
  AND json_extract(details, '$.audience_provider') IS NULL;
