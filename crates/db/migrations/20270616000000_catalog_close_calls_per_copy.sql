-- Catalog (scanning.md#needs-a-match): a movie's close call is kept per
-- copy, the copies it matched, so one that went into a work matched
-- already is kept too, and the owner's answer reaches only those copies.
-- A show is matched whole: its close call stays on the show.
CREATE TABLE match_close_calls_per_copy (
    -- The close call: what the list and the owner's answers name.
    id                BLOB PRIMARY KEY,
    -- A movie's copy the close call matched, or a show's work.
    copy_id           BLOB UNIQUE REFERENCES copies (id) ON DELETE CASCADE,
    work_id           BLOB UNIQUE REFERENCES works (id) ON DELETE CASCADE,
    decided           INTEGER NOT NULL,
    provider          TEXT NOT NULL,
    settled           TEXT NOT NULL,
    chosen            TEXT NOT NULL,
    runners_up        TEXT NOT NULL DEFAULT '[]',
    asked_title       TEXT,
    asked_year        INTEGER,
    revisit           INTEGER NOT NULL DEFAULT 0 CHECK (revisit IN (0, 1)),
    CHECK ((copy_id IS NULL) != (work_id IS NULL))
) WITHOUT ROWID;

-- A movie's close call is its copies', each by the copy's id, but those
-- the owner placed: theirs is settled.
INSERT INTO match_close_calls_per_copy (id, copy_id, decided, provider, settled, chosen, runners_up, asked_title,
                                        asked_year, revisit)
SELECT p.id, p.id, c.decided, c.provider, c.settled, c.chosen, c.runners_up, c.asked_title, c.asked_year, c.revisit
FROM match_close_calls c JOIN works w ON w.id = c.work_id JOIN copies p ON p.work_id = w.id
WHERE w.kind != 'show' AND p.part_of IS NULL AND p.work_by_owner = 0;

INSERT INTO match_close_calls_per_copy (id, work_id, decided, provider, settled, chosen, runners_up, asked_title,
                                        asked_year, revisit)
SELECT c.work_id, c.work_id, c.decided, c.provider, c.settled, c.chosen, c.runners_up, c.asked_title, c.asked_year,
       c.revisit
FROM match_close_calls c JOIN works w ON w.id = c.work_id
WHERE w.kind = 'show';

DROP TABLE match_close_calls;

ALTER TABLE match_close_calls_per_copy RENAME TO match_close_calls;

CREATE INDEX match_close_calls_by_decided ON match_close_calls (decided, id);

CREATE INDEX match_close_calls_to_revisit ON match_close_calls (copy_id) WHERE revisit = 1;

-- A copy that goes to another work (a scan reading its name or its NFO
-- again, a merge, the owner's choice) leaves the close call that matched it
-- behind: it held only while the copy stayed where it was matched to.
CREATE TRIGGER copies_leave_close_calls AFTER UPDATE OF work_id ON copies
WHEN OLD.work_id != NEW.work_id
BEGIN
    DELETE FROM match_close_calls WHERE copy_id = NEW.id;
END;
