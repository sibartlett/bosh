---
title: Fix connection problems
description: Work out why you can’t reach Bosh at home, away or from a TV.
sidebar:
  order: 3
---

## Can another device open Bosh?

Connect a second device to the same Wi-Fi and open Bosh. Use the
full address the server owner gave you, including `https://` and any
port number.

- **The sign-in page opens.** You’ve reached Bosh. If your usual sign-in
  button fails, check that you’re using the [address registered with the provider](/docs/managing-your-server/single-sign-on/#connect-an-openid-connect-provider).
- **Only one device fails.** Check its Wi-Fi network. A guest network
  may keep devices from reaching the server. If the browser shows a
  certificate warning, stop and ask the owner to check the address.
- **Both devices fail.** Ask the owner to [check the server](#check-the-server).
  Tell them which address you tried and what the browser said. Keep
  setup links and invitation codes private.

## After Bosh’s address changes

Ask the owner for the new HTTPS address and open it in your browser.
If you can’t sign in with your passkey, [check which address it belongs to](/docs/managing-your-household/passkeys/#if-the-address-changes).
You may need a recovery code for two-step sign-in.

- **The app opens the old address.** [Install the web app](/docs/using-bosh/install-the-web-app/)
  from the new address.
- **Downloads are missing.** Copies stay at the old address. On an iPhone
  or iPad, open the new app from the Home Screen. While online, [check
  your device and profile](/docs/using-bosh/watch-offline/#before-you-start)
  and [download the titles again](/docs/using-bosh/watch-offline/#download-on-this-device).
- **Push alerts stopped.** In **Account → Notifications**, [turn on push
  for this browser](/docs/using-bosh/lists-and-playlists/#hear-about-new-episodes)
  and choose **Send a test**.

## Bosh can’t find an outside service

If **Settings** or **Activity** says the DNS server isn’t answering,
check the network and DNS settings on the computer running Bosh.
Bosh checks again every five minutes and clears the warning once
it can look up internet addresses.

If your server has no internet access, you’ll see the same message when
Bosh can’t find a name on your own network. Bosh tests DNS by looking up
a public name, so it can’t tell the two apart. Check the name in the
service’s address, or use its IP address. The message goes away within
about ten minutes.

If Bosh can’t find just one service, check the name in its address
and whether your network blocks it. For TMDB, [check the connection and artwork](/docs/integrations/tmdb/#if-details-are-missing).

## Bosh works at home but not away

A home address such as `bosh.home.arpa` only works on your local network.
If you use Tailscale Serve, turn on Tailscale on your device and open
the HTTPS address for Bosh. Use the full name, including the tailnet domain.

### Tailscale Serve or Funnel

If you use Serve, check that both devices are online in Tailscale and
the viewer can reach port `443`. For Funnel, disconnect Tailscale on
the phone to test public access.

Run `tailscale serve status` on the host. For the [Docker sidecar](/docs/managing-your-server/https/#run-tailscale-in-docker),
run this from your Compose folder.

```sh wrap
docker compose exec tailscale tailscale serve status
```

Compare the address with the one you opened. If there’s no address,
[check the Serve setup](/docs/managing-your-server/https/#use-tailscale-away-from-home).

With [Tailscale Funnel](/docs/managing-your-server/away-from-home/#tailscale-funnel),
the status should show the address with **(Funnel on)**. If it shows
**(tailnet only)**, [turn Funnel on](/docs/managing-your-server/away-from-home/#tailscale-funnel)
again.

### Your own domain

Turn off Wi-Fi on your phone and try the HTTPS address over mobile data.

- **The name doesn’t resolve.** Check the **A** record and that it
  points to your home’s current internet address.
- **Nothing answers.** Check the port forward to the server’s private
  address, the server’s firewall, and that the proxy is running. If
  your provider shares your internet address with other customers,
  port forwarding can’t work.
- **The browser warns about the certificate.** Check the proxy’s log
  for a certificate it couldn’t get, often because a port isn’t
  forwarded or the server’s firewall blocks it.

## Bosh works away but not at home

If you use your own domain, [check your router and local DNS](/docs/managing-your-server/away-from-home/#at-home-with-your-domain).

## The TV is missing

Only profiles on the server owner’s account, and on accounts with
**Lives here** on in **Settings → Users**, can use Google Cast or AirPlay.
If yours isn’t one, ask an administrator to turn it on, or [control Bosh in a TV browser](/docs/using-bosh/watch-on-tv/#use-your-phone-as-a-remote).
Leave Bosh open on the TV and use the same account and profile on both devices.

If your account can cast, check that [casting is on](/docs/using-bosh/watch-on-tv/#cast-a-movie).
The server needs to find the TV and the TV needs to reach Bosh directly.

A server that only listens on `127.0.0.1` can’t send a stream directly
to a TV. If the TV has a browser, [use your phone as a remote](/docs/using-bosh/watch-on-tv/#use-your-phone-as-a-remote)
instead.

## A Jellyfin app can’t find Bosh

Enter the full address that works in your browser, including the port
if there is one. If that works, you can [sign in to the app](/docs/integrations/jellyfin/#choose-a-profile)
without waiting for it to find Bosh.

For automatic discovery, the app and server need to be on the same
local network. An administrator can check **Settings → Other apps →
Apps find Bosh on the network**. The default Docker setup doesn’t
publish the discovery port.

## Check the server

First, check that the server is running.

- **Docker** — Run `docker compose ps` in your Compose folder.
- **Synology** — Check **Package Center**.
- **Linux** — Check the terminal where you started Bosh.

For the standard Docker and Linux installations, open
`http://127.0.0.1:2674` on the server itself. If you changed the
[listen address](/docs/reference/configuration/#network), use that address.

- If Bosh opens there, check that your [HTTPS setup](/docs/managing-your-server/https/)
  points to the same address and port. For a certificate warning, check
  the name and certificate on the device that failed. Then [check
  Bosh’s address](#check-boshs-address).
- If Bosh won’t open there, [read the startup log](/docs/troubleshooting/logs/#when-bosh-wont-open)
  for a port conflict or a data folder Bosh can’t open.

## Check Bosh’s address

As an administrator, open **Settings → Network → Address**. If you see
**Only at home**, the owner can [set up an HTTPS address](/docs/managing-your-server/away-from-home/#use-one-address-everywhere).

Otherwise, compare the address with the one the viewer tried. **Address
health** shows the last DNS check. Bosh skips this lookup for **Tailscale**
because the name is private to your tailnet.

- **DNS couldn’t find the address.** Check the spelling and the DNS
  record for that name.
- **DNS didn’t answer.** [Check the server’s network settings](#bosh-cant-find-an-outside-service).
- **The address pointed somewhere else.** A proxy service in front of
  Bosh can explain this. Otherwise, [check the DNS record against your
  home’s current internet address](#your-own-domain).

Even if DNS found the name, [test the connection](/docs/managing-your-server/away-from-home/#check-that-it-works).
For access away, choose **Check from a phone** and follow the steps
on a phone using mobile data. At home, choose **Check from this browser**
on home Wi-Fi. For **HTTPS at home only**, run just the home check.

If Bosh says you came through a proxy it doesn’t trust, it may count
you as away even at home. Ask the owner to [verify the proxy before
trusting it](/docs/managing-your-server/away-from-home/#trust-the-proxy)
in **Settings → Network → Reverse proxies**, then repeat the check.
If the list is read-only, [check the startup settings](/docs/reference/configuration/#network).
