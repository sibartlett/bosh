-- Close calls (scanning.md#needs-a-match): works matched without a clear
-- lead, by a tie-breaker (the runtime, votes, popularity, the provider's
-- order) or by a score only a little ahead, listed beside Needs a match
-- for the owner to check. A work the owner fixes, says is right, or that
-- goes has no row.
CREATE TABLE match_close_calls (
    work_id           BLOB PRIMARY KEY REFERENCES works (id) ON DELETE CASCADE,
    -- When it was matched.
    decided           INTEGER NOT NULL,
    -- The provider matched: tmdb.
    provider          TEXT NOT NULL,
    -- What settled it: score, runtime, votes, popularity, order.
    settled           TEXT NOT NULL,
    -- Shown only: the candidate taken, and those that came near, best
    -- first, as match_attempts.candidates keeps them.
    chosen            TEXT NOT NULL,
    runners_up        TEXT NOT NULL DEFAULT '[]'
) WITHOUT ROWID;
CREATE INDEX match_close_calls_by_decided ON match_close_calls (decided);

-- Matching takes more than it did: the works waiting are decided again at
-- the matcher's next run, not a week after they were last tried.
UPDATE match_attempts SET tried = 0;
