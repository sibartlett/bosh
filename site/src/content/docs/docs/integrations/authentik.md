---
title: Sign in with Authentik
description: Let people use their Authentik account and keep their Bosh profiles and lists.
sidebar:
  order: 5
---

## Before you start

You’ll need the Bosh owner account and an administrator account on a
running Authentik server. Both your browser and the Bosh server must
be able to reach Authentik at its HTTPS address. These steps use
Authentik 2026.11 and a [development build of Bosh](/docs/getting-started/install-bosh/).

Keep password sign-in on. Stay signed in as owner while you test in
a second browser. Bosh uses one OpenID Connect provider at a time.
If you’re replacing one, [check everyone can sign in without it](/docs/managing-your-server/single-sign-on/#before-you-switch-providers)
while it still works.

## Copy the redirect address

Open Bosh at the [HTTPS address](/docs/managing-your-server/https/)
people will use. Go to **Settings → Users → Sign-in**.

- **First provider in Settings.** Choose **Set up single sign-on…**
- **Replacing a provider in Settings.** Changing the issuer unlinks
  existing accounts but keeps the rules for joining and becoming an
  administrator. A group with the same name in Authentik could get
  access immediately. Set **New accounts** to **Nobody**, clear
  **Administrators’ group** and press Enter. Once both changes are
  saved, choose **Change…**
- **Docker Compose.** [Set Bosh’s address](/docs/reference/configuration/#set-boshs-address-with-docker-compose)
  first. Skip the form and add `/api/v1/auth/sso/callback` to that
  HTTPS address. If the environment already sets the provider, you
  can copy **Redirect address** from the Sign-in page.

If you’re using Settings, check **This server’s address**, copy **Redirect
address** and leave the form open. Authentik sends the browser back
to this address after sign-in.

For example, a server at `https://bosh.example.com` uses this address.

```text wrap
https://bosh.example.com/api/v1/auth/sso/callback
```

## Add Bosh in Authentik

1. In the Authentik admin interface, open **Applications → Applications**
   and choose **New Application**. Enter `Bosh` for **Name** and check
   that **Slug** is `bosh`. Choose **Next**.
2. Select **OAuth2/OpenID Provider**, then **Next**. For **Authorization
   Flow**, select `default-provider-authorization-explicit-consent` so
   people can see what they’re sharing.
3. Under **Protocol settings**, keep **Confidential**. Copy **Client ID**
   and **Client Secret** for the Bosh form or your Compose `.env` file.
   Keep the secret private. Under **Grant Types**, leave only
   **Authorization Code** checked. Bosh uses PKCE to tie the code to
   the sign-in it started.
4. Under **Redirect URIs/Origins (RegEx)**, choose **Add entry**.
   Select **Strict** and **Authorization**. Paste the exact
   address from Bosh, including any port.

   ![An Authentik redirect entry with Strict and Authorization selected and the full Bosh callback URL.](../../../../assets/docs/authentik-redirect.webp)

   The path ends in `/callback` with no trailing slash.

5. Choose a **Signing Key**, such as **authentik Self-signed Certificate**.
   Bosh checks the ID token with its public key. This certificate is
   separate from the one your browser trusts for HTTPS.
6. Open **Advanced protocol settings**. Under **Scopes**, keep the default
   `openid` and `profile` mappings selected. Leave **Include claims in
   id_token** on, keep the hashed user ID for **Subject Mode** and use
   the [issuer based on the application slug](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/).
7. Choose **Next**. Under **Configure Bindings**, choose **Bind existing
   policy/group/user**, then **User**. Select the Authentik user you
   want to link to the Bosh owner account. This may be different from
   the administrator setting up the application. Choose **Save Binding**.
   Without a binding, any Authentik user can reach the app.
8. Choose **Next**, review the settings and choose **Create Application**.

## Connect Bosh and test

1. Open the provider’s discovery document in your browser. Replace `auth.example.com` with your Authentik
   host and `bosh` with your application slug.

   ```text wrap
   https://auth.example.com/application/o/bosh/.well-known/openid-configuration
   ```

2. Copy the value of `issuer`, including the final slash. For the
   example above, it looks like this.

   ```text wrap
   https://auth.example.com/application/o/bosh/
   ```

3. Save the provider where you set it up.

   - **Settings.** Enter **Issuer address**, **Client id** and **Client
     secret**. When changing issuers, fill in **New client secret**
     even though the field says it’s optional. Enter `Authentik` for
     **Provider’s name** and choose **Check and save**. If Bosh asks
     to unlink accounts, check everyone has a password before choosing
     **Change it**.
   - **Docker Compose.** In [the `.env` file](/docs/reference/configuration/#with-docker-compose),
     use your full issuer, client ID and secret in place of these
     examples. Run `docker compose up -d` after saving. See
     [single sign-on with Compose](/docs/managing-your-server/single-sign-on/#set-the-provider-with-docker-compose)
     for how to keep the secret in a separate file.

     ```sh wrap
     BOSH_OIDC_ISSUER=https://auth.example.com/application/o/bosh/
     BOSH_OIDC_CLIENT_ID=your-client-id
     BOSH_OIDC_CLIENT_SECRET='your client secret'
     BOSH_OIDC_NAME=Authentik
     ```

4. In a second browser with no Authentik session, open Bosh at the
   HTTPS address you registered. Sign in as owner. In **Settings →
   Users → Sign-in**, check **New accounts** is **Nobody** and
   **Administrators’ group** is empty.
5. Choose **Try a sign-in**. Sign in as the Authentik user you selected
   under **Configure Bindings** and approve the request. Check the name
   and **Groups** when you return to Bosh. The test doesn’t create or
   link an account. A message that a first sign-in would be refused is
   expected for an unlinked user.

## Link an existing account

1. To link the owner account, continue in the browser where you tested
   sign-in. Check that the name Authentik returned is yours.
2. In Bosh, open **Account → Sign-in → Link Authentik…** Confirm it’s
   you and continue to Authentik. Look for **Linked as** when you return.
3. In a private window with no Bosh session, choose **Sign in with
   Authentik** and check that you see your usual profiles and lists.
4. In Authentik, open **Applications → Applications → Bosh → Policy /
   Group / User Bindings**. Choose **Create or bind…**, then **Bind a user**.
   Select the member and choose **Create**. With separate [bindings](https://docs.goauthentik.io/add-secure-apps/applications/manage_apps),
   use **Any** for **Policy engine mode** so people need only one match.
   Have each member link their own account before you allow new accounts.
   Matching names or email addresses won’t link them.

## Let a group join

If you invite everyone individually, keep **Nobody**. To let Authentik
members join on their own, use the `groups` claim, the list of group
names Authentik includes in its [default profile mapping](https://docs.goauthentik.io/add-secure-apps/providers/property-mappings/).

1. In Authentik, open **Directory → Groups** and choose **New Group**.
   Start with an empty group such as `bosh-viewers`. On the group’s
   **Users** tab, choose **Add Existing User** and add only a test user
   who has no Bosh account or individual binding to this application.
2. Open **Applications → Applications → Bosh → Policy / Group / User
   Bindings**. Choose **Create or bind…**, then **Bind a group**.
   Select `bosh-viewers` and choose **Create**. With **Policy engine
   mode** set to **Any**, the group alone lets the test user reach Bosh.
3. In a browser profile signed out of both services, sign in to Bosh
   as owner. From **Settings → Users → Sign-in**, choose **Try a sign-in**
   and sign in to Authentik as the test user. Note the exact name
   under **Groups**.
4. Keep application access limited to existing members and the test user.
   Choosing **People in a group** under **New accounts** immediately
   reuses any saved group name. Choose it, enter the name from **Groups**
   and press Enter. Review library access, age limits and **Lives here**.

   ![People in a group is selected with bosh-viewers in the Group field and Every library selected below.](../../../../assets/docs/authentik-group.webp)

   Here, new members get every library, including ones added later.
   Choose **Only these** to limit them.

5. In a separate browser profile signed out of both services, open Bosh.
   Choose **Sign in with Authentik** as the test user. Check that Bosh
   creates an account with the expected libraries.
6. From your owner session, open the temporary account in **Settings →
   Users**. Choose **Disable…**, then **Disable the account** to sign it
   out everywhere. In Authentik, remove the test user from the group
   and remove any individual binding for that user. Keep the group
   binding and add your members to the group.

Removing someone from the group later won’t remove their account.
Review access in **Settings → Users**.

Leave **Administrators’ group** empty unless you want to grant
administration. Use a separate group for it. Bosh renews those rights
for four hours when Authentik confirms membership. Leaving that group
can take up to four hours to end those rights.

## If sign-in fails

- **No issuer found.** Check that the server can reach the discovery
  document and trusts its HTTPS certificate. Use the per-application
  issuer. The global issuer leaves out the path Bosh needs.
- **Redirect rejected.** Compare the strict entry with **Redirect
  address**, including `https://`, the port and the whole path.
- **The check worked but sign-in fails.** Check the secret, signing key
  and application bindings. Saving alone doesn’t test the secret.
  If groups are missing, check the `profile` mapping and try again with
  a member of the group.
- **Authentik is unavailable.** Use your owner password. If you
  [turned off password sign-in](/docs/managing-your-server/single-sign-on/#turn-off-password-sign-in),
  use **Sign in with the owner’s password** at the home address you
  tested. Even on home Wi-Fi, Bosh won’t offer that button through
  Tailscale Serve. If you can’t test a working home address, leave
  password sign-in on. From an open owner session, turn off
  **Sign in with Authentik** to restore password
  sign-in and keep the links. [Reset a forgotten password](/docs/troubleshooting/sign-in/)
  only if needed. A reset signs you out everywhere and leaves the home
  network requirement in place.
