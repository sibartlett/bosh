-- The `catalog` part: whether a library's language and country follow the
-- server's (catalog_defaults), taking the server's new one when it changes,
-- or were set for it, and stay (catalog.md#libraries). A library whose own
-- was the server's followed it before this step, so it goes on following.
ALTER TABLE libraries ADD COLUMN language_follows INTEGER NOT NULL DEFAULT 0 CHECK (language_follows IN (0, 1));
ALTER TABLE libraries ADD COLUMN country_follows INTEGER NOT NULL DEFAULT 0 CHECK (country_follows IN (0, 1));
UPDATE libraries SET
    language_follows = language = (SELECT language FROM catalog_defaults WHERE id = 1),
    country_follows = country = (SELECT country FROM catalog_defaults WHERE id = 1);
