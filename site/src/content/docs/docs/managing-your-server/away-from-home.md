---
title: Watch away from home
description: Give your household one secure Bosh address for home and away.
sidebar:
  order: 5
---

You’ll need the owner account and access to the computer running Bosh.
If someone else runs Bosh for you, ask them for the HTTPS address
and whether you need Tailscale.

## Use one address everywhere

Use the same HTTPS address on Wi-Fi and away. Your
[installed web app](/docs/using-bosh/install-the-web-app/) and
[offline downloads](/docs/using-bosh/watch-offline/) stay at the
address where you set them up. If you switch, you may also need to
set up passkeys and notifications again.

## Choose a way

- **Everyone can install Tailscale.** Start with [Tailscale](#tailscale).
  Only people you allow on your private network can reach Bosh.
- **Someone needs access with just a browser.** Use
  [your own domain](#your-own-domain) if you can forward a port.
  Otherwise try [Tailscale Funnel](#tailscale-funnel). Both put the
  sign-in page on the internet. Viewers still need a Bosh account.
- **You only watch on home Wi-Fi.** Choose [HTTPS at home only](#https-at-home-only)
  for downloads and passkeys without public access.

## Before you go public

Protect your accounts **before you turn on Funnel or forward a port**.
The sign-in page becomes public as soon as the server starts accepting
connections, even if you haven’t shared the address yet.

- Turn on two-step sign-in for every administrator account, starting
  with yours. Use [an authenticator app](/docs/managing-your-household/two-step-sign-in/#with-an-authenticator-app)
  if you’re still setting up HTTPS. If you already use HTTPS, you can
  [use passkeys as your second step](/docs/managing-your-household/two-step-sign-in/#with-your-passkeys-instead).
  Adding a passkey alone still lets someone sign in with your password.
  If you sign in only through a provider, turn on its second step there.
- Ask everyone else with an account to do the same.

## Tailscale

[Set up Tailscale Serve](/docs/integrations/tailscale/) for a private
HTTPS address. Your viewers can use their usual Bosh sign-in.
You can also [share the server](https://tailscale.com/kb/1084/sharing)
with a friend who runs Tailscale on a different tailnet. Check your
access rules allow shared users.

### Allow only port 443

If you run a Docker sidecar, [restrict which ports people can reach](/docs/integrations/tailscale/#allow-only-port-443)
before trusting the proxy. Otherwise a device could bypass Serve and
appear to be at home.

### At home with Tailscale

Keep Tailscale on. Even on Wi-Fi, Bosh can count you as away if it
can’t confirm a [direct connection at home](/docs/integrations/tailscale/#how-bosh-tells-home-from-away).

## Tailscale Funnel

If someone can’t install Tailscale, Funnel lets them reach Bosh
in a browser. Its bandwidth limit can affect picture quality.
[Set up private access](/docs/integrations/tailscale/) and
[protect your accounts](#before-you-go-public) before you
[switch to Funnel](/docs/integrations/tailscale/#make-the-address-public-with-funnel).

### At home with Funnel

Turn on Tailscale at home to avoid going out through Funnel and back.
For a TV without Tailscale, look under **Settings → Network → Address →
On this network** for a local address if Bosh listens on your home network.

## Your own domain

A reverse proxy on the server accepts HTTPS at your domain and passes
each request to Bosh. These steps use a name like `bosh.example.com`.
Replace it with your own.

### What you need

- **A domain** whose DNS records you can change.
- **A router that can forward a port** to the server.
- **An internet address others can reach.** Find the internet (WAN)
  address on your router’s status page. If it’s a private one, such as
  `192.168.0.2`, your router may sit behind another one, such as your
  provider’s modem. Then use that router’s internet address below, and
  forward the port on both. Compare the address with the one
  [ipv4.icanhazip.com](https://ipv4.icanhazip.com) shows. If they differ,
  or the address is between `100.64.0.0` and `100.127.255.255`, your
  provider shares it with other customers and port forwarding won’t
  work. Use [Tailscale](#tailscale) or [Funnel](#tailscale-funnel) instead.

If your home’s address changes from time to time, use your router’s
or DNS provider’s dynamic DNS to keep the record up to date.

### Set it up

1. [Install Bosh](/docs/getting-started/install-bosh/), create the owner
   account and [protect your accounts](#before-you-go-public).
   Check that `http://127.0.0.1:2674` opens Bosh on the server.
   Never forward port `2674`.
2. Reserve a private address for the server on your router, such as
   `192.168.1.50`. Point the public **A** record for your name, such as
   `bosh.example.com`, to your home’s internet address. Use **DNS only**
   on Cloudflare. For the [Nginx Proxy Manager setup](#nginx-proxy-manager),
   use IPv4 only and leave out the **AAAA** record. For other setups,
   publish an **AAAA** record only if IPv6 also reaches the proxy.

### At home with your domain

In your router’s local DNS settings, point the same name to the server’s
private address. Devices on Wi-Fi then reach the server directly and
the certificate still matches.

If you can’t change home DNS, look for *NAT loopback*, *hairpin NAT* or
*NAT reflection* on the router. It sends connections to your public
address back into the home. Bosh may see everyone as the router, sharing
one sign-in limit, or count them as away.

If you came from a proxy guide, return to it now. Otherwise, choose
[Caddy](#caddy), [nginx](#nginx), [Nginx Proxy Manager](#nginx-proxy-manager)
or [Traefik](#traefik) below to open the ports, get a certificate
and [set Bosh’s address](#set-boshs-address).

### Caddy

[Set up Caddy](/docs/integrations/caddy/#prepare-the-server) if you’re
starting from scratch. It can use port `443` alone or keep using your
DNS provider if you already have HTTPS at home.

### nginx

[Set up nginx](/docs/integrations/nginx/) if you already manage nginx
sites. The guide uses port `443` for Bosh and `80` for Certbot renewals.

### Nginx Proxy Manager

[Use Nginx Proxy Manager](/docs/integrations/nginx-proxy-manager/)
for a web interface in Docker. It uses ports `80` and `443`.
Keep its administration port private.

### Traefik

[Set up Traefik](/docs/integrations/traefik/) with Docker Compose labels
or a route in a file on the host. Both use port `443` alone.

## HTTPS at home only

[Set up Caddy at home](/docs/integrations/caddy/) for the web app,
downloads and passkeys. You can use your own domain or a local name
such as `bosh.home.arpa`. Run only the [check from home](#check-from-home).

## Trust the proxy

Tailscale Serve, Funnel and each proxy above pass Bosh the address of
every viewer. Bosh uses it only from a proxy you trust. Until you trust
it, everyone coming through it counts as away and shares the proxy’s
address for sign-in limits. A proxy elsewhere on the internet also makes
them share one limit on open connections.

If you use the [Docker sidecar](/docs/integrations/tailscale/#run-tailscale-in-docker),
[allow only port 443](#allow-only-port-443) before trusting the proxy.
For any proxy, verify that it replaces incoming `X-Forwarded-For` headers
and that the suggested address belongs to it. Never trust a whole network.

If Bosh runs in Docker and the proxy runs on the host, Bosh may suggest
Docker’s gateway instead, often `172.17.0.1` or `172.18.0.1`, or
`192.168.65.1` with Docker Desktop. Other
connections can arrive from that address too, so Bosh doesn’t offer to
trust it. Add it yourself only if Bosh’s port is published on `127.0.0.1`
alone and you trust the other software on the host.

A proxy in its own container or on another computer reaches Bosh from
its own address. Give it a fixed address and trust only that address.

1. Open Bosh through its new address. As the owner, go to
   **Settings → Network → Reverse proxies**.
2. Bosh suggests a nearby proxy’s address once a request comes through
   it. You can also open the alert in the top bar to find the suggestion.
   Only trust an address you recognize as your proxy’s.
   For Tailscale Serve, Funnel or a proxy on the same computer as Bosh,
   expect `127.0.0.1` and choose **Trust 127.0.0.1**. If Bosh suggests
   `::1` instead (a proxy that connects over IPv6), trust that.
3. Check that the page now says you reach Bosh from your device’s own
   address, through the proxy.

If the list is read-only, add the address where Bosh says it was
configured, then restart Bosh.
Reconnect through HTTPS and check the proxy’s last request.

Once you trust `127.0.0.1`, a browser on the server itself that opens
Bosh at `localhost` counts as away from home.

## Set Bosh’s address

Only the owner can set it. Other administrators can see it and run the
checks.

1. Open Bosh through its new address and go to **Settings → Network →
   Address**. If the environment sets the address, [update it in Compose](/docs/reference/configuration/#set-boshs-address-with-docker-compose)
   and skip to [Check that it works](#check-that-it-works). Otherwise,
   if you already have an address, choose **Change how it’s reached…**
2. Choose how it’s reached and type the name, such as
   `bosh.example.com`. For Tailscale, Bosh fills in the name it finds.
3. Choose **Use this address**. For Funnel or your own domain, Bosh
   asks first, as the sign-in page goes on the internet.

Use **Bosh’s address** for passkeys and downloads. A TV at home may
also be able to use the local address under **On this network**.

## Check that it works

In **Settings → Network → Address**, run both checks after setup and
after any change to your router, DNS or proxy. For **HTTPS at home only**,
skip to [Check from home](#check-from-home).

**Address health** checks DNS daily except for private Tailscale names.
Even if the name resolves, check that your devices can reach Bosh.

### Check from away

1. Choose **Check from a phone**. Except for private Tailscale addresses,
   Bosh first looks up the name and says if it isn’t found.
2. On your phone, turn off Wi-Fi and check that you have mobile data.
   For Tailscale, keep Tailscale connected. For Funnel or a reverse
   proxy with a domain, disconnect Tailscale, so you test the
   connection a visitor would use.
3. Scan the QR code. Or open the address it shows, such as
   `bosh.example.com/away-check`, and enter the code beside it.
4. Keep the page open for about a minute. The phone checks that it
   reached your server, that the certificate is valid, how fast a 10 MB
   download is, and that Bosh counts it as away from home.

The phone and Settings both show the result. **Slow** means people away
can watch, but at lower quality than 1080p: see
[Plan for quality away from home](#plan-for-quality-away-from-home). If no phone reaches Bosh
within two minutes, Settings asks what the phone showed and says what
to do about it. A phone still on Wi-Fi is asked to turn it off and scan
again.

**Not checked** means Bosh couldn’t tell whether the phone was at home:

- If it came through a proxy Bosh doesn’t trust, Bosh names the address.
  [Check that it’s your proxy](#trust-the-proxy), then choose **Trust**.
  Turn off Wi-Fi on the phone and choose **Check again** there. For an
  address on the internet, add it under **Reverse proxies** instead.
- If your proxy didn’t say where the phone is, set it to send the
  phone’s address in `X-Forwarded-For`, then check again.

### Check from home

On a computer or phone at home, choose **Check from this browser**. Bosh
checks that devices at home reach it directly, not out to the internet
and back. It also lists devices that reached Bosh the long way this week,
such as a TV. For your own domain, Bosh shows how to [set up access from
home](#at-home-with-your-domain); for Funnel, it suggests Tailscale on
the TV or the address **On this network**.

If you see **Over Tailscale**, check [how Bosh tells home from away](/docs/integrations/tailscale/#how-bosh-tells-home-from-away).
On Docker’s bridge network, Tailscale devices always count as away.

If Bosh reports an untrusted proxy, [verify its address](#trust-the-proxy)
before choosing **Trust**. Bosh checks again. If both checks ask about the
same proxy, **Trust** is under **Check from away**.

Then share the address with your household. Each person can
[install the web app](/docs/using-bosh/install-the-web-app/) from it.

If a check fails and its fixes don’t help, follow the steps for the
connection that failed, either [mobile data](/docs/troubleshooting/connections/#bosh-works-at-home-but-not-away)
or [home Wi-Fi](/docs/troubleshooting/connections/#bosh-works-away-but-not-at-home).

## Plan for quality away from home

Everyone watching away from home shares your home’s upload speed. With
20 Mbps of upload, two people can watch at 1080p and 8 Mbps at once.

On **Automatic**, Bosh starts at the original quality at home. Away from
home, it can start lower if the same device recently struggled on that
network. Someone on a slow connection can also choose a lower
quality in the player’s **Settings → Quality**, as
[Adjust playback quality](/docs/using-bosh/playback/#adjust-playback-quality)
explains. To watch without relying on the connection,
[download a movie](/docs/using-bosh/watch-offline/) before leaving home.
