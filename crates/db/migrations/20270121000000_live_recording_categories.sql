-- The `live` part, recordings (live.md#recordings): each recording keeps
-- its program's categories from the guide, as JSON, so what it became can
-- still be found by kind (news, kids, sports) once the guide moves on.
-- Those scheduled take theirs at the schedule's next working out; those
-- that ended before this step have none.
ALTER TABLE live_recordings ADD COLUMN categories TEXT NOT NULL DEFAULT '[]';
