---
title: Sign in with Keycloak
description: Use a Keycloak account to open your usual Bosh profiles and let a group join your server.
sidebar:
  order: 5.75
---

## Before you start

You’ll need the owner account on a [development build of Bosh](/docs/getting-started/install-bosh/)
and permission to manage clients, groups and users in Keycloak.
These steps use Keycloak 26.8.4 and a realm called `home`. Choose the
realm that holds your household’s accounts. Your browser and the Bosh
server both need to reach Keycloak and trust its HTTPS certificate.

Keep password sign-in on. Stay signed in as owner while you test in
another browser. Bosh uses one OpenID Connect provider at a time.
If you’re switching providers or moving from Docker Compose to Settings,
[check everyone’s access](/docs/managing-your-server/single-sign-on/#before-you-switch-providers)
while the current provider still works.

### Reconnect an existing realm

If you’ve connected this realm to Bosh before, saving in Settings or
restarting with Docker Compose can restore account links and group
rules. This can happen the first time you use Settings after Compose.

In the Keycloak Admin Console, select your realm and open **Clients**.
If you still have a client dedicated to this Bosh server, open it and
pause sign-in before making changes. Turn off **Enabled** and confirm
**Disable**. This pauses sign-in for everyone using that client.
Leave it off until you’ve [checked the rules in Bosh](#test-the-connection).

## Copy the redirect address

Keycloak sends the browser back to Bosh at this address after sign-in.

If **Settings → Users → Sign-in** says the `BOSH_OIDC_` variables
set the provider, Bosh hides **Set up single sign-on…** and **Change…**.
Follow the Docker Compose steps below or [switch from Compose to Settings](/docs/managing-your-server/single-sign-on/#switch-from-compose-to-settings)
before using the form.

- **First provider in Settings.** Open Bosh at the [HTTPS address](/docs/managing-your-server/https/)
  everyone will use. In **Settings → Users → Sign-in**, choose
  **Set up single sign-on…**. Check **This server’s address**,
  copy **Redirect address** and leave the form open.
- **Replacing a provider in Settings.** Changing issuers unlinks
  existing accounts but keeps the group rules. A group with the same
  name in Keycloak could get access immediately. In **Settings → Users
  → Sign-in**, set **New accounts** to **Nobody**, clear
  **Administrators’ group** and press Enter. Wait for both changes
  to save. Choose **Change…** and copy the redirect address as above.
- **Docker Compose.** [Set Bosh’s address](/docs/reference/configuration/#set-boshs-address-with-docker-compose)
  first. Skip the form and add `/api/v1/auth/sso/callback` to that
  HTTPS address.

For example, a server at `https://bosh.example.com` uses this redirect.

```text wrap
https://bosh.example.com/api/v1/auth/sso/callback
```

## Create the Keycloak client

These steps use `bosh` as the client ID. If another application uses
that ID, choose an unused one and use it throughout this guide.
If you’re reusing this server’s client, [pause sign-in](#reconnect-an-existing-realm)
and check its **Settings** against steps 2 and 3. Then go to step 4.

1. In the Keycloak Admin Console, select your realm. Choose **Clients →
   Create client**. Keep **OpenID Connect**, set **Client ID** to
   `bosh` and choose **Next**.
2. Turn on **Client authentication**. Under **Authentication flow**,
   select only **Standard flow**. Turn on **Require PKCE** and choose
   **S256** for **PKCE Method**. This ties the authorization code to
   the sign-in Bosh started. Choose **Next**.
3. Paste the exact redirect address into **Valid redirect URIs**.
   Include any port and the whole path. Leave off wildcards and any
   slash after `callback`. Choose **Save**. If you created a new client
   for a previously used issuer, [pause sign-in](#reconnect-an-existing-realm)
   on the new client now.
4. Open **Credentials** and keep the **Client secret** in a password
   manager. You’ll need it when you connect Bosh.
5. Open the realm’s [OpenID Connect configuration](https://www.keycloak.org/securing-apps/oidc-layers)
   with your Keycloak host and realm name.

   ```text wrap
   https://auth.example.com/realms/home/.well-known/openid-configuration
   ```

   Copy the value of `issuer`, such as `https://auth.example.com/realms/home`.

## Send groups to Bosh

A group mapper tells Keycloak which memberships to include when
someone signs in. Skip this section if you’ll invite everyone
individually and won’t grant administrator rights through Keycloak.

1. In **Groups**, create a top-level group such as `bosh-viewers`
   or check an existing group’s members. Everyone in the group could
   join when you allow it. For now, use a group with just yourself.
   To join, open your account under **Users** and choose **Groups → Join group**.
2. Open **Clients → bosh → Client scopes** and select
   **bosh-dedicated**. The name starts with your client ID.
3. On **Mappers**, look for a **Group Membership** mapper that sends
   `groups`. If you find one, open it and check the settings in step 4.
   To add one, choose **Configure a new mapper** or, if other mappers
   are listed, **Add mapper → By configuration**. Choose **Group Membership**.
4. Name a new mapper `groups`. Set **Token Claim Name** to `groups`.
   Turn on **Full group path** and **Add to ID token**. Bosh only
   needs the groups in the ID token. Choose **Save**.

Keycloak sends the person’s group paths, including the leading slash.
For example, `/bosh-viewers` and `/family/bosh-viewers` are different groups.

## Test the connection

If you’ve used this issuer before, make sure [sign-in is paused](#reconnect-an-existing-realm)
before you save or restart. Stay signed in to Bosh as owner.

1. **Settings.** In the Bosh form, enter the issuer under **Issuer address**,
   `bosh` under **Client id** and the secret under **Client secret**.
   When switching, fill in **New client secret** even if it says
   optional. Set **Provider’s name** to `Keycloak`. Choose **Check
   and save**. Confirm **Change it** only when everyone can sign in
   without the old provider.

   **Docker Compose.** Put those values in the [provider variables](/docs/managing-your-server/single-sign-on/#set-the-provider-with-docker-compose)
   instead and run `docker compose up -d`.
2. In a second browser signed out of Keycloak, open the Bosh HTTPS
   address you used to make the redirect. Leave off the callback path
   and sign in as owner with your Bosh password.
3. In **Settings → Users → Sign-in**, set **New accounts** to **Nobody**.
   If **Administrators’ group** has a name, clear it and press Enter.
   Wait for any changes to save. If you paused the client, turn it
   back on in Keycloak. In Bosh, turn on **Sign in with Keycloak** if
   it’s off.
4. Choose **Try a sign-in** and sign in to Keycloak. Back in Bosh,
   check your name and look under **Here**. If **Linked to** names a
   different Bosh account, stop and check which Keycloak account you
   used. If you set up a mapper, check your group path under **Groups**,
   for example `/bosh-viewers`.

The test leaves accounts unchanged. A first sign-in can still be
refused until you link your account.

## Link existing accounts

1. In the second browser, open **Account → Sign-in** on your main
   profile. If **Linked as** shows your Keycloak name, skip to step 3.
   If it shows someone else’s name, stop and check which Bosh account
   and Keycloak account you’re using.
2. If there’s no link yet, choose **Link Keycloak…**. Confirm it’s you
   if asked and sign in with your own Keycloak account. Back in Bosh,
   check that **Linked as** shows your Keycloak name.
3. In a fresh browser session, open Bosh and choose **Sign in with
   Keycloak**. Look for your usual profiles and lists.

Have each existing member [link their account](/docs/managing-your-server/single-sign-on/#link-an-existing-account)
before you allow new accounts.
Use separate browser profiles on shared devices so Keycloak can’t
reuse someone else’s session. Matching email addresses won’t link
accounts.

## Let a group join

Leave **New accounts** set to **Nobody** to invite people individually.
To let group members create accounts, [send groups to Bosh](#send-groups-to-bosh)
and check the path in the sign-in test first.

If you’ve used a group before, **People in a group** immediately
reuses its name. To keep the old group from joining by mistake,
[pause Keycloak sign-in](#reconnect-an-existing-realm) while you set
the rule. Stay signed in to Bosh as owner.

1. In **Settings → Users → Sign-in**, [set the new account rule](/docs/managing-your-server/single-sign-on/#decide-who-can-join)
   to **People in a group**. Enter the exact path from the test,
   such as `/bosh-viewers`, and press Enter.
2. Check the libraries, age limits and **Lives here** for new accounts.
   If you paused sign-in, turn the client back on in Keycloak.
3. Add one new person to the group in Keycloak. Have them choose
   **Sign in with Keycloak** and check which libraries they see.

This rule controls who can join. Removing someone from the group
leaves their Bosh account and link intact. Review their access in
**Settings → Users**. For **Administrators’ group**, use a separate
group such as `/bosh-admins` or leave it empty. Administrator rights
can last up to four hours after someone leaves that group.

## If sign-in fails

- **Redirect rejected.** Compare **Valid redirect URIs** with Bosh’s
  **Redirect address**. Start sign-in at the same Bosh address.
- **Issuer check failed.** Check the realm name and certificate. Use
  the `issuer` value without the discovery document’s
  `/.well-known/openid-configuration` suffix.
- **Saving worked but the test failed.** Check the client secret in
  **Credentials**. Saving alone doesn’t test it. For missing groups,
  check the user’s membership, the `groups` claim and **Add to ID token**.

## Keep a way back in

If Keycloak is down, use your Bosh owner password. From an open
owner session, turning off **Sign in with Keycloak** restores
password sign-in and keeps account links.

Leave password sign-in on unless you can [test owner recovery on a
second device at home](/docs/managing-your-server/single-sign-on/#turn-off-password-sign-in).
If you turned passwords off, open the home address you tested and
choose **Sign in with the owner’s password**. Bosh needs to see the
device’s home network address. Tailscale Serve won’t work for recovery.
