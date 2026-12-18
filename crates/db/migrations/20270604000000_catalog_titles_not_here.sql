-- Titles that aren't here (automation.md#titles-that-arent-here): movies and
-- shows the server has no copy of, as TMDB's lists gave them (a search, a
-- work's recommendations, a person's credits) or their own details, kept as
-- references, not works, so browsing doesn't fill the catalog
-- (catalog.md#availability-and-wants). One per TMDB id and kind, matched to
-- works by `work_ids` first: one the server has is never shown as one that
-- isn't here. Kept a week from `fetched`, and fetched again only when shown
-- after that; one in someone's My List is kept until it's taken out.
CREATE TABLE titles_not_here (
    kind              TEXT NOT NULL CHECK (kind IN ('movie', 'show')),
    tmdb              TEXT NOT NULL,
    title             TEXT NOT NULL,
    -- Its first release, YYYY-MM-DD; a show's first episode's.
    date              TEXT,
    year              INTEGER,
    overview          TEXT,
    -- Where TMDB keeps its poster, which only the server fetches.
    poster_url        TEXT,
    -- Its poster's hash in the blob store, once someone was shown it, and
    -- the address it was fetched from: the poster only while that's still
    -- `poster_url`, kept until the next is fetched so the old picture can
    -- go then.
    poster            TEXT,
    poster_from       TEXT,
    -- A show's season numbers as a JSON array, once its own details were
    -- fetched (a page opened); NULL before.
    seasons           TEXT,
    fetched           INTEGER NOT NULL,
    PRIMARY KEY (kind, tmdb)
) WITHOUT ROWID;

CREATE INDEX titles_not_here_by_fetched ON titles_not_here (fetched);

-- The references that are still not here: every read of them goes through
-- this, so one the server has, by TMDB's id, is never given as one that
-- isn't, nor a poster fetched from an address TMDB no longer gives.
CREATE VIEW titles_absent AS
SELECT t.kind, t.tmdb, t.title, t.date, t.year, t.overview, t.poster_url,
       CASE WHEN t.poster_from IS t.poster_url THEN t.poster END AS poster, t.seasons, t.fetched
FROM titles_not_here t
WHERE NOT EXISTS (SELECT 1 FROM work_ids i WHERE i.provider = 'tmdb' AND i.kind = t.kind AND i.value = t.tmdb);

-- A person's other work: the titles their credits on TMDB name, fetched with
-- their details when their page is opened (catalog.md#people), each part
-- once, in TMDB's order. Those here are left out as they're read.
CREATE TABLE person_titles (
    person_id         BLOB NOT NULL REFERENCES people (id) ON DELETE CASCADE,
    kind              TEXT NOT NULL,
    tmdb              TEXT NOT NULL,
    role              TEXT NOT NULL,
    character         TEXT NOT NULL DEFAULT '',
    position          INTEGER NOT NULL,
    PRIMARY KEY (person_id, kind, tmdb, role, character),
    FOREIGN KEY (kind, tmdb) REFERENCES titles_not_here (kind, tmdb) ON DELETE CASCADE
) WITHOUT ROWID;

CREATE INDEX person_titles_by_title ON person_titles (kind, tmdb);

-- When a person's credits were last fetched; NULL for never.
ALTER TABLE people ADD COLUMN titles_fetched INTEGER;

CREATE INDEX people_by_titles_fetched ON people (titles_fetched) WHERE titles_fetched IS NOT NULL;

-- Titles that aren't here in a profile's My List (catalog.md#peoples-data),
-- since when. One that arrives, matched to a work by its TMDB id, becomes
-- that work in My List, keeping when it was added.
CREATE TABLE my_list_titles (
    profile_id        BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    kind              TEXT NOT NULL,
    tmdb              TEXT NOT NULL,
    added             INTEGER NOT NULL,
    PRIMARY KEY (profile_id, kind, tmdb),
    FOREIGN KEY (kind, tmdb) REFERENCES titles_not_here (kind, tmdb)
) WITHOUT ROWID;

CREATE INDEX my_list_titles_by_title ON my_list_titles (kind, tmdb);

-- Entries the trigger below moved, until they're told to those listening
-- (Catalog::tell_my_list_moves): a scan or match tells them as it ends.
CREATE TABLE my_list_moved (
    profile_id        BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    work_id           BLOB NOT NULL,
    seq               INTEGER NOT NULL
);

-- A title in someone's My List that arrives, as a work gains its TMDB id
-- (a request's, a scan's, a match's), becomes that work in My List at
-- once, keeping when it was added (or the work's own, where it was listed
-- already), as a change of the profile's.
CREATE TRIGGER my_list_titles_arrived AFTER INSERT ON work_ids
WHEN new.provider = 'tmdb' AND EXISTS (SELECT 1 FROM my_list_titles m WHERE m.kind = new.kind AND m.tmdb = new.value)
BEGIN
    INSERT INTO profile_seq (profile_id, value)
    SELECT m.profile_id, 1 FROM my_list_titles m WHERE m.kind = new.kind AND m.tmdb = new.value
    ON CONFLICT (profile_id) DO UPDATE SET value = value + 1;
    INSERT INTO work_states (profile_id, work_id, listed, seq)
    SELECT m.profile_id, new.work_id, m.added, (SELECT q.value FROM profile_seq q WHERE q.profile_id = m.profile_id)
    FROM my_list_titles m WHERE m.kind = new.kind AND m.tmdb = new.value
    ON CONFLICT (profile_id, work_id) DO UPDATE SET listed = coalesce(listed, excluded.listed), seq = excluded.seq;
    INSERT INTO my_list_moved (profile_id, work_id, seq)
    SELECT m.profile_id, new.work_id, (SELECT q.value FROM profile_seq q WHERE q.profile_id = m.profile_id)
    FROM my_list_titles m WHERE m.kind = new.kind AND m.tmdb = new.value;
    DELETE FROM my_list_titles WHERE kind = new.kind AND tmdb = new.value;
END;
