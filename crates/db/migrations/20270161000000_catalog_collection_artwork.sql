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
-- NULL until it's made.
CREATE TABLE composed_covers (
    key               TEXT PRIMARY KEY,
    posters           TEXT NOT NULL,
    blob              TEXT
) WITHOUT ROWID;
