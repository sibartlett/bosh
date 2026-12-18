---
title: Set up HTTPS and remote access
description: Give people a secure Bosh address they can use for offline downloads, even on home Wi-Fi.
sidebar:
  order: 4
---

## Choose how to connect

- **At home** — [Use Caddy](#use-caddy-at-home) if you can set a local
  network name and install a trusted certificate on each device.
- **At home and away** — [Use Tailscale](#use-tailscale-away-from-home)
  if you can install it on the server and the devices you watch on.

Both examples use a reverse proxy on the same computer as Bosh. It
accepts HTTPS connections and passes them to Bosh over HTTP. First,
check that `http://127.0.0.1:2674` opens Bosh on that computer.
Keep port `2674` private. Neither option needs port forwarding on your router.

The [Docker and Linux installation examples](/docs/getting-started/install-bosh/)
already limit access to that computer. This also means a TV can’t fetch
a stream directly from Bosh for [casting](/docs/using-bosh/watch-on-tv/).

## Use Caddy at home

1. Reserve an address for the server on your router. In your local DNS
   settings, point `bosh.home.arpa` to that address. Check that another
   computer on your Wi-Fi can look up the name.
2. [Install Caddy](https://caddyserver.com/docs/install) on the server.
   Allow connections to TCP port `443` from your home network.
3. Add this site to your Caddyfile, then start or reload Caddy.

   ```text wrap
   bosh.home.arpa {
       tls internal
       reverse_proxy 127.0.0.1:2674
   }
   ```

4. Get Caddy’s **root certificate** (`pki/authorities/local/root.crt`
   under its data directory) directly from your server. Follow
   [Caddy’s local HTTPS instructions](https://caddyserver.com/docs/automatic-https#local-https)
   to trust it on each device or browser you use. Keep the private key
   on the server.
5. Open `https://bosh.home.arpa` on another device. If the browser
   warns about the certificate, stop and check the name and the trusted
   root. Using the server’s IP address won’t match this certificate.

## Use Tailscale away from home

1. [Install Tailscale](https://tailscale.com/download) on the server
   and your phone. Connect both to the same private network (tailnet).
   Limit access to the server’s HTTPS port to the people who need it.
2. Enable MagicDNS and [HTTPS certificates](https://tailscale.com/docs/how-to/set-up-https-certificates)
   in Tailscale. Choose a machine name you’re comfortable making public.
   Certificate records list the full name, including the tailnet domain.
3. On the server, run `tailscale serve status`. If something already
   uses the HTTPS address, review the [Serve configuration](https://tailscale.com/docs/reference/tailscale-cli/serve)
   before changing it. For an unused address, run the following.

   ```sh wrap
   tailscale serve --bg http://127.0.0.1:2674
   tailscale serve status
   ```

4. Turn off Wi-Fi on your phone, leave Tailscale connected and open the
   HTTPS address Serve printed. Sign in with your Bosh account and
   play a movie. If you can’t reach Bosh, check that both devices are
   online in Tailscale and your phone can reach the server on port `443`.

Use **Serve** for private access. **Funnel** would make Bosh public.
[Signing in with Tailscale](/docs/managing-your-server/single-sign-on/#sign-in-with-tailscale)
is a separate feature that needs a direct connection.

## Identify reverse proxies in Bosh

Bosh sees the proxy’s address for every viewer unless you tell it which
proxy can pass along each viewer’s address. This affects playback quality
and sign-in limits.

Follow these steps for Caddy or another proxy you’ve configured to
replace incoming `X-Forwarded-For` headers. If you use Tailscale Serve,
skip this step. People connecting through Serve may share a sign-in limit.

1. Visit Bosh through the new address. As the owner, open **Settings →
   Network → Reverse proxies**.
2. Verify that the suggested address belongs to your proxy. For Caddy
   on the same computer, expect `127.0.0.1`. With Docker’s default
   network you may see its gateway instead. Only trust that gateway
   if Bosh’s port is published on `127.0.0.1` alone and you trust the
   other software on the host.
3. Choose **Trust** for that address alone. Never trust the whole network.

If the list is read-only, check where Bosh says it was configured.
Reconnect through HTTPS and check the proxy’s last request.

## Try a download

Share the HTTPS address with your household. On the device you’ll take
with you, open that address, [install the web app](/docs/using-bosh/install-the-web-app/)
and [download a movie](/docs/using-bosh/watch-offline/#download-on-this-device).
Disconnect from the network and check that the movie plays.
