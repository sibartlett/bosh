ALTER TABLE invitations ADD COLUMN recipient TEXT;
ALTER TABLE invitations ADD COLUMN prefill_hash BLOB;
ALTER TABLE invitations ADD COLUMN delivery TEXT CHECK (delivery IN ('failed','limited','unknown','sent'));

-- A number for unlabeled invitations. Unlike rowid it survives VACUUM.
ALTER TABLE invitations ADD COLUMN number INTEGER;
UPDATE invitations SET number = rowid;
CREATE UNIQUE INDEX invitation_number ON invitations(number);

CREATE INDEX invitation_recipient_expiry ON invitations(expires) WHERE recipient IS NOT NULL;
