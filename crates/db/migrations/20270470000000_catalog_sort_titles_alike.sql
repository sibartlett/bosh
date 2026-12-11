-- The `catalog` part, names alike (catalog.md#names-alike): a sort title
-- holds Turkish's dotted İ and dotless ı as an i.
--
-- Before, Rust's to_lowercase made İ an i followed by a combining dot
-- above (U+0307), which sorted after every other i, and kept ı. Only rows
-- holding either are written again; the triggers on works mark them for
-- search and ranking as any change of sort title does.
UPDATE works
SET sort_title = replace(replace(sort_title, 'i' || char(775), 'i'), 'ı', 'i')
WHERE instr(sort_title, 'i' || char(775)) > 0 OR instr(sort_title, 'ı') > 0;

UPDATE collections
SET sort_title = replace(replace(sort_title, 'i' || char(775), 'i'), 'ı', 'i')
WHERE instr(sort_title, 'i' || char(775)) > 0 OR instr(sort_title, 'ı') > 0;
