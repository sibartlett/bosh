-- How many times a profile's watched mark on a work has changed
-- (catalog.md#peoples-data): Undo carries it, so an Undo is refused once
-- the mark has changed since, even back to what it was. Counted here, so
-- every path that changes the mark (a mark by hand, a play that finishes
-- it, either API) counts.
ALTER TABLE work_states ADD COLUMN mark_changes INTEGER NOT NULL DEFAULT 0;

CREATE TRIGGER work_states_mark_changed AFTER UPDATE OF watched, times_watched, last_watched ON work_states
WHEN old.watched IS NOT new.watched OR old.times_watched IS NOT new.times_watched
    OR old.last_watched IS NOT new.last_watched
BEGIN
    UPDATE work_states SET mark_changes = old.mark_changes + 1
    WHERE profile_id = new.profile_id AND work_id = new.work_id;
END;
