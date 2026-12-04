-- A program's picture: no guide's is kept since #273, and nothing reads it
-- (a program matched to a work shows the work's artwork).
ALTER TABLE live_programs DROP COLUMN image;
