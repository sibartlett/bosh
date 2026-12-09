-- The `catalog` part: a probe failure recorded before failures had codes
-- (20270102000000) whose words could have been the transcoder's refusal as
-- well as FFprobe's kept no code. It is forgotten, as Try again forgets
-- one, so the next pass of its location probes the file again and records
-- what it comes to with its code (scanning.md#errors).
UPDATE files SET probe_version = NULL, probe_error = NULL
    WHERE probe_error IS NOT NULL AND probe_error_code IS NULL;
