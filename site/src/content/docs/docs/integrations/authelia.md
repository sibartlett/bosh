---
title: Sign in with Authelia
description: Keep your Bosh profiles and lists when you sign in with Authelia.
sidebar:
  order: 5.5
---

## Before you start

You’ll need the owner account on a [development build of Bosh](/docs/getting-started/install-bosh/)
and access to Authelia’s configuration. These steps use Authelia
4.39.28 with its [OpenID Connect provider](https://www.authelia.com/configuration/identity-providers/openid-connect/provider/)
already running, including a signing key. Both Bosh and your browser
must trust its HTTPS certificate and be able to reach it.

Keep password sign-in on and stay signed in as owner. Bosh uses one
OpenID Connect provider at a time. If you’re switching, [check everyone’s
password access](/docs/managing-your-server/single-sign-on/#before-you-switch-providers)
while the old provider still works. Changing the issuer in Settings
unlinks accounts but keeps the group rules. Before switching in
Settings, open **Settings → Users →
Sign-in**. Set **New accounts** to **Nobody**, clear **Administrators’
group** and press Enter. Wait for both changes to save.

## Copy the redirect address

If you use [Docker Compose for single sign-on](/docs/managing-your-server/single-sign-on/#set-the-provider-with-docker-compose),
add `/api/v1/auth/sso/callback` to Bosh’s configured HTTPS address.
Use that address under `redirect_uris` in the next section.

If you use Settings, copy the address from Bosh.

1. Open Bosh at the [HTTPS address](/docs/managing-your-server/https/)
   everyone will use. Go to **Settings → Users → Sign-in** and choose
   **Set up single sign-on…** or **Change…**.
2. Check **This server’s address**. Copy **Redirect address** and leave
   the form open. Authelia will send the browser back here after sign-in.

## Register Bosh in Authelia

1. In Authelia’s user directory, create a group called
   `bosh-viewers`. Add only your own Authelia account for now. Make
   sure you’ve enrolled a second factor, such as an authenticator app.
2. In a private terminal, use Authelia to [generate a client secret](https://www.authelia.com/integration/openid-connect/frequently-asked-questions/).

   ```sh wrap
   authelia crypto hash generate pbkdf2 --variant sha512 --random --random.charset rfc3986
   ```

   Keep **Random Password** for Bosh. Copy **Digest**, including the
   leading `$`, for Authelia. Keep both values private.

3. In Authelia’s `configuration.yml`, merge these entries into
   `identity_providers.oidc`. Keep your signing keys, other policies and
   [clients](https://www.authelia.com/configuration/identity-providers/openid-connect/clients/).
   Replace the digest placeholder and the redirect address. Match the
   port and path exactly, with no slash after `callback`.

   ```yaml wrap
   identity_providers:
     oidc:
       authorization_policies:
         bosh_members:
           default_policy: 'deny'
           rules:
             - policy: 'two_factor'
               subject: 'group:bosh-viewers'
       clients:
         - client_id: 'bosh'
           client_name: 'Bosh'
           client_secret: 'paste the digest here'
           public: false
           authorization_policy: 'bosh_members'
           consent_mode: 'explicit'
           require_pkce: true
           pkce_challenge_method: 'S256'
           redirect_uris:
             - 'https://bosh.example.com/api/v1/auth/sso/callback'
           scopes: ['openid', 'profile', 'groups']
           response_types: ['code']
           grant_types: ['authorization_code']
           token_endpoint_auth_method: 'client_secret_basic'
   ```

4. Run `authelia config validate --config configuration.yml` with the
   same files and environment Authelia uses. Fix any errors before
   restarting Authelia. To sign in through Authelia, each person must
   belong to `bosh-viewers` and use a second factor. PKCE ties the code
   to the browser sign-in Bosh started.

## Connect Bosh and test

1. Open `https://auth.example.com/.well-known/openid-configuration`
   with your Authelia host name. Copy the value of `issuer`, such as
   `https://auth.example.com`.
2. In the Bosh form, enter that value for **Issuer address**, `bosh` for
   **Client id**, the **Random Password** for **Client secret** and
   `Authelia` for **Provider’s name**. When switching, fill in **New
   client secret** even if it says optional. Choose **Check and save**.
   Confirm **Change it** only when everyone can sign in without the old
   provider.

   **Using Compose instead?** Put the same values in the
   [provider variables](/docs/managing-your-server/single-sign-on/#set-the-provider-with-docker-compose)
   and run `docker compose up -d`.
3. In another browser with no Authelia session, open Bosh at **This
   server’s address**, for example `https://bosh.example.com`. With
   Compose, use Bosh’s configured HTTPS address. Leave off
   `/api/v1/auth/sso/callback` in both cases. Sign in as owner.
   If you’ve used this issuer before, Compose can restore its settings
   and account links. In **Settings → Users → Sign-in**, check that
   **New accounts** is **Nobody** and **Administrators’ group** is
   empty. Then turn on **Sign in with Authelia** if it’s off.
4. Choose **Try a sign-in**. Sign in to Authelia, complete the second
   step and approve the request. Back in Bosh, check your name and look
   for `bosh-viewers` under **Groups**. The test leaves accounts
   unchanged. A warning that a first sign-in would be refused is
   expected before you link your account.

## Link existing accounts

Start with your owner account in the browser you used for the test.
Matching email addresses won’t link accounts.

1. From your main profile, open **Account → Sign-in**. If **Linked as**
   already shows your Authelia name, skip to step 3. If it shows
   someone else’s name, stop and check the account and profile.
2. If there’s no link yet, choose **Link Authelia…**. Confirm it’s you
   and continue with your own Authelia account. Back in Bosh, check
   that **Linked as** shows your Authelia name.
3. In a fresh browser session, open the same Bosh HTTPS address and
   choose **Sign in with Authelia**. Check that you see your usual
   profiles and lists.

Once you’ve checked your own account, add existing members to
`bosh-viewers`. Check that each has a second factor in Authelia.
Ask each person to start in a browser where nobody is signed in to
Bosh or Authelia. On a shared device, use a separate browser profile
so Authelia can’t reuse someone else’s sign-in. Have each person sign
in to their existing Bosh account at the same HTTPS address and follow
steps 1 to 3 with their own Authelia account.

## Let a group join

As owner, return to **Settings → Users → Sign-in**. The Authelia policy
controls who can sign in through Authelia. **New accounts** controls
who can create a Bosh account that way. Keep **Nobody** if you invite
everyone individually.

1. Keep the group limited to linked members while you set the rule.
   Under **New accounts**, choosing **People in a group** immediately
   reuses any previous group name. Enter `bosh-viewers` exactly as
   shown in the test and press Enter.
2. Check library access, age limits and **Lives here**. Add one new
   member in Authelia. Have them sign in and check their libraries
   before adding others.

Removing someone from the group leaves their Bosh account and other
ways to sign in intact. Review their account in **Settings → Users**.

Leave **Administrators’ group** empty unless you want to grant extra
rights. Use a separate group such as `bosh-admins`. Its members also
need `bosh-viewers` to pass the Authelia policy. Bosh renews those
rights for four hours when it confirms membership. They can last up to
four hours after someone leaves the administrators’ group.

## Keep a way back in

If Authelia is down, use your Bosh owner password. Leave password
sign-in on unless you can reach Bosh from another device at home
and Bosh sees that device’s home network address. Tailscale Serve
won’t work for this.

If you [turn off password sign-in](/docs/managing-your-server/single-sign-on/#turn-off-password-sign-in),
keep your owner session open. Immediately try **Sign in with the
owner’s password** in a private window on that second device.
If it fails or the button is missing, turn password sign-in back on
from the open session. Otherwise, keep that home address for recovery.

## If sign-in fails

- **Redirect rejected or no issuer found.** Check the exact callback
  address and that Bosh can reach the discovery document over HTTPS.
- **Saving worked but the test fails.** Check the secret in Bosh and
  its matching digest in Authelia. Check group membership and second
  factor enrollment. If **Groups** is empty, check the `groups` scope.
  Bosh can read groups from Authelia’s UserInfo endpoint when the
  ID token leaves them out.
