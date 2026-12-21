-- Kept with the title until the report is made. A section may be read
-- again after some of its dates and markers have already been written.
ALTER TABLE moving_in_titles ADD COLUMN date_moved INTEGER NOT NULL DEFAULT 0;
ALTER TABLE moving_in_titles ADD COLUMN markers_written INTEGER NOT NULL DEFAULT 0;
