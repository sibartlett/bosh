-- Each profile's watch state of each show, kept so browsing and sorting a
-- library of shows by what's watched doesn't count every episode
-- (catalog.md#a-shows-watch-state).
--
-- A row is what `catalog::watch_state`'s query works out for the profile
-- as the access it was worked out for sees the show (its libraries and
-- rules, as bound to queries), on the day `worked_out_on`. Readers use a
-- row only for that same access, on a day from `worked_out_on` up to the
-- day before `fresh_until` (when an episode with a copy here airs, which
-- changes the counts with no write); otherwise, or with no row, they work
-- the show out again in the same query. The triggers below remove a row
-- whenever something it was worked out from changes, so a row a reader
-- uses is always the answer it would work out; the `background.watch_states`
-- job fills the rows again (catalog.md#a-shows-watch-state). There's no
-- row for anyone until it first runs, a minute after start: until then
-- every show is worked out as it's read, as before.
CREATE TABLE show_watch (
    profile_id        BLOB NOT NULL,
    show_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    -- The access it was worked out for: NULL for every library, NULL for
    -- no rules.
    libraries         TEXT,
    rules             TEXT,
    -- The episodes of the show's run (its own, or its specials when it has
    -- none of its own here), and of them those watched; each of a double
    -- episode's two counts.
    episodes          INTEGER NOT NULL,
    episodes_watched  INTEGER NOT NULL,
    -- The run's episodes with a file of their own (a double episode's
    -- second is in its first's), and of them those watched.
    files             INTEGER NOT NULL,
    files_watched     INTEGER NOT NULL,
    -- Seasons with an episode counted, specials too.
    seasons           INTEGER NOT NULL,
    -- Of the run's files: times watched, added up.
    times_watched     INTEGER NOT NULL,
    -- Of the run's episodes: the last watched, the last place kept.
    last_watched      INTEGER,
    last_played       INTEGER,
    -- YYYY-MM-DD, as episodes' air dates are.
    worked_out_on     TEXT NOT NULL,
    fresh_until       TEXT,
    PRIMARY KEY (profile_id, show_id)
) WITHOUT ROWID;
CREATE INDEX show_watch_by_show ON show_watch (show_id);

-- The profile's own data on an episode: its row for the episode's show.
CREATE TRIGGER show_watch_state_added AFTER INSERT ON work_states
WHEN new.watched <> 0 OR new.times_watched <> 0 OR new.last_watched IS NOT NULL
BEGIN
    DELETE FROM show_watch WHERE profile_id = new.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = new.work_id);
END;

CREATE TRIGGER show_watch_state_changed AFTER UPDATE ON work_states
WHEN old.watched IS NOT new.watched OR old.times_watched IS NOT new.times_watched
  OR old.last_watched IS NOT new.last_watched OR old.profile_id IS NOT new.profile_id
  OR old.work_id IS NOT new.work_id
BEGIN
    DELETE FROM show_watch WHERE profile_id = old.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = old.work_id);
    DELETE FROM show_watch WHERE profile_id = new.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = new.work_id);
END;

CREATE TRIGGER show_watch_state_removed AFTER DELETE ON work_states
WHEN old.watched <> 0 OR old.times_watched <> 0 OR old.last_watched IS NOT NULL
BEGIN
    DELETE FROM show_watch WHERE profile_id = old.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = old.work_id);
END;

CREATE TRIGGER show_watch_progress_added AFTER INSERT ON progress
BEGIN
    DELETE FROM show_watch WHERE profile_id = new.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = new.work_id);
END;

CREATE TRIGGER show_watch_progress_changed AFTER UPDATE ON progress
WHEN old.updated IS NOT new.updated OR old.profile_id IS NOT new.profile_id OR old.work_id IS NOT new.work_id
BEGIN
    DELETE FROM show_watch WHERE profile_id = old.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = old.work_id);
    DELETE FROM show_watch WHERE profile_id = new.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = new.work_id);
END;

CREATE TRIGGER show_watch_progress_removed AFTER DELETE ON progress
BEGIN
    DELETE FROM show_watch WHERE profile_id = old.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = old.work_id);
