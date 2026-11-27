-- The `accounts` part: a profile's appearance (accounts.md#appearance), its
-- own and set only by itself. The theme (bosh, tide, plum, cocoa, slate),
-- the font set (bosh, plain, clear, marquee) and the text size (standard,
-- larger), by name: the lists are the server's, fixed for a version. A name
-- this version doesn't know (written by a newer one) reads as the first.
-- Light or dark is each screen's, never kept here.
ALTER TABLE profiles ADD COLUMN theme TEXT NOT NULL DEFAULT 'bosh';
ALTER TABLE profiles ADD COLUMN fonts TEXT NOT NULL DEFAULT 'bosh';
ALTER TABLE profiles ADD COLUMN text_size TEXT NOT NULL DEFAULT 'standard';
