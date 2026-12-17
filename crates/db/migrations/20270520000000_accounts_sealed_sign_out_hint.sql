-- A session's sign-out hint (OpenID Connect's ID token) is sealed with a
-- key from secret.key (ops.md#keys), bound to the session, and kept only
-- while its provider signs out there too. Hints kept in the clear (by
-- servers built from main before this; none was released) are dropped:
-- those sessions sign out at the provider without one. Their bytes can
-- stay in the file's free pages until SQLite reuses them or a VACUUM.
ALTER TABLE sessions DROP COLUMN sign_out_hint;
ALTER TABLE sessions ADD COLUMN sign_out_hint_nonce BLOB;
ALTER TABLE sessions ADD COLUMN sign_out_hint_sealed BLOB;

-- A session whose link goes (unlinked, its provider removed, its issuer
-- changed) can't sign out there: its hint goes with the link.
CREATE TRIGGER sessions_hint_goes_with_the_link
AFTER UPDATE OF link_id ON sessions
WHEN NEW.link_id IS NULL AND NEW.sign_out_hint_sealed IS NOT NULL
BEGIN
    UPDATE sessions SET sign_out_hint_nonce = NULL, sign_out_hint_sealed = NULL WHERE id = NEW.id;
END;
