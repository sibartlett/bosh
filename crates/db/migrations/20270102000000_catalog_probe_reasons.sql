-- The `catalog` part: why a probe failed, as a code the client words
-- (api.md#languages), beside `probe_error`, which keeps what was said
-- (FFprobe's own words, or the server's in English, for logs and tools):
-- `ffprobe` (FFprobe rejected the file: `probe_error` is what it said),
-- `probe_too_long` (its probe is more than the catalog keeps) or
-- `answer_unreadable` (the transcoder's answer wasn't a probe). NULL with
-- `probe_error` set for a failure from before codes: shown by its words.
ALTER TABLE files ADD COLUMN probe_error_code TEXT;
