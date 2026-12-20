---
title: Watch away from home
description: Give your household one secure address for Bosh that works at home and on the go.
sidebar:
  order: 5
---

You’ll need the owner account and access to the computer running Bosh.
If someone else runs Bosh for you, ask them for the HTTPS address
and whether you need Tailscale.

## Use one address everywhere

Use the same HTTPS address on home Wi-Fi and away. If you switch
addresses, your [installed web app](/docs/using-bosh/install-the-web-app/)
and [offline downloads](/docs/using-bosh/watch-offline/) stay at the
old address. You may also need to set up passkeys and notifications again.

## Choose a way

Start with **Tailscale** if everyone can install it. It keeps Bosh
private to your Tailscale network (your *tailnet*). With either public
option, anyone can reach the sign-in page. Viewers still need an account.

| Option | Who can reach the sign-in page | What you need |
|---|---|---|
| [Tailscale](#tailscale) | People you give access to in Tailscale | Tailscale on the server and each device |
| [Tailscale Funnel](#tailscale-funnel) | Anyone on the internet | Tailscale on the server only |
| [Your own domain](#your-own-domain) | Anyone on the internet | A domain, a router that can forward a port and a public IP address |

Cloudflare Tunnel isn’t covered here. Cloudflare’s terms limit serving
video through its network, and it decrypts everything that passes
through it, passwords included.

## Before you go public

Protect your accounts **before you turn on Funnel or forward a port**.
The sign-in page becomes public as soon as the server starts accepting
connections, even if you haven’t shared the address yet.

- Turn on [two-step sign-in](/docs/managing-your-household/two-step-sign-in/)
  for every administrator account, starting with yours. It can use an
  authenticator app or [your passkeys](/docs/managing-your-household/passkeys/).
  A passkey on its own doesn’t stop someone signing in with your password.
- Ask everyone else with an account to do the same.

## Tailscale

1. Follow [Use Tailscale away from home](/docs/managing-your-server/https/#use-tailscale-away-from-home)
   to give Bosh an HTTPS address with Tailscale Serve.
2. [Trust the proxy](#trust-the-proxy).
3. [Check that it works](#check-that-it-works).

To let a friend in without adding them to your tailnet, share the server
from [Tailscale’s admin console](https://tailscale.com/kb/1084/sharing).
They install Tailscale and accept the invitation.

### At home with Tailscale

Keep Tailscale on when you’re at home. Tailscale usually connects
devices on the same Wi-Fi directly. If it can’t, it uses a relay.

## Tailscale Funnel

Funnel makes your Tailscale address public. Tailscale relays carry
the traffic and limit its bandwidth, so it suits a few people
watching at once.

1. [Set up Tailscale Serve](/docs/managing-your-server/https/#use-tailscale-away-from-home)
   and [protect your accounts](#before-you-go-public). Funnel uses
   the same HTTPS address as Serve.
2. On the server, turn on Funnel.

   ```sh wrap
   tailscale funnel --bg http://127.0.0.1:2674
   ```

   With the [Docker sidecar](/docs/managing-your-server/https/#run-tailscale-in-docker),
   run `docker compose exec tailscale tailscale funnel --bg http://127.0.0.1:2674`
   from your Compose folder instead. If Tailscale says Funnel isn’t on
   for your tailnet, open the link it prints and allow it.
3. Check that Tailscale lists your address under **Available on the internet**.
4. [Trust the proxy](#trust-the-proxy), if you haven’t already.
5. [Check that it works](#check-that-it-works).

To make Bosh private again, run `tailscale funnel reset` (with the
sidecar, `docker compose exec tailscale tailscale funnel reset`), then
[turn Serve back on](/docs/managing-your-server/https/#use-tailscale-away-from-home).

### At home with Funnel

Devices connected to your tailnet can use the same address without
going through Funnel.
Devices without Tailscale go out through Funnel and back, so turn
Tailscale on wherever you can.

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

[Protect your accounts](#before-you-go-public) before opening a port.

1. On your router, reserve a private IP address for the server, such
   as `192.168.1.50`.
2. In your domain’s DNS settings, add an **A** record for
   `bosh.example.com` pointing to your home’s internet address. On
   Cloudflare, choose **DNS only**.
3. On your router, forward TCP port `443` to the server’s private
   address, port `443`. Never forward port `2674`. If the server has a
   firewall, allow connections to port `443` from anywhere.
4. Make sure `http://127.0.0.1:2674` opens Bosh on the server. The
   [Docker and Linux installation examples](/docs/getting-started/install-bosh/)
   already listen there.
5. Set up [Caddy](#caddy), [nginx](#nginx) or [Traefik](#traefik) on the
   server.
6. [Set up access from home](#at-home-with-your-domain) so you can
   open the new address on Wi-Fi.
7. [Trust the proxy](#trust-the-proxy), then [check that it works](#check-that-it-works).

Each example below lets Bosh’s live updates and remote control keep
their connections open and lets uploads, such as a backup to restore,
pass through at full size.

### Caddy

[Install Caddy](https://caddyserver.com/docs/install) and add this site
to your Caddyfile, then reload Caddy. Caddy gets and renews the
certificate itself through port `443`.

```text wrap
bosh.example.com {
    reverse_proxy 127.0.0.1:2674
}
```

If you followed [Use Caddy at home with your own domain](/docs/managing-your-server/https/#with-your-own-domain),
keep your Caddyfile. Change the **A** record to your home’s internet
address, forward the port and allow connections to port `443` from
anywhere, not just your home network.

### nginx

1. Forward TCP port `80` to the server too, and allow it through the
   server’s firewall. Certbot needs it to get and renew the certificate.
2. Install [Certbot](https://certbot.eff.org/) and its nginx plugin, then
   get a certificate.

   ```sh wrap
   sudo certbot certonly --nginx -d bosh.example.com
   ```

3. Add this site to nginx’s configuration, then reload nginx. On nginx
   1.25.1 or later, you can drop `http2` from each `listen` line and add
   `http2 on;` instead.

   ```nginx wrap
   map $http_upgrade $connection_upgrade {
       default upgrade;
       ''      close;
   }

   server {
       listen 443 ssl http2;
       listen [::]:443 ssl http2;
       server_name bosh.example.com;

       ssl_certificate     /etc/letsencrypt/live/bosh.example.com/fullchain.pem;
       ssl_certificate_key /etc/letsencrypt/live/bosh.example.com/privkey.pem;

       client_max_body_size 0;

       location / {
           proxy_pass http://127.0.0.1:2674;
           proxy_http_version 1.1;
           proxy_set_header Host $host;
           proxy_set_header X-Forwarded-For $remote_addr;
           proxy_set_header X-Forwarded-Proto $scheme;
           proxy_set_header X-Forwarded-Host $host;
           proxy_set_header Upgrade $http_upgrade;
           proxy_set_header Connection $connection_upgrade;
           proxy_buffering off;
           proxy_request_buffering off;
           proxy_read_timeout 1h;
       }
   }
   ```

`X-Forwarded-For $remote_addr` replaces any address a viewer sends
with the one nginx sees, so nobody can pretend to be at home.

### Traefik

This example runs Traefik on the server itself, with its settings in
files. Traefik gets and renews the certificate through port `443`.

1. In Traefik’s static configuration (`traefik.yml`), add an entry point
   on port `443`, a certificate resolver and the file with Bosh’s route.
   `readTimeout: 0s` removes Traefik’s one-minute limit on each request,
   which would cut off long streams and large uploads.

   ```yaml wrap
   entryPoints:
     websecure:
       address: ":443"
       transport:
         respondingTimeouts:
           readTimeout: 0s

   certificatesResolvers:
     letsencrypt:
       acme:
         storage: /var/lib/traefik/acme.json
         tlsChallenge: {}

   providers:
     file:
       filename: /etc/traefik/bosh.yml
   ```

2. Create `/etc/traefik/bosh.yml` with Bosh’s route, then restart Traefik.

   ```yaml wrap
   http:
     routers:
       bosh:
         rule: Host(`bosh.example.com`)
         entryPoints: [websecure]
         service: bosh
         tls:
           certResolver: letsencrypt
     services:
       bosh:
         loadBalancer:
           servers:
             - url: http://127.0.0.1:2674
   ```

If you use Traefik’s Docker labels instead, give Bosh the same router and
service as labels. Traefik ignores forwarded addresses from viewers unless
you tell it to trust them.

### At home with your domain

Devices at home need to reach the server directly at the same name.
Choose one of these:

- **Your home’s DNS.** In your router’s local DNS settings, or in a
  DNS server such as Pi-hole, point `bosh.example.com` to the server’s
  private address. Devices at home then connect straight to the server,
  and the certificate still matches because the name is the same.
- **Your router.** Many routers send connections to their own internet
  address back into the home without being asked. Others need it turned
  on, often as *NAT loopback*, *hairpin NAT* or *NAT reflection*.
  Streams then turn around at the router.

Use your home’s DNS if you can. When the router turns connections
around, Bosh may see every device at home as the router, or even as away
from home, and they all share one limit on wrong passwords.

## Trust the proxy

Tailscale Serve, Funnel and each proxy above pass Bosh the address of
every viewer. Bosh uses it only from a proxy you trust. Until you trust
it, every viewer looks like the proxy: viewers from anywhere count as
at home, and they all share one limit on wrong passwords.

1. Open Bosh through its new address. As the owner, go to
   **Settings → Network → Reverse proxies**.
2. Bosh suggests the proxy’s address once a request comes through it.
   For Tailscale Serve, Funnel or a proxy on the same computer as Bosh,
   expect `127.0.0.1` and choose **Trust 127.0.0.1**.
3. Check that the page now says you reach Bosh from your device’s own
   address, through the proxy.

If Bosh runs in Docker and the proxy runs on the host, Bosh may suggest
Docker’s gateway instead. Before you trust it, read
[Identify reverse proxies in Bosh](/docs/managing-your-server/https/#identify-reverse-proxies-in-bosh).
A proxy in its own container or on another computer reaches Bosh from
its own address. Give it a fixed address and trust only that address.

Once you trust `127.0.0.1`, a browser on the server itself that opens
Bosh at `localhost` counts as away from home.

## Plan for quality away from home

Everyone watching away from home shares your home’s upload speed. With
20 Mbps of upload, two people can watch at 1080p and 8 Mbps at once.

On **Automatic**, Bosh starts at the original quality and lowers it when
playback struggles. Someone on a slow connection can also choose a lower
quality in the player’s **Settings → Quality**, as
[Adjust playback quality](/docs/using-bosh/playback/#adjust-playback-quality)
explains. To watch without relying on the connection,
[download a movie](/docs/using-bosh/watch-offline/) before leaving home.

## Check that it works

1. Turn off Wi-Fi on your phone and check that you have mobile data.
2. For **Tailscale Serve**, keep Tailscale connected. For **Funnel**
   or **your own domain**, disconnect Tailscale so you’re testing
   the same connection a visitor would use.
3. Open the full HTTPS address. If you see a certificate warning,
   stop and [check the connection](/docs/troubleshooting/connections/#bosh-works-at-home-but-not-away).
   Otherwise, sign in and play a movie.
4. Turn Wi-Fi back on and open the same address. Play another movie
   to check that you can start a new stream at home.

Then share the address with your household. Each person can
[install the web app](/docs/using-bosh/install-the-web-app/) from it.

If the address won’t open, follow the steps for the connection that
failed, either [mobile data](/docs/troubleshooting/connections/#bosh-works-at-home-but-not-away)
or [home Wi-Fi](/docs/troubleshooting/connections/#bosh-works-away-but-not-at-home).
