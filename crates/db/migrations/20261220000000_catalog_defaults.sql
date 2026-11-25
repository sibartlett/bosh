-- The `catalog` part: the server's language and country
-- (web.md#administration, Settings → Server), which a library takes when
-- it's added without its own. A library whose language or country is the
-- server's follows it when the server's changes (catalog.md#languages).
-- One row.
CREATE TABLE catalog_defaults (
    id       INTEGER PRIMARY KEY CHECK (id = 1),
    -- BCP 47 language and ISO 3166 country, as libraries' are.
    language TEXT NOT NULL,
    country  TEXT NOT NULL
);
INSERT INTO catalog_defaults (id, language, country) VALUES (1, 'en', 'US');
