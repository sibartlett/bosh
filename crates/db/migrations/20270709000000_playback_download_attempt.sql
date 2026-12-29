-- A device can keep chunks across the move from converting to ready.
-- Older complete files use their file id as the attempt.
ALTER TABLE download_files ADD COLUMN attempt BLOB;

-- A connection's requesting app, separate from a collection destination.
-- A NULL device_id alone can also belong to an older device download.
ALTER TABLE downloads ADD COLUMN reader_device BLOB CHECK (reader_device IS NULL OR device_id IS NULL);
