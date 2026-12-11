-- A blob found missing or damaged clears the composed covers made of it
-- (catalog.md#artwork), and an old cover's picture is kept while another
-- names it: both look covers up by their picture.
CREATE INDEX composed_covers_blob ON composed_covers (blob) WHERE blob IS NOT NULL;
