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
and whether your network blocks it. For TMDB, try the same key again
once the address works.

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

Only profiles on the server owner’s account can use Google Cast or
AirPlay. If you use another account, you can [control Bosh in a TV browser](/docs/using-bosh/watch-on-tv/#use-your-phone-as-a-remote).
Leave Bosh open on the TV and use the same account and profile on both devices.

If you’re on the owner’s account, check that [casting is on](/docs/using-bosh/watch-on-tv/#cast-a-movie).
The server needs to find the TV and the TV needs to reach Bosh directly.

A server that only listens on `127.0.0.1` can’t send a stream directly
to a TV. If the TV has a browser, [use your phone as a remote](/docs/using-bosh/watch-on-tv/#use-your-phone-as-a-remote)
instead.

## A Jellyfin app can’t find Bosh

Enter the full address that works in your browser, including the port
if there is one. If that works, you can [sign in to the app](/docs/reference/devices/#jellyfin-apps)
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
  the name and certificate on the device that failed.
- If Bosh won’t open there, [read the startup log](/docs/troubleshooting/logs/#when-bosh-wont-open)
  for a port conflict or a data folder Bosh can’t open.
