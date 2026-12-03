-- The `catalog` part, edits (catalog.md#where-values-come-from): a sort
-- title the owner set sorts in lower case, as those made from titles do,
-- and is kept as typed in `details` to show.
--
-- Before, it was stored as typed, so one typed with capitals sorted before
-- every made one. SQLite's lower() changes only ASCII letters; a sort title
-- with other capitals sorts as it did until the owner saves it again.
UPDATE works
SET details = json_set(details, '$.sort_title_typed', sort_title),
    sort_title = lower(trim(sort_title))
WHERE json_valid(field_sources) AND json_valid(details)
  AND json_extract(field_sources, '$.sort_title') = 'owner';
