-- Private to the main profile. Every new pending address replaces its link.
CREATE TABLE account_email (
    account_id BLOB PRIMARY KEY NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    verified TEXT,
    pending TEXT,
    digest BLOB,
    expires INTEGER,
    failed INTEGER NOT NULL DEFAULT 0
);

-- Only a fresh provider trip for Email grants one edit. Administration
-- and profile switching never grant or extend it.
ALTER TABLE sessions ADD COLUMN email_until INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN email_second INTEGER NOT NULL DEFAULT 0;