END;

-- The show's episodes and seasons: moved to another show or season,
-- renumbered (a season's number makes it the show's own or its specials),
-- dated, rated, or gone. Every profile's row for the show, and for the one
-- it came from.
CREATE TRIGGER show_watch_work_changed AFTER UPDATE ON works
WHEN old.root_id IS NOT new.root_id OR old.parent_id IS NOT new.parent_id OR old.kind IS NOT new.kind
  OR old.date IS NOT new.date OR old."index" IS NOT new."index" OR old.min_age IS NOT new.min_age
BEGIN
    DELETE FROM show_watch WHERE show_id IN (old.root_id, new.root_id);
END;

CREATE TRIGGER show_watch_work_removed AFTER DELETE ON works
BEGIN
    DELETE FROM show_watch WHERE show_id = old.root_id;
END;

-- An episode's copies in a library: added, gone, or moved (a library
-- removed takes its rows with it, which fires this too).
CREATE TRIGGER show_watch_library_work_added AFTER INSERT ON library_works
WHEN new.kind = 'episode'
BEGIN
    DELETE FROM show_watch WHERE show_id = new.root_id;
END;

CREATE TRIGGER show_watch_library_work_changed AFTER UPDATE ON library_works
WHEN (old.kind = 'episode' OR new.kind = 'episode')
 AND ((old.copies > 0) IS NOT (new.copies > 0) OR old.root_id IS NOT new.root_id OR old.work_id IS NOT new.work_id
      OR old.library_id IS NOT new.library_id OR old.kind IS NOT new.kind)
BEGIN
    DELETE FROM show_watch WHERE show_id IN (old.root_id, new.root_id);
END;

CREATE TRIGGER show_watch_library_work_removed AFTER DELETE ON library_works
WHEN old.kind = 'episode'
BEGIN
    DELETE FROM show_watch WHERE show_id = old.root_id;
END;

-- An episode's copies themselves: whether it has a file of its own.
CREATE TRIGGER show_watch_copy_added AFTER INSERT ON copies
BEGIN
    DELETE FROM show_watch WHERE show_id = (SELECT root_id FROM works WHERE id = new.work_id);
END;

CREATE TRIGGER show_watch_copy_changed AFTER UPDATE ON copies
WHEN old.work_id IS NOT new.work_id OR (old.part_of IS NULL) IS NOT (new.part_of IS NULL)
BEGIN
    DELETE FROM show_watch WHERE show_id IN (SELECT root_id FROM works WHERE id IN (old.work_id, new.work_id));
END;

CREATE TRIGGER show_watch_copy_removed AFTER DELETE ON copies
BEGIN
    DELETE FROM show_watch WHERE show_id = (SELECT root_id FROM works WHERE id = old.work_id);
END;

-- Labels, which limits hide or show works by: on the show, a season or an
-- episode.
CREATE TRIGGER show_watch_label_added AFTER INSERT ON work_tags
WHEN new.kind = 'label'
BEGIN
    DELETE FROM show_watch WHERE show_id = (SELECT root_id FROM works WHERE id = new.work_id);
END;

CREATE TRIGGER show_watch_label_changed AFTER UPDATE ON work_tags
WHEN (old.kind = 'label' OR new.kind = 'label')
 AND (old.value IS NOT new.value OR old.kind IS NOT new.kind OR old.work_id IS NOT new.work_id)
BEGIN
    DELETE FROM show_watch WHERE show_id IN (SELECT root_id FROM works WHERE id IN (old.work_id, new.work_id));
END;

CREATE TRIGGER show_watch_label_removed AFTER DELETE ON work_tags
WHEN old.kind = 'label'
BEGIN
    DELETE FROM show_watch WHERE show_id = (SELECT root_id FROM works WHERE id = old.work_id);
END;

-- A profile's rows go with it, as its other data does.
CREATE TRIGGER show_watch_profile_removed AFTER DELETE ON profiles
BEGIN
    DELETE FROM show_watch WHERE profile_id = old.id;
END;
