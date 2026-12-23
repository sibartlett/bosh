---
title: Set up single sign-on
description: Let people sign in to Bosh with an account they already use.
sidebar:
  order: 6
---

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
BOSH_OIDC_NAME=Authentik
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
   **Link** beside your provider’s name.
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

People can still sign in through your provider, with a passkey or through
Tailscale. New members join through your provider. For Jellyfin apps, use
[Quick Connect or an app password](/docs/reference/devices/#jellyfin-apps).
Browsers and apps already signed in stay signed in.

If your provider is down, your owner password still works on the home
network: choose **Sign in with the owner’s password** on the sign-in page.
If you’ve forgotten it, [reset it from the server’s computer](/docs/troubleshooting/sign-in/).
Turning the provider off, or removing it, turns password sign-in back on.

## Sign in with Tailscale

This option needs a direct connection to Bosh over Tailscale. A reverse
proxy, including Tailscale Serve, hides the device identity Bosh checks.
If you want to keep using Serve for HTTPS and downloads, use your
usual Bosh sign-in and skip these steps.

1. Make sure Bosh can reach the local Tailscale service. If you used
   the Linux installation example, replace `127.0.0.1` in `--listen` with
   the server’s Tailscale IP address and restart Bosh. Bosh will then
   accept connections only at that address. Any proxy still pointing
   to `127.0.0.1` will stop working. For Docker, check your firewall
   before switching to host networking and follow the
   [network and socket instructions](https://github.com/sibartlett/bosh/blob/main/deploy/docker/README.md#signing-in-with-tailscale).
2. As the owner, open **Settings → Users → Sign-in**. Check the tailnet
   name and turn on **Sign in with Tailscale**.
3. On a personal device, open Bosh at the direct tailnet address.
   Sign in as usual, then open **Account → Sign-in**. Check the
   Tailscale login shown before linking it.
4. In a second browser on that device, choose **Sign in with Tailscale**
   and check that you see your profiles.

Any browser on a device signed in to Tailscale as that user can now
sign in as you. Avoid shared devices. Keep your password or OpenID
Connect sign-in for confirming administrative changes.
