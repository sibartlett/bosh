-- What a converted download was asked with, for Try again to ask the same
-- (playback.md#converted-downloads). The columns beside these say what it was
-- made of, which can be less: the usual tracks, a smaller size, a copy the
-- server chose. A download from before this has none of them kept, so
-- `ask_size`, which every ask names, is null.
ALTER TABLE downloads ADD COLUMN ask_size TEXT;
-- The copy, where one was named; null where the server chose.
ALTER TABLE downloads ADD COLUMN ask_copy BLOB;
-- The audio's language; null for the profile's usual.
ALTER TABLE downloads ADD COLUMN ask_audio TEXT;
-- The subtitles' languages, a JSON array, empty for none; null for the usual.
ALTER TABLE downloads ADD COLUMN ask_subtitles TEXT;
