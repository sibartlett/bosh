-- Jellyfin can set a count, a date and a position independently, down to
-- 100 ns. A non-null item_play_count distinguishes an explicit absent date
-- from a native play whose date comes from its mark or resume point.
ALTER TABLE work_states ADD COLUMN item_play_count INTEGER;
ALTER TABLE work_states ADD COLUMN item_date_ticks INTEGER;
ALTER TABLE work_states ADD COLUMN item_position_ticks INTEGER;
-- Fractional and zero ratings, and favorites outside My List.
ALTER TABLE work_states ADD COLUMN item_rating REAL;
ALTER TABLE work_states ADD COLUMN item_favorite INTEGER NOT NULL DEFAULT 0;

-- Native changes supersede just the corresponding imported values. Item
-- writes set their exact values last, in the same transaction.
CREATE TRIGGER item_mark AFTER UPDATE OF watched, times_watched, last_watched ON work_states
WHEN OLD.item_play_count IS NOT NULL AND (OLD.watched <> NEW.watched
  OR OLD.times_watched <> NEW.times_watched OR OLD.last_watched IS NOT NEW.last_watched)
BEGIN
    UPDATE work_states SET item_play_count = NULL, item_date_ticks = NULL, item_position_ticks = NULL
    WHERE profile_id = NEW.profile_id AND work_id = NEW.work_id;
END;

CREATE TRIGGER item_rating AFTER UPDATE OF rating ON work_states
WHEN OLD.item_rating IS NOT NULL AND OLD.rating IS NOT NEW.rating
BEGIN
    UPDATE work_states SET item_rating = NULL WHERE profile_id = NEW.profile_id AND work_id = NEW.work_id;
END;

CREATE TRIGGER item_progress_insert AFTER INSERT ON progress
BEGIN
    UPDATE work_states SET item_play_count = NULL, item_date_ticks = NULL, item_position_ticks = NULL
    WHERE profile_id = NEW.profile_id AND work_id = NEW.work_id AND item_play_count IS NOT NULL;
END;

CREATE TRIGGER item_progress_update AFTER UPDATE OF position, updated ON progress
BEGIN
    UPDATE work_states SET item_play_count = NULL, item_date_ticks = NULL, item_position_ticks = NULL
    WHERE profile_id = NEW.profile_id AND work_id = NEW.work_id AND item_play_count IS NOT NULL;
END;

CREATE TRIGGER item_progress_delete AFTER DELETE ON progress
BEGIN
    UPDATE work_states SET item_play_count = NULL, item_date_ticks = NULL, item_position_ticks = NULL
    WHERE profile_id = OLD.profile_id AND work_id = OLD.work_id AND item_play_count IS NOT NULL;
END;
