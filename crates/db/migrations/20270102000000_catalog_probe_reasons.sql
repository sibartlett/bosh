-- The `catalog` part: why a probe failed, as a code the client words
-- (api.md#languages), beside `probe_error`, which keeps what was said
-- (FFprobe's own words, or the server's in English, for logs and tools):
-- `ffprobe` (FFprobe rejected the file: `probe_error` is what it said),
-- `probe_too_long` (its probe is more than the catalog keeps),
-- `answer_unreadable` (the transcoder's answer wasn't a probe) or
-- `transcoder_refused` (it wouldn't read the file). NULL with
-- `probe_error` set for a failure from before codes: shown by its words.
ALTER TABLE files ADD COLUMN probe_error_code TEXT;

-- Those from before whose words were the server's own get their code. A
-- transcoder's refusal from before can't be told from FFprobe's words, so
-- it stays without one until the file is probed again.
UPDATE files SET probe_error_code = 'probe_too_long'
    WHERE probe_error = 'its probe is longer than 64 KiB';
UPDATE files SET probe_error_code = 'answer_unreadable'
    WHERE probe_error LIKE 'the transcoder''s answer can''t be read: %';
