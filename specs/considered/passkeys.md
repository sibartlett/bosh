# Passkeys

Status: **under consideration** ([PLAN.md](../../PLAN.md#under-consideration)).
Not committed; kept as a design so the decision to take it on starts from
something. Part of signing in ([accounts.md](../accounts.md#passkeys)).

The likely library, webauthn-rs, is MPL-2.0, a copyleft license on its own
files, so the copyleft rule
([overview.md](../overview.md#rules-for-every-part)) means either an
exception for it in `deny.toml`, decided when it's taken on, or another
library.

The web client signs in with passkeys (WebAuthn) as well as passwords:

- A person adds a passkey in their account (with their password, and a code
  where two-step is on); up to 10, each named ("MacBook", "iPhone"), listed
  with when it was added and last used, and removable.
- **Signing in with a passkey** takes no password and no code: the passkey
  is something the person has, unlocked by something they are or know, so
  it counts as both steps. It signs in the account, then the profile picker
  shows.
- A passkey also serves as the **second step** after a password, in place
  of an authenticator code, and meets two-step sign-in when it is required
  of everyone.
- The server stores each passkey's public key and counter, never anything
  that could sign in by itself.
- **Passkeys need a name and HTTPS**: browsers allow them only on a secure
  page at a domain name (not an IP address), and a passkey works only on the
  name it was made on. The web client offers passkeys when it is opened that
  way, and says why when it isn't ("Open the server at its HTTPS address to
  use passkeys"). An administrator sets which name passkeys belong to,
  when the server has more than one.
- The password stays, for Jellyfin's apps and for when no passkey is at
  hand; an account can't be passkey-only.
