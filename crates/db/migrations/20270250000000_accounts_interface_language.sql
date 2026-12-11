-- The `accounts` part: the language a profile reads Bosh in when Bosh
-- has no translation for its own (web.md#languages). NULL: none chosen,
-- so the browser's, then English. Bosh's own language comes first
-- whenever it has a translation for it; this is only the fallback.
ALTER TABLE profiles ADD COLUMN interface_language TEXT;
