-- The catalog's record of matching (scanning.md#identifying,
-- scanning.md#needs-a-match): works not yet identified that a search
-- couldn't match on its own, with when it was tried, so each isn't asked
-- of providers again at every pass, and the best candidates it found, for
-- administrators choosing. A work matched, merged or removed has no row.
CREATE TABLE match_attempts (
    work_id           BLOB PRIMARY KEY REFERENCES works (id) ON DELETE CASCADE,
    -- When the providers were last asked.
    tried             INTEGER NOT NULL,
    -- The provider asked: tmdb.
    provider          TEXT NOT NULL,
    -- Shown only: the best candidates, as [{"id", "title", "year",
    -- "score"}], best first.
    candidates        TEXT NOT NULL DEFAULT '[]'
) WITHOUT ROWID;
CREATE INDEX match_attempts_by_tried ON match_attempts (tried);
