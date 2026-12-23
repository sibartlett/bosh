---
title: Set up HTTPS with Nginx Proxy Manager
description: Give Bosh a public address and manage HTTPS in a web browser.
sidebar:
  order: 4.5
---

You’ll install Nginx Proxy Manager 2.17.1 as a new service in Bosh’s
Docker Compose project on Linux. Viewers connect directly to the proxy.
If you manage nginx configuration files on the host,
[use the nginx guide](/docs/integrations/nginx/).
For private access, [use Tailscale Serve](/docs/integrations/tailscale/).

## Prepare the server

This setup needs a public IPv4 address. When Docker forwards IPv6
connections to an IPv4 container, the proxy can see Docker’s private
address in place of the viewer’s. Bosh could then count a remote
viewer as being at home.

1. Start with a [development build of Bosh in Docker](/docs/getting-started/install-bosh/#docker).
   As owner, [protect your accounts](/docs/managing-your-server/away-from-home/#before-you-go-public)
   and [set up your domain](/docs/managing-your-server/away-from-home/#your-own-domain),
   including DNS at home. Replace `bosh.example.com` with your domain.
   Use an **A** record for the Bosh name in both public and home DNS.
   Leave out the **AAAA** record.
2. Reserve TCP ports `80` and `443` for Nginx Proxy Manager. Leave
   port forwarding off until you’ve created its administrator account.
   Never forward the administration port `81` or Bosh’s port `2674`.

## Put both containers on one network

On a [shared Docker network](https://nginxproxymanager.com/advanced-config/),
the proxy can reach Bosh by name. Bosh needs a fixed address for the
proxy so it can recognize it after a restart.

1. In `bosh/deploy/docker`, repeat the three installation `export`
   commands or [save them in .env](/docs/reference/configuration/#with-docker-compose).
   Choose a subnet that doesn’t overlap your home, VPN or Docker
   networks. Here the proxy gets `172.30.42.2` and Docker assigns other
   addresses from the upper half of the subnet.
2. Create `compose.override.yaml` beside Bosh’s `compose.yaml` for the
   [new proxy](https://nginxproxymanager.com/setup/). Merge
   these entries if you already have an override.

   ```yaml wrap
   services:
     bosh:
       networks: [proxy]
     proxy:
       image: jc21/nginx-proxy-manager:2.17.1
       restart: unless-stopped
       ports:
         - "0.0.0.0:80:80"
         - "0.0.0.0:443:443"
         - "127.0.0.1:81:81"
       volumes:
         - proxy-data:/data
         - certificates:/etc/letsencrypt
       networks:
         proxy:
           ipv4_address: 172.30.42.2

   networks:
     proxy:
       ipam:
         config:
           - subnet: 172.30.42.0/24
             ip_range: 172.30.42.128/25

   volumes:
     proxy-data:
     certificates:
   ```

3. Changing networks interrupts playback. When everyone’s finished,
   check and start both services.

   ```sh wrap
   docker compose config --quiet && docker compose up -d
   docker compose ps
   ```

   Check that both services are running. Ports `80` and `443` should
   show `0.0.0.0` only. If you see `[::]`, check the [IPv4 port
   bindings](https://docs.docker.com/engine/network/drivers/bridge/#default-host-binding-address)
   in your override before continuing. Ports `81` and `2674` should
   show `127.0.0.1` only. Keep both volumes private and preserve them
   across updates. They hold your settings and certificate keys.

4. On the server, open `http://127.0.0.1:81`. From another computer,
   use an SSH tunnel instead. Replace `user@server` with your SSH login,
   keep the terminal open and visit `http://127.0.0.1:8081` on that computer.

   ```sh wrap
   ssh -L 8081:127.0.0.1:81 user@server
   ```

5. Enter your name, email and a unique password. Choose **Save**.
   Forward TCP ports `80` and `443` to the same ports on the server
   and allow them through the firewall. Leave both open for renewals.

## Add a proxy host

1. Choose **Hosts → Proxy Hosts → Add Proxy Host**. Under **Domain
   Names**, enter `bosh.example.com` and press Enter.
2. Keep **Scheme** at `http`. Set **Forward Hostname / IP** to `bosh`
   and **Forward Port** to `2674`. Turn on **Websockets Support** for
   remote control. Leave **Cache Assets** off.

   ![The Details tab forwards bosh.example.com to bosh on port 2674 with Websockets Support on.](../../../../assets/docs/nginx-proxy-manager-details.webp)

   Only the private hop to Bosh uses HTTP. Leave the form open.

3. Choose the gear beside **SSL**. Paste this block in **Custom Nginx
   Configuration**. Leave **Custom Locations** empty.

   ```nginx wrap
   location / {
       proxy_pass $forward_scheme://$server:$port;
       proxy_set_header Host $host;
       proxy_set_header X-Forwarded-Host $host;
       proxy_set_header X-Forwarded-Proto $scheme;
       proxy_set_header X-Forwarded-For $realip_remote_addr;
       proxy_set_header X-Real-IP $realip_remote_addr;
       proxy_set_header Upgrade $http_upgrade;
       proxy_set_header Connection $http_connection;
       proxy_buffering off;
       proxy_request_buffering off;
       proxy_read_timeout 1h;
   }
   ```

   This replaces the default route for this host. It uses the destination
   from **Details** and passes the [original connection address](https://nginx.org/en/docs/http/ngx_http_realip_module.html)
   to Bosh in place of any address a viewer supplies. Use this only when
   viewers reach the proxy directly. Keep **Publicly Accessible**.
   This custom route bypasses proxy access lists. Bosh handles sign-in.

## Get a certificate

1. Open **SSL**. For **SSL Certificate**, choose **Request a new
   Certificate** with Let’s Encrypt. If you already have a certificate
   for this name in Nginx Proxy Manager, select it instead.
2. Turn on **Force SSL**. For a new certificate, leave **Use DNS
   Challenge** off so Let’s Encrypt can check the name on port `80`.

   ![The SSL tab requests a new certificate with Force SSL on and Use DNS Challenge off.](../../../../assets/docs/nginx-proxy-manager-ssl.webp)

   **Force SSL** sends visitors who use HTTP to HTTPS.

3. Choose **Save**. Wait for **Online** in **Proxy Hosts** and check
   the expiry date in **Certificates**. Check again before it expires
   to confirm renewal. If you imported your own certificate, replace
   it yourself before it expires.

## Finish in Bosh

1. On another device on home Wi-Fi, open `https://bosh.example.com`.
   Stop if there’s a certificate warning. As owner, open **Settings →
   Network → Reverse proxies**.
2. In `bosh/deploy/docker`, run `docker compose exec proxy hostname -i`.
   Check that both the result and [Bosh’s suggestion](/docs/managing-your-server/away-from-home/#trust-the-proxy)
   match the fixed address you chose for the proxy. Only then choose
   **Trust** for that address (**Trust 172.30.42.2** in this example).
   Never trust the whole subnet.
3. Check that Bosh shows your device’s address through the proxy.
   [Set Bosh’s address](/docs/managing-your-server/away-from-home/#set-boshs-address)
   using **A reverse proxy with a domain**. Enter the domain alone.
4. Under **Settings → Network → Address**, choose **Check from this
   browser** on Wi-Fi. Then choose **Check from a phone** and
   [follow the mobile data check](/docs/managing-your-server/away-from-home/#check-from-away).
   Confirm Bosh counts the phone as away. Play a movie and skip ahead.
5. If you want to check WebSockets, open the same HTTPS address on
   your phone and in another browser. Use the same account and profile
   on both.
   [Use your phone as a remote](/docs/using-bosh/watch-on-tv/#use-your-phone-as-a-remote)
   to start a movie in the other browser. Choose **Pause** on the
   phone and check that playback pauses in the other browser.

## If the connection fails

- **No certificate.** Check that the **A** record points to your public
  IPv4 address, there’s no **AAAA** record and port `80` is reachable.
  Look in `docker compose logs proxy` for the reason
  before requesting another certificate.
- **502 Bad Gateway.** Check `docker compose ps` and the network
  assignments. Inside the proxy, `localhost` points back to the proxy.
  Use the service name `bosh`.
- **Every device has the same address.** Remove the trust entry and
  check for another proxy or a router rewriting connections. Check
  [home DNS](/docs/managing-your-server/away-from-home/#at-home-with-your-domain)
  and repeat both checks before sharing the address.
- **Remote control disconnects.** Check **Websockets Support** and
  the `Upgrade` and `Connection` lines in the gear tab.
