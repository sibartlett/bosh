---
title: Set up single sign-on
description: Let people sign in to Bosh with an account they already use.
sidebar:
  order: 6
---

For [Authelia](/docs/integrations/authelia/),
[Authentik](/docs/integrations/authentik/) or
[Keycloak](/docs/integrations/keycloak/), follow the provider’s
guide to set up the redirect address and groups. For another OpenID
Connect provider, start below. To sign in using the identity of a
personal device instead, [check the Tailscale requirements](#sign-in-with-tailscale).

## Connect an OpenID Connect provider

You’ll need the owner account and access to your identity provider’s
application settings. Keep your owner password handy and stay signed in
while you test in another browser. If the environment sets your
provider, [use Docker Compose](#set-the-provider-with-docker-compose).

If you’re changing the issuer in Settings, [check that everyone can
sign in without the old provider](#before-you-switch-providers).
Bosh unlinks their accounts but keeps the access rules. In **Settings
→ Users → Sign-in**, set **New accounts** to **Nobody**, clear
**Administrators’ group** and press Enter. Wait for both changes to save.

1. Open Bosh at the [HTTPS address](/docs/managing-your-server/https/)
   everyone will use. Go to **Settings → Users → Sign-in** and choose
   **Set up single sign-on…** or **Change…** for an existing provider.
2. Check **This server’s address**. Copy the **Redirect address**.
3. At your provider, register Bosh as an OpenID Connect web application.
   Use the authorization code flow with PKCE (S256). Paste the exact
   redirect address you copied. If you’ll use groups, have the provider
   include them in the ID token.
4. In Bosh, enter the **Issuer address**, **Client id** and **Client secret**
   from your provider. Use the issuer’s HTTPS address. When changing
   issuers, enter the new secret even if Bosh marks it optional.
   Keep the secret private.
5. Enter the **Provider’s name** people will recognize on the sign-in
   button. Choose **Check and save**, confirm any change of issuer,
   then choose **Try a sign-in**.

The test shows who the provider recognized and which groups it sent.
It leaves accounts unchanged. If the provider rejects the redirect,
compare the two addresses, including the port and path.

### Set the provider with Docker Compose

If you’re switching issuers, [check everyone’s access first](#before-you-switch-providers).
People can’t use their old links while a different issuer is in use.

[Set Bosh’s address](/docs/reference/configuration/#set-boshs-address-with-docker-compose)
first, as people sign in and come back there. At your provider, register
Bosh as in step 3 above, with this redirect address and your own host name:

```text wrap
https://bosh.example.com/api/v1/auth/sso/callback
```

Add these to [the `.env` file](/docs/reference/configuration/#with-docker-compose),
then run `docker compose up -d`.

```sh wrap
BOSH_OIDC_ISSUER=https://auth.example.com
BOSH_OIDC_CLIENT_ID=bosh
BOSH_OIDC_CLIENT_SECRET='your client secret'
BOSH_OIDC_NAME=Household
```

`BOSH_OIDC_NAME` is the provider’s name on the sign-in button. If Bosh
doesn’t open afterwards, a value is missing or can’t be used, and
[the startup log](/docs/troubleshooting/logs/#when-bosh-wont-open) names it.

**Settings → Users → Sign-in** now shows this provider and says the
environment sets it. If you’ve used this issuer before, check **New
accounts** and **Administrators’ group**. If sign-in is off, turn it
on with the switch named after your provider (**Sign in with Household**
in this example). Choose **Try a sign-in**, then
[decide who can join](#decide-who-can-join).

`docker compose config` prints the client secret. To keep it in a file of
its own, use `BOSH_OIDC_CLIENT_SECRET_FILE` with
[a Docker secret](https://github.com/sibartlett/bosh/blob/main/deploy/docker/README.md#single-sign-on).

### Switch from Compose to Settings

Removing the provider variables restores any provider saved in
Settings, including its account links and group rules. If you never
saved one, OpenID Connect sign-in stops until you set one up.

1. Before pausing sign-in, [check everyone’s access](#before-you-switch-providers),
   including people who joined through the current provider. Stay signed
   in as owner.
2. If you saved a provider in Settings, pause access to Bosh at that
   provider until you’ve checked its rules. For Keycloak, [disable the
   client](/docs/integrations/keycloak/#reconnect-an-existing-realm).
3. Remove all `BOSH_OIDC_` variables from your `.env` file, shell and
   Compose overrides, including `BOSH_OIDC_CLIENT_SECRET_FILE` if you
   used a Docker secret. Run `docker compose up -d`.
4. Open **Settings → Users → Sign-in**. If you see **Change…**, check
   **New accounts** and **Administrators’ group** before allowing
   sign-in again. If there’s no provider, choose **Set up single sign-on…**.

## Before you switch providers

Keep the current provider working until you’ve checked everyone’s access.

1. Stay signed in as owner. In **Settings → Users → Sign-in**, turn on
   **Sign in with a password** if it’s off.
2. Ask anyone without a password to open Bosh at the address they use
   for single sign-on and switch to their main profile. Have them choose
   **Account → Sign-in → Set a password…**, sign in again through the
   current provider and save a password.
3. If someone can’t do that, warn them first. Setting a password for
   them signs them out everywhere. In **Settings → Users**, open their
   account and choose **Set a password…**. Give them the temporary
   password privately. They’ll choose their own at the next sign-in.
4. Have everyone who relies on the provider, including you, try their
   Bosh sign-in name and password in a private window. Finish any
   second step and check that the usual profiles appear before switching.

## Link an existing account

1. Sign in to Bosh as usual. From your main profile, open **Account →
   Sign-in**. If **Linked as** already shows your name at this provider,
   skip to step 3. If it shows someone else’s name, stop and check the
   account and profile.
2. Choose **Link** followed by your provider’s name. Continue to the
   provider and sign in with your own account there.
3. In another browser, open Bosh and choose the new sign-in button.
   Check that you see your usual profiles and lists.

Matching email addresses alone won’t link accounts. Before removing the
provider, [check everyone’s access](#before-you-switch-providers).

## Decide who can join

Leave **New accounts** set to **Nobody** to keep inviting people
[individually](/docs/managing-your-household/accounts-and-profiles/).
People who already have accounts can still link them.

If you’ve used a group before, **People in a group** reuses its name
immediately. Restrict access at the provider while you check the rule.
Choose **People in a group**, enter the exact group name from the test
and press Enter. Check the limits before letting people join. Leaving
the group won’t remove someone’s Bosh account. Review their access in
**Settings → Users**.

The **Administrators’ group** grants extra privileges. Leave it empty
unless everyone in that group should manage Bosh.

## Turn off password sign-in

As the owner, you can turn off password sign-in while your single sign-on
provider is enabled. Everyone else with an active account needs another
way to sign in first.

For owner recovery, Bosh needs to see a second device’s home network
address. The second device can’t be the computer that runs your proxy.
Use a local address or an HTTPS address that reaches Bosh
over your home network through a [trusted proxy](/docs/managing-your-server/away-from-home/#trust-the-proxy).
Bosh won’t offer the owner’s password on `localhost`, through an
untrusted proxy or through Tailscale Serve, even when playback counts
as home. If you have no other way to connect, leave password sign-in on.

1. Open **Settings → Users → Sign-in**. Under **Password sign-in**, ask
   anyone listed to [link their provider account](#link-an-existing-account)
   or [add a passkey](/docs/managing-your-household/passkeys/).
   They can also link Tailscale if [direct sign-in](#sign-in-with-tailscale)
   already works alongside HTTPS and your home recovery address.
   Keep your current network settings while you test.
2. Turn off **Sign in with a password**, then choose **Turn it off**.
3. Stay signed in. On the second device on home Wi-Fi, open the home
   address in a private window. Choose **Sign in with the owner’s
   password** and sign in. If the button is missing or sign-in fails,
   turn password sign-in back on from your open session.

People can still sign in through your provider, with a passkey or through
Tailscale. New members join through your provider. For Jellyfin apps, use
[Quick Connect or an app password](/docs/integrations/jellyfin/#choose-a-profile).
Browsers and apps already signed in stay signed in.

If your provider is down, use the home address you tested. Turning
the provider off restores password sign-in and keeps account links.
If you [reset a forgotten password](/docs/troubleshooting/sign-in/),
Bosh signs you out everywhere. The reset won’t make the owner’s
password work outside your home network while password sign-in is off.

## Sign in with Tailscale

[Sign in directly over Tailscale](/docs/integrations/tailscale/#sign-in-with-tailscale)
on a personal device. Any browser on it can sign in as its Tailscale user.
If you reach Bosh through Serve, Funnel or another reverse proxy, Bosh
can’t check the device identity. Keep using your usual Bosh sign-in.
