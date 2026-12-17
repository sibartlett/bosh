-- The works a provider relates a movie or show to (catalog.md#more-like-this):
-- TMDB's recommendations (`recommended`) and similar titles (`similar`), each
-- list in TMDB's order from 0, by TMDB's own ids. They're kept by id, not by
-- work, so one added to the library later is found through `work_ids`
-- without asking TMDB again.
CREATE TABLE work_related (
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    list              TEXT NOT NULL CHECK (list IN ('recommended', 'similar')),
    position          INTEGER NOT NULL,
    provider          TEXT NOT NULL,
    value             TEXT NOT NULL,
    PRIMARY KEY (work_id, list, position)
) WITHOUT ROWID;

-- When a work's related lists were last asked for; NULL for one matched
-- before they were kept, which matching asks for (scanning.md#providers).
ALTER TABLE works ADD COLUMN related_fetched INTEGER;

-- Movies and shows matched before their related lists were kept.
CREATE INDEX works_without_related ON works (id)
WHERE origin = 'provider' AND related_fetched IS NULL AND kind IN ('movie', 'show');
