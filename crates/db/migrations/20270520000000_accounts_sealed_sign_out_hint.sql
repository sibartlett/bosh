-- A session's sign-out hint (OpenID Connect's ID token) is sealed with a
-- key from secret.key (ops.md#keys), bound to the session, and kept only
-- while its provider signs out there too. Hints kept in the clear are
-- dropped: those sessions sign out at the provider without one.
ALTER TABLE sessions DROP COLUMN sign_out_hint;
ALTER TABLE sessions ADD COLUMN sign_out_hint_nonce BLOB;
ALTER TABLE sessions ADD COLUMN sign_out_hint_sealed BLOB;
