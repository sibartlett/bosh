---
title: Sign in with Authentik
description: Let people use their Authentik account and keep their Bosh profiles and lists.
sidebar:
  order: 3
---

## Before you start

You’ll need the Bosh owner account and an administrator account on a
running Authentik server. Both your browser and the Bosh server must
be able to reach Authentik at its HTTPS address. These steps use
Authentik 2026.11 and a [development build of Bosh](/docs/getting-started/install-bosh/).

Keep password sign-in on. Stay signed in as owner while you test in
a second browser. Bosh uses one OpenID Connect provider at a time.
Changing the issuer in Settings unlinks existing accounts. If you’re
replacing a provider, give everyone who relies on it a password first.

## Copy the redirect address

1. Open Bosh at the [HTTPS address](/docs/managing-your-server/https/)
   people will use. Go to **Settings → Users → Sign-in → Set up single sign-on…**
2. Check **This server’s address** and copy **Redirect address**. This
   is where Authentik sends the browser back after sign-in. Leave the
   form open.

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
   and **Client Secret** to the matching fields in Bosh. Keep the secret
   private. Under **Grant Types**, leave only **Authorization Code**
   checked. Bosh uses PKCE to tie the code to the sign-in it started.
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
7. Choose **Next**. Under **Configure Bindings**, restrict access to the
   users or groups you want to let through Authentik. Without a binding,
   any Authentik user can reach the app. Bosh still decides who can join.
   Choose **Next**, review the settings and choose **Create Application**.

## Connect Bosh and test

1. Open the provider’s discovery document in your browser. Replace `auth.example.com` with your Authentik
   host and `bosh` with your application slug.

   ```text wrap
   https://auth.example.com/application/o/bosh/.well-known/openid-configuration
   ```

2. Copy the value of `issuer` into **Issuer address** in Bosh. With
   the example above, it should look like this.

   ```text wrap
   https://auth.example.com/application/o/bosh/
   ```

3. Check **Client id** and **Client secret**, enter `Authentik` for
   **Provider’s name** and choose **Check and save**. If Docker sets
   the provider, [use the same values in Compose](/docs/managing-your-server/single-sign-on/#set-the-provider-with-docker-compose)
   instead.
4. Leave **New accounts** at **Nobody**. Choose **Try a sign-in**.
   Sign in to Authentik and approve the request. Check the name and
   **Groups** when you return to Bosh. The test doesn’t create or link
   an account. A message that a first sign-in would be refused is
   expected for an unlinked user.

## Link an existing account

1. Check that the browser is signed in to the right Authentik account,
   especially if you used a different administrator account for setup.
2. In Bosh, open **Account → Sign-in → Link Authentik…** Confirm it’s
   you and continue to Authentik. Look for **Linked as** when you return.
3. In a fresh browser window with no Bosh session, open Bosh, choose
   **Sign in with Authentik** and check that you see your usual profiles
   and lists. Have each existing member link their own account before
   you allow new accounts. Matching names or email addresses won’t link them.

## Let a group join

If you invite everyone individually, keep **Nobody**. To let Authentik
members join on their own, use the `groups` claim, the list of group
names Authentik includes in its [default profile mapping](https://docs.goauthentik.io/add-secure-apps/providers/property-mappings/).

1. In Authentik, open **Directory → Groups** and choose **New Group**.
   Start with an empty group such as `bosh-viewers`. On the group’s **Users** tab, choose **Add
   Existing User** and add a test user. Make sure your application
   bindings allow that user.
2. In a second browser, sign in as the Bosh owner. From **Settings →
   Users → Sign-in**, choose **Try a sign-in** with the test user.
   Under **New accounts**, choose **People in a group**. Enter the
   exact name from **Groups** and press Enter. Review library access,
   age limits and **Lives here** before adding anyone else to the group.

   ![People in a group is selected with bosh-viewers in the Group field and Every library selected below.](../../../../assets/docs/authentik-group.webp)

   Here, new members get every library, including ones added later.
   Choose **Only these** to limit them.

3. Test with a group member who has no Bosh account. They should be
   able to join on first sign-in. Removing someone from the group later
   won’t remove their account. Review access in **Settings → Users**.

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
- **Authentik is unavailable.** Use your owner password. If you later
  [turn off password sign-in](/docs/managing-your-server/single-sign-on/#turn-off-password-sign-in),
  choose **Sign in with the owner’s password** on a second device
  on home Wi-Fi. Bosh won’t offer it on `localhost` or through an
  untrusted proxy. From your open owner session, turn off **Sign in
  with Authentik** to restore password sign-in and keep the links.
  If needed, [reset your password on the server](/docs/troubleshooting/sign-in/).
