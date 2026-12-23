---
title: Set up single sign-on
description: Let people sign in to Bosh with an account they already use.
sidebar:
  order: 6
---

For [Authentik](/docs/integrations/authentik/), follow the steps for
its application, redirect address and groups. For another OpenID
Connect provider, start below. To sign in using the identity of a
personal device instead, [check the Tailscale requirements](#sign-in-with-tailscale).

## Connect an OpenID Connect provider

You’ll need the owner account and access to your identity provider’s
application settings. Keep your owner password handy and stay signed in
while you test in another browser.

1. Open Bosh at the [HTTPS address](/docs/managing-your-server/https/)
   everyone will use. Go to **Settings → Users → Sign-in** and choose
   **Set up single sign-on**.
2. Check **This server’s address**. Copy the **Redirect address**.
3. At your provider, register Bosh as an OpenID Connect web application.
   Use the authorization code flow with PKCE (S256). Paste the exact
   redirect address you copied. If you’ll use groups, have the provider
   include them in the ID token.
4. In Bosh, enter the **Issuer address**, **Client id** and **Client secret**
   from your provider. Use the issuer’s HTTPS address. Keep the secret private.
5. Enter the **Provider’s name** people will recognize on the sign-in
   button. Choose **Check and save**, then **Try a sign-in**.

The test shows who the provider recognized and which groups it sent.
It leaves accounts unchanged. If the provider rejects the redirect,
compare the two addresses, including the port and path.

### Set the provider with Docker Compose

You can keep the provider with the rest of your deployment instead.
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
environment sets it. Choose **Try a sign-in** there, and
[decide who can join](#decide-who-can-join).

If you use a different issuer from the one in Settings, accounts linked
to the old one can’t use those links. Give anyone without a password one
first. Bosh keeps the old links: take the variables out and run
`docker compose up -d` to go back to the provider saved in Settings.

`docker compose config` prints the client secret. To keep it in a file of
its own, use `BOSH_OIDC_CLIENT_SECRET_FILE` with
[a Docker secret](https://github.com/sibartlett/bosh/blob/main/deploy/docker/README.md#single-sign-on).

## Link an existing account

1. Sign in to Bosh as usual. Open **Account → Sign-in** and choose
   **Link** followed by your provider’s name.
2. Continue to the provider and sign in with your own account there.
3. In another browser, open Bosh and choose the new sign-in button.
   Check that you see your usual profiles and lists.

Matching email addresses alone won’t link accounts. Before changing the
issuer or removing the provider, make sure everyone who relies on it has
a password. Changing the issuer breaks existing links.

## Decide who can join

Leave **New accounts** set to **Nobody** to keep inviting people
[individually](/docs/managing-your-household/accounts-and-profiles/).
People who already have accounts can still link them.

To let a group join on first sign-in, choose **People in a group** and
enter the exact group name from the test. Leaving that group won’t
remove someone’s Bosh account. Review their access in **Settings → Users**.

The **Administrators’ group** grants extra privileges. Leave it empty
unless everyone in that group should manage Bosh.

## Turn off password sign-in

As the owner, you can turn off password sign-in while your single sign-on
provider is enabled. Everyone else with an active account needs another
way to sign in first.

1. Open **Settings → Users → Sign-in**. Under **Password sign-in**, ask
   anyone listed to [link their provider account](#link-an-existing-account),
   [add a passkey](/docs/managing-your-household/passkeys/) or
   [link their Tailscale account](#sign-in-with-tailscale).
2. Turn off **Sign in with a password**, then choose **Turn it off**.
3. Stay signed in. On another device on home Wi-Fi, open Bosh in a
   private window and try **Sign in with the owner’s password**.
   The server’s own browser at `localhost` won’t offer it. If you
   can’t sign in, turn password sign-in back on and
   [check the proxy](/docs/managing-your-server/away-from-home/#trust-the-proxy).

People can still sign in through your provider, with a passkey or through
Tailscale. New members join through your provider. For Jellyfin apps, use
[Quick Connect or an app password](/docs/reference/devices/#jellyfin-apps).
Browsers and apps already signed in stay signed in.

If your provider is down, your owner password still works on the home
network: choose **Sign in with the owner’s password** on the sign-in page.
If you’ve forgotten it, [reset it from the server’s computer](/docs/troubleshooting/sign-in/).
Turning the provider off, or removing it, turns password sign-in back on.

## Sign in with Tailscale

[Sign in directly over Tailscale](/docs/integrations/tailscale/#sign-in-with-tailscale)
on a personal device. Any browser on it can sign in as its Tailscale user.
If you reach Bosh through Serve, Funnel or another reverse proxy, Bosh
can’t check the device identity. Keep using your usual Bosh sign-in.
