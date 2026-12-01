-- The `catalog` part: collections without categories
-- (catalog.md#collections-and-playlists). A library's collections are one
-- list; pinning one to a row is how it's highlighted. Nothing of the
-- categories is kept.
DROP INDEX collections_by_category;
ALTER TABLE collections DROP COLUMN category_id;
DROP TABLE collection_categories;

-- When a collection last changed: its title, summary, rule, order or
-- works. Those there already count from when they were made.
ALTER TABLE collections ADD COLUMN updated INTEGER NOT NULL DEFAULT 0;
UPDATE collections SET updated = created;
