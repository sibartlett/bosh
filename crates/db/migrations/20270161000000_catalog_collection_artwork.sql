-- A collection's and a box set's own artwork, and the covers the server
-- composes (catalog.md#a-collections-cover, catalog.md#box-sets).

-- A collection's chosen poster and backdrop, as JSON, NULL for automatic:
-- `{"source": "upload" | "link" | "plex", "blob", "width", "height"}` for
-- a picture of its own (in the blob store, and so in backups), `{"source":
-- "work", "work": "<hex id>"}` for one of its works' pictures (that work's
-- as it is now), or, for the backdrop, `{"source": "none"}`.
ALTER TABLE collections ADD COLUMN poster_choice TEXT;
ALTER TABLE collections ADD COLUMN backdrop_choice TEXT;
-- The poster and backdrop a move from Plex brought, kept apart so they
-- stay a choice after another is made: `{"blob", "width", "height"}`.
ALTER TABLE collections ADD COLUMN plex_poster TEXT;
ALTER TABLE collections ADD COLUMN plex_backdrop TEXT;

-- A box set's choice over TMDB's own: `automatic` (its films' cover, or its
-- first film's backdrop), `none` (a backdrop only), or NULL: its chosen
-- picture (a row of `artwork` from its owner), else TMDB's, else automatic.
ALTER TABLE box_sets ADD COLUMN poster_choice TEXT;
ALTER TABLE box_sets ADD COLUMN backdrop_choice TEXT;

-- The covers the server composes from works' posters: derived, so never
-- backed up (a backup empties this table in its copy) and safe to clear.
-- `key` is the layout's version and the posters' hashes, hashed; `posters`
-- the hashes, as a JSON array, to make it again; `blob` the picture made,
-- NULL until it's made; `seen` when a listing last named it (milliseconds,
-- to the day): one unseen for 30 days is forgotten, its picture with it.
CREATE TABLE composed_covers (
    key               TEXT PRIMARY KEY,
    posters           TEXT NOT NULL,
    blob              TEXT,
    seen              INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;

-- TMDB's picture of a box set stays chosen beneath an owner's, and so
-- fetched: what a profile that may not see a chosen film is shown.
UPDATE artwork SET chosen = 1 WHERE box_set_id IS NOT NULL AND source = 'provider';
