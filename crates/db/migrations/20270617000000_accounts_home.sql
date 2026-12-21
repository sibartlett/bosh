-- Where the path at sign-in decides home or away. NULL leaves it to
-- the address, including for sign-ins before the path was known.
ALTER TABLE sessions ADD COLUMN path_home INTEGER;
ALTER TABLE jellyfin_tokens ADD COLUMN path_home INTEGER;
ALTER TABLE quick_connect_requests ADD COLUMN path_home INTEGER;
