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

Bosh calls this address **Bosh’s address**. You tell Bosh what it is in
**Settings → Network → Address** after you finish the steps for your
option below. A local address such as `http://192.168.1.10:2674`
can still work for a TV if Bosh listens on your home network.
Browsers at that address can’t keep downloads or use passkeys.
With Docker Compose, you can
[set the address in your `.env` file](/docs/reference/configuration/#set-boshs-address-with-docker-compose)
instead.

## Choose a way

Start with **Tailscale** if everyone can install it. It keeps Bosh
private to your Tailscale network (your *tailnet*). With either public
option, anyone can reach the sign-in page. Viewers still need an account.
If you only watch at home, choose **HTTPS at home only**: it gives Bosh a
secure address for installing the app, downloads and passkeys, and
nothing outside your home can reach it.

| Option | Who can reach the sign-in page | What you need |
|---|---|---|
| [Tailscale](#tailscale) | People you give access to in Tailscale | Tailscale on the server and each device |
| [Tailscale Funnel](#tailscale-funnel) | Anyone on the internet | Tailscale on the server only |
| [Your own domain](#your-own-domain) | Anyone on the internet | A domain, a router that can forward a port and a public IP address |
| [HTTPS at home only](#https-at-home-only) | Devices on your home network | A domain or a trusted local certificate |

Cloudflare Tunnel isn’t covered here. Cloudflare’s terms limit serving
video through its network, and it decrypts everything that passes
through it, passwords included.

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

For [Caddy](#caddy), follow its guide from the start. For nginx or
Traefik, [protect your accounts](#before-you-go-public) before opening a port.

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
5. Set up [nginx](#nginx) or [Traefik](#traefik) on the server.
6. [Set up access from home](#at-home-with-your-domain) so you can
   open the new address on Wi-Fi.
7. [Trust the proxy](#trust-the-proxy), [set Bosh’s address](#set-boshs-address)
   choosing **A reverse proxy with a domain**, then
   [check that it works](#check-that-it-works).

Each example below lets Bosh’s live updates and remote control keep
their connections open and lets uploads, such as a backup to restore,
pass through at full size.

### Caddy

[Use Caddy with a public domain](/docs/integrations/caddy/#prepare-the-server)
to get and renew a certificate through port `443`. If you already use
Caddy at home with this domain, you can keep the DNS challenge.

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
Docker’s gateway instead. Trust it only if Bosh’s port is published on
`127.0.0.1` alone and you trust the other software on the host.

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

If the list is read-only, check where Bosh says it was configured.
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

Bosh shows both addresses: Bosh’s address, for everyone at home and
away, and the address **On this network**, for a TV or an app at home.
Make new passkeys at Bosh’s address. Pages opened at the address on this
network link to Bosh’s address wherever downloads or passkeys need it.

If you change the address later, the old one stops working. Installed
apps, downloads, notifications and passkeys made there stay behind, so
Bosh asks first.

## Check that it works

Bosh may offer to set up an address when you first invite someone
outside your household, approve a Jellyfin app or sign in on a phone
at home. Choose **Not now** to leave access as it is.

Once you set an address, **Address health** shows the last daily DNS
check. Bosh also checks when its networks change and every 15 minutes
after a failure, and alerts administrators once the address has failed
for a day. A name that points somewhere else is only a caution, as a proxy
service in front of Bosh may answer there. If DNS finds the name, you still need to check that your
devices can connect. Bosh doesn't look up a **Tailscale** address, which
only devices on your tailnet can find.

In **Settings → Network → Address**, run both checks after setting the
address and whenever you change your router, DNS or proxy. For **HTTPS
at home only**, skip to [Check from home](#check-from-home).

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

### Check from home

On a computer or phone at home, choose **Check from this browser**. Bosh
checks that devices at home reach it directly, not out to the internet
and back. It also lists devices that reached Bosh the long way this week,
such as a TV. For your own domain, Bosh shows how to [set up access from
home](#at-home-with-your-domain); for Funnel, it suggests Tailscale on
the TV or the address **On this network**.

**Over Tailscale** means Bosh couldn’t confirm a [direct connection at
home](/docs/integrations/tailscale/#how-bosh-tells-home-from-away).
If Bosh runs on Docker’s bridge network, it can’t see your home
network. Tailscale devices always count as away, whether Tailscale
runs on the host or in the sidecar. Otherwise, check that the device
is on home Wi-Fi and try again. A relayed connection still counts as away.

If Bosh reports an untrusted proxy, [verify its address](#trust-the-proxy)
before choosing **Trust**. Bosh checks again.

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
