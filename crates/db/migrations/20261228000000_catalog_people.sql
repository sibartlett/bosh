-- The `catalog` part: people's photos and folded names, and works without
-- credits yet.

-- People's photos, fetched as works' pictures are (catalog.md#people): one
-- that couldn't be fetched is tried again later, waiting longer each time.
ALTER TABLE people ADD COLUMN photo_tries INTEGER NOT NULL DEFAULT 0;
ALTER TABLE people ADD COLUMN photo_retry_at INTEGER;

-- Photos with an address and nothing fetched, for the fetching job.
CREATE INDEX people_photos_to_fetch ON people (id) WHERE photo IS NULL AND photo_url IS NOT NULL;

-- Works matched before credits were fetched, for fetching them.
CREATE INDEX works_without_credits ON works (id) WHERE origin = 'provider' AND credits_refreshed IS NULL;

-- A person's name folded as search folds it (case, accents, punctuation),
-- each word after a space: " zoe saldana ". Search finds a word of it by
-- its start (catalog.md#search).
ALTER TABLE people ADD COLUMN folded TEXT NOT NULL DEFAULT '';
