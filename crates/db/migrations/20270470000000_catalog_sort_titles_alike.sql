-- The `catalog` part, names alike (catalog.md#names-alike): a sort title
-- holds Turkish's dotted İ and dotless ı as an i.
--
-- Before, Rust's to_lowercase made İ an i followed by a combining dot
-- above (U+0307), which sorted after every other i, and kept ı; SQLite's
-- lower() kept İ itself (an owner's sort title, 20270148). Only the rows
-- whose key changes are written, each with the next change counter, so
-- clients syncing changes read the new key; the triggers on works mark
-- them for search and ranking as any change of sort title does. An i with
-- a dot above typed as such (rare outside Lithuanian) is folded too.
UPDATE catalog_seq SET value = value + 1 WHERE id = 1;

UPDATE works
SET sort_title = replace(replace(replace(sort_title, 'i' || char(775), 'i'), 'ı', 'i'), 'İ', 'i'),
    seq = (SELECT value FROM catalog_seq WHERE id = 1)
WHERE sort_title <> replace(replace(replace(sort_title, 'i' || char(775), 'i'), 'ı', 'i'), 'İ', 'i');

UPDATE collections
SET sort_title = replace(replace(replace(sort_title, 'i' || char(775), 'i'), 'ı', 'i'), 'İ', 'i'),
    seq = (SELECT value FROM catalog_seq WHERE id = 1)
WHERE sort_title <> replace(replace(replace(sort_title, 'i' || char(775), 'i'), 'ı', 'i'), 'İ', 'i');
