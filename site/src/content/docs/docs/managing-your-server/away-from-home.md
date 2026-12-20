---
title: Watch away from home
description: Give your household one secure address for Bosh that works at home and on the go.
sidebar:
  order: 5
---

Until you set this up, Bosh plays only on your home network. Each way
below gives Bosh one HTTPS address that works both at home and away.

## Use one address everywhere

Give your household a single address and use it on every device, at home
too. The [installed web app](/docs/using-bosh/install-the-web-app/),
[offline downloads](/docs/using-bosh/watch-offline/), passkeys and
notifications all belong to the address they were set up at. If someone
uses a different address at home, they’ll need to install the app,
download movies and add passkeys again there.

Each way below explains how devices at home reach the same address
without sending your movies out to the internet and back.

## Choose a way

| Way | Who can connect | What you need |
|---|---|---|
| [Tailscale](#tailscale) | Devices signed in to your tailnet | Tailscale on the server and on each device |
| [Tailscale Funnel](#tailscale-funnel) | Anyone with the address | Tailscale on the server; a few people watching at once |
| [Your own domain](#your-own-domain) | Anyone with the address | A domain, a router that can forward a port, and a home internet address that others can reach |

Tailscale keeps Bosh off the internet, so start there if everyone can
install it. Funnel and your own domain suit friends and family who
won’t install anything.

Cloudflare Tunnel isn’t covered here. Cloudflare’s terms limit serving
video through its network, and it decrypts everything that passes
through it, passwords included.

## Before you go public

Funnel and your own domain put Bosh’s sign-in page on the internet.
Before you share the address:

- Turn on [two-step sign-in](/docs/managing-your-household/two-step-sign-in/)
  or [add a passkey](/docs/managing-your-household/passkeys/) for every
  administrator account, starting with yours.
- Ask everyone else with an account to do the same.

## Tailscale

1. Follow [Use Tailscale away from home](/docs/managing-your-server/https/#use-tailscale-away-from-home)
   to give Bosh an HTTPS address with Tailscale Serve.
2. [Trust the proxy](#trust-the-proxy) at `127.0.0.1`.
3. [Check that it works](#check-that-it-works).

To let a friend in without adding them to your tailnet, share the server
from [Tailscale’s admin console](https://tailscale.com/kb/1084/sharing).
They install Tailscale and accept the invitation.

### At home with Tailscale

Keep Tailscale on when you’re at home. Devices on the same network
connect to each other directly, so your movies stay on your network.

Bosh counts every device that connects through Tailscale as
away from home, since it can’t tell where the device is. Each profile’s
[away-from-home limits](#choose-quality-away-from-home) apply, and Bosh
checks the connection’s speed before choosing a quality.

## Tailscale Funnel

Funnel makes your Tailscale address public. Tailscale relays carry
the traffic and limit its bandwidth, so it suits a few people
watching at once.

1. Set up [Tailscale](#tailscale) first. Funnel uses the same address.
2. On the server, turn on Funnel.

   ```sh wrap
   tailscale funnel --bg http://127.0.0.1:2674
   ```

   With the [Docker sidecar](/docs/managing-your-server/https/#run-tailscale-in-docker),
   run `docker compose exec tailscale tailscale funnel --bg http://127.0.0.1:2674`
   from your Compose folder instead. If Tailscale says Funnel isn’t on
   for your tailnet, open the link it prints and allow it.
3. Check that Tailscale lists your address under **Available on the internet**.
4. [Trust the proxy](#trust-the-proxy) at `127.0.0.1`, if you haven’t already.
5. [Check that it works](#check-that-it-works).

To make Bosh private again, run `tailscale funnel reset`, then
[turn Serve back on](/docs/managing-your-server/https/#use-tailscale-away-from-home).

### At home with Funnel

Devices with Tailscale turned on reach the address directly. Their
streams don’t go through Funnel and aren’t limited by its bandwidth.
Devices without Tailscale go out through Funnel and back, so turn
Tailscale on wherever you can.

## Your own domain

A reverse proxy on the server accepts HTTPS at your domain and passes
each request to Bosh. These steps use a name like `bosh.example.com`.
Replace it with your own.

### What you need

- **A domain** whose DNS records you can change.
- **A router that can forward a port** to the server.
- **An internet address others can reach.** Compare the internet (WAN)
  address on your router’s status page with the one a site such as
  [icanhazip.com](https://icanhazip.com) shows. If they differ, or the router’s
  address is between `100.64.0.0` and `100.127.255.255`, your provider
  shares it with other customers and port forwarding won’t work. Use
  [Tailscale](#tailscale) or [Funnel](#tailscale-funnel) instead.

If your home’s address changes from time to time, use your router’s
or DNS provider’s dynamic DNS to keep the record up to date.

### Set it up

1. On your router, reserve a private IP address for the server, such
   as `192.168.1.50`.
2. In your domain’s DNS settings, add an **A** record for
   `bosh.example.com` pointing to your home’s internet address. On
   Cloudflare, choose **DNS only**.
3. On your router, forward TCP port `443` to the server’s private
   address, port `443`. Never forward port `2674`.
4. Make sure `http://127.0.0.1:2674` opens Bosh on the server. The
   [Docker and Linux installation examples](/docs/getting-started/install-bosh/)
   already listen there.
5. Set up [Caddy](#caddy), [nginx](#nginx) or [Traefik](#traefik) on the
   server.
6. [Trust the proxy](#trust-the-proxy) at `127.0.0.1`.
7. Set up [the at-home path](#at-home-with-your-domain), then
   [check that it works](#check-that-it-works).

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
address and forward the port.

### nginx

1. Forward TCP port `80` to the server too. Certbot needs it to get and
   renew the certificate.
2. Install [Certbot](https://certbot.eff.org/) and its nginx plugin, then
   get a certificate.

   ```sh wrap
   sudo certbot certonly --nginx -d bosh.example.com
   ```

3. Add this site to nginx’s configuration, then reload nginx. It needs
   nginx 1.25.1 or later.

   ```nginx wrap
   map $http_upgrade $connection_upgrade {
       default upgrade;
       ''      close;
   }

   server {
       listen 443 ssl;
       listen [::]:443 ssl;
       http2 on;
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

   ```yaml wrap
   entryPoints:
     websecure:
       address: ":443"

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

Your home’s DNS is the better choice if your router offers both, as Bosh
then sees each device’s own address at home.

## Trust the proxy

Tailscale Serve, Funnel and each proxy above pass Bosh the address of
every viewer. Bosh uses it only from a proxy you trust. Until you trust
it, every viewer looks like the proxy, which is at home: viewers count
as at home, so away-from-home limits don’t apply, and they all share
one limit on wrong passwords.

1. Open Bosh through its new address. As the owner, go to
   **Settings → Network → Reverse proxies**.
2. Bosh suggests the proxy’s address once a request comes through it.
   For Tailscale Serve, Funnel or a proxy on the same computer as Bosh,
   expect `127.0.0.1` and choose **Trust 127.0.0.1**.
3. Check that the page now says you reach Bosh from your device’s own
   address, through the proxy.

If Bosh runs in Docker and the proxy runs on the host, Bosh may suggest
Docker’s gateway instead. Before you trust it, read
[Identify reverse proxies in Bosh](/docs/managing-your-server/https/#identify-reverse-proxies-in-bosh),
which also covers a proxy on another computer.

Once you trust `127.0.0.1`, a browser on the server itself that opens
Bosh at `localhost` counts as away from home.

## Choose quality away from home

Everyone watching away from home shares your home’s upload speed. With
20 Mbps of upload, two people can watch at 1080p and 8 Mbps at once.
You can limit each profile:

1. Open **Settings → Users**, choose the account, then the profile. For
   your own profiles, open **Account → Profiles**.
2. On the **Can do** tab, under **Playing**, turn **Watch away from home**
   on or off.
3. Under **Best quality away from home**, choose **Original**,
   **1080p, 8 Mbps**, **720p, 4 Mbps** or **480p, 2 Mbps**. It appears
   when **Convert video when a device needs it** is on.

These limits don’t apply to administrators’ profiles. Bosh chooses the quality
for each stream automatically, up to the profile’s limit, and lowers it
if the connection can’t keep up.

## Check that it works

1. On your phone, turn off Wi-Fi and open the address. For Tailscale, keep
   Tailscale connected.
2. Check that the browser shows no certificate warning, then sign in
   and play a movie.
3. Turn Wi-Fi back on, open the same address and play the movie again.

Then share the address with your household. Each person can
[install the web app](/docs/using-bosh/install-the-web-app/) from it.

If the address doesn’t open, [check the connection](/docs/troubleshooting/connections/#bosh-works-at-home-but-not-away).
