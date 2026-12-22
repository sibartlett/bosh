-- Anyone who can reach sign-in can see the picture. Require an explicit choice.
ALTER TABLE server_name ADD COLUMN sign_in_art INTEGER NOT NULL DEFAULT 0 CHECK (sign_in_art IN (0, 1));
