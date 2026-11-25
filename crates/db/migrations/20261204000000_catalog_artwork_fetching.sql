-- The `catalog` part: fetching the chosen pictures (catalog.md#artwork).

-- A picture that couldn't be fetched: how many times in a row, when it's
-- tried again, and why it failed last.
ALTER TABLE artwork ADD COLUMN fetch_tries INTEGER NOT NULL DEFAULT 0;
ALTER TABLE artwork ADD COLUMN fetch_retry_at INTEGER;
ALTER TABLE artwork ADD COLUMN fetch_error TEXT;

-- The fetch job looks for chosen pictures with an address and no blob.
CREATE INDEX artwork_to_fetch ON artwork (id) WHERE chosen = 1 AND blob IS NULL AND url IS NOT NULL;

-- A blob that went missing from the data folder is fetched again by the
-- pictures that refer to it.
CREATE INDEX artwork_by_blob ON artwork (blob) WHERE blob IS NOT NULL;
