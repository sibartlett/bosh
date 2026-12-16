-- A session's sign-out hint (OpenID Connect's ID token) is sealed with a
-- key from secret.key (ops.md#keys), bound to the session, and kept only
-- while its provider signs out there too. Hints kept in the clear are
-- dropped, overwritten as they go: those sessions sign out at the
-- provider without one.
PRAGMA secure_delete = ON;
UPDATE sessions SET sign_out_hint = NULL WHERE sign_out_hint IS NOT NULL;
ALTER TABLE sessions DROP COLUMN sign_out_hint;
PRAGMA secure_delete = OFF;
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
