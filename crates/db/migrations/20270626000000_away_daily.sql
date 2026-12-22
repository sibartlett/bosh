-- The last name check and the first occasions the owner was asked about watching away.
ALTER TABLE away_address ADD COLUMN daily TEXT;
ALTER TABLE away_address ADD COLUMN prompts INTEGER NOT NULL DEFAULT 0;
