-- The `live` part, recordings (live.md#recordings): recordings that ended
-- before they kept their program's categories take them from the guide,
-- where it still has the program (on their channel, at their program's
-- start, under the same title). Every recording with none is looked for,
-- so one whose program had none then takes what the guide marks the same
-- program as now. Those the guide has moved on from keep none: what their
-- programs were marked as isn't known any more.
UPDATE live_recordings SET categories = (
    SELECT p.categories
    FROM live_channels c JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
    WHERE c.id = live_recordings.channel_id AND p.start = live_recordings.program_start
      AND p.title = live_recordings.title AND p.categories != '[]'
    ORDER BY p.guide
    LIMIT 1
)
WHERE categories = '[]' AND EXISTS (
    SELECT 1
    FROM live_channels c JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
    WHERE c.id = live_recordings.channel_id AND p.start = live_recordings.program_start
      AND p.title = live_recordings.title AND p.categories != '[]'
);
