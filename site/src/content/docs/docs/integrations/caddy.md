---
title: Set up HTTPS with Caddy
description: Use one secure Bosh address for downloads and passkeys on home Wi-Fi, with the option to watch away from home.
---

## Choose a certificate

Caddy accepts HTTPS requests and passes them to Bosh on the same
computer. Choose a setup, then [prepare the server](#prepare-the-server).

- **At home without a domain**, Caddy issues
  its own certificate. You’ll need to install its root certificate on
  every device. Some TVs won’t let you do that.
- **At home with your own domain**, you
  get a certificate browsers already trust without opening a port on
  your router. Caddy needs access to your DNS provider for renewals.
- **On the internet**, anyone can reach your sign-in
  page. You need a domain and a [public address you can reach](/docs/managing-your-server/away-from-home/#what-you-need).
  If you can’t forward a port, consider [Tailscale](/docs/integrations/tailscale/).

## Prepare the server

1. [Install Bosh](/docs/getting-started/install-bosh/) and create the
   owner account. On the server, check that `http://127.0.0.1:2674`
   opens Bosh. Keep port `2674` private.
2. Reserve a private address for the server on your router, for example
   `192.168.1.50`. For home use, allow TCP port `443` only from the home
   network, including on IPv6. Leave port forwarding off.
3. [Install Caddy](https://caddyserver.com/docs/install) on the host.
   These steps use Caddy 2 with its Linux systemd service, including
   when Bosh runs in Docker. Keep other sites in your Caddyfile.
   Replace the example names and addresses with your own.
4. Choose one setup.

   - [At home without a domain](#at-home-without-a-domain)
   - [At home with your own domain](#at-home-with-your-own-domain)
   - [On the internet](#on-the-internet)

## At home without a domain

1. In your router’s local DNS settings, point `bosh.home.arpa` to
   `192.168.1.50`. Check that another computer on Wi-Fi can look up
   that name.
2. Add this site to `/etc/caddy/Caddyfile`.

   ```text wrap
   bosh.home.arpa {
       tls internal
       reverse_proxy 127.0.0.1:2674
   }
   ```

3. [Load the Caddyfile](#load-the-caddyfile), then install the root
   certificate on each device.

### Install the root certificate

1. Get **only the root certificate** directly from your server.
   For the standard service, it’s at the following path.

   ```text wrap
   /var/lib/caddy/.local/share/caddy/pki/authorities/local/root.crt
   ```

2. Install that certificate as a trusted root on each device you
   manage. [Some browsers have their own trust store](https://caddyserver.com/docs/running#local-https-with-systemd).
   Only trust a root you control. Keep the private key on the server.
3. Open `https://bosh.home.arpa` on Wi-Fi. If it opens without a
   warning, [finish in Bosh](#finish-in-bosh).

## At home with your own domain

1. In your home DNS, point `bosh.example.com` to `192.168.1.50`.
   Keep public DNS for the [DNS challenge](https://caddyserver.com/docs/automatic-https#dns-challenge).
   Caddy proves you control the name by creating a temporary public
   TXT record each time it needs a certificate.
2. [Get Caddy with your DNS plugin](https://caddyserver.com/download).
   This example uses [Cloudflare’s DNS API](https://github.com/caddy-dns/cloudflare).
   Download the Linux build for your processor with
   `dns.providers.cloudflare` and any plugins your other sites need.
   From the download folder,
   replace `caddy_linux_arm64_custom` with the filename you received.
   Check that the second command lists `dns.providers.cloudflare`.

   ```sh wrap
   sudo install -m 755 caddy_linux_arm64_custom /usr/local/bin/caddy-dns
   /usr/local/bin/caddy-dns list-modules
   ```

   Keep this build up to date separately from the packaged version.
3. Create an API token limited to that domain with **Zone Read** and
   **DNS Edit**. On the server, create a root-only file for it.
   If the file exists, skip the first command to keep its contents.

   ```sh wrap
   sudo install -m 600 /dev/null /etc/caddy/bosh-dns.env
   sudoedit /etc/caddy/bosh-dns.env
   ```

   Put `CF_API_TOKEN=your-token` on one line with your actual token.
   Keep the file private and available for renewals.
4. Run `sudo systemctl edit caddy`. For the standard service, add
   these lines to run the plugin build. The empty lines for each
   command clear the old ones. Omit [`--environ`](https://caddyserver.com/docs/command-line#caddy-run)
   so the token stays out of startup logs.

   ```ini wrap
   [Service]
   EnvironmentFile=/etc/caddy/bosh-dns.env
   ExecStart=
   ExecStart=/usr/local/bin/caddy-dns run --config /etc/caddy/Caddyfile
   ExecReload=
   ExecReload=/usr/local/bin/caddy-dns reload --config /etc/caddy/Caddyfile --force
   ```

5. Add this site to `/etc/caddy/Caddyfile`.

   ```text wrap
   bosh.example.com {
       tls {
           dns cloudflare {env.CF_API_TOKEN}
       }
       reverse_proxy 127.0.0.1:2674
   }
   ```

6. Check the file with the plugin build and token. Restart only
   after validation succeeds. The restart loads the new environment
   and briefly interrupts other sites on this service.

   ```sh wrap
   sudo /usr/local/bin/caddy-dns validate --config /etc/caddy/Caddyfile --envfile /etc/caddy/bosh-dns.env
   ```

   ```sh wrap
   sudo systemctl restart caddy
   ```

7. Wait for the certificate, then open `https://bosh.example.com`
   on Wi-Fi and [finish in Bosh](#finish-in-bosh).

## On the internet

1. [Protect your accounts](/docs/managing-your-server/away-from-home/#before-you-go-public)
   before allowing public traffic. If you’re setting up HTTPS for the
   first time, [use an authenticator app](/docs/managing-your-household/two-step-sign-in/#with-an-authenticator-app)
   for your second step. You can add passkeys once HTTPS works.
2. Point the public **A** record for
   `bosh.example.com` to your home’s internet address. On Cloudflare,
   choose **DNS only**. Publish an **AAAA** record only if that IPv6
   address also reaches Caddy.
3. Forward TCP port `443` to port `443` on the server and allow it
   through the firewall. Leave `2674` closed. Set up
   [home DNS for the same name](/docs/managing-your-server/away-from-home/#at-home-with-your-domain).
4. If you already use a DNS challenge for this name, keep that site
   and its token and go to step 5. Otherwise, add this site to
   `/etc/caddy/Caddyfile` and [load it](#load-the-caddyfile).
   Caddy can prove control of the domain over port `443` using the
   [TLS-ALPN challenge](https://caddyserver.com/docs/automatic-https#tls-alpn-challenge).
   Keep the port open for renewals.

   ```text wrap
   bosh.example.com {
       reverse_proxy 127.0.0.1:2674
   }
   ```

5. Open `https://bosh.example.com` and [finish in Bosh](#finish-in-bosh).

## Load the Caddyfile

With the standard service running, check the file before reloading.
If validation fails, fix the reported line first.

```sh wrap
sudo caddy validate --config /etc/caddy/Caddyfile && sudo systemctl reload caddy
```

For `tls internal`, [install the root certificate](#install-the-root-certificate)
before opening Bosh on another device.

## Finish in Bosh

1. Open the new HTTPS address as the owner. In **Settings → Network →
   Reverse proxies**, [verify the proxy](/docs/managing-your-server/away-from-home/#trust-the-proxy)
   before choosing **Trust 127.0.0.1**. If Bosh runs in Docker, it
   may see Docker’s gateway instead, which has no Trust button. Enter
   that address under **Add an address or network** only if Bosh is
   published on loopback alone and you trust the software on the host.
2. Check that Bosh shows your device’s address through the proxy.
   Caddy’s [reverse proxy](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy#defaults)
   sets `X-Forwarded-For` and ignores incoming values by default.
   With Caddy facing viewers directly, leave its `trusted_proxies` unset.
3. Go to **Settings → Network → Address**. If the environment
   sets the address, [update it in Compose](/docs/reference/configuration/#set-boshs-address-with-docker-compose)
   and skip to step 4. Otherwise, if you already have an address,
   choose **Change how it’s reached…**

   Choose **HTTPS at home only** or, for public access, **A reverse
   proxy with a domain**. Enter the name without `https://` and choose
   **Use this address**.

   ![HTTPS at home only selected with bosh.home.arpa as Bosh’s address.](../../../../assets/docs/caddy-home.webp)

   Choose the home option even with a domain if only your Wi-Fi can reach it.

4. On Wi-Fi, choose **Check from this browser**. Sign in on another
   device and play a movie. On mobile data, a home-only address should
   be unreachable. For public access, [check from a phone](/docs/managing-your-server/away-from-home/#check-from-away)
   and play the movie again.

## If Bosh won’t open

- **Certificate warning.** Stop and check the name. Opening the IP
  address won’t match a certificate issued for the name. For a local
  certificate, check the trusted root on that device.
- **No public certificate.** Run `sudo journalctl -u caddy -n 50`.
  For a DNS challenge, check the plugin, token permissions and public
  TXT record. For the public site, check that the public DNS records
  and port `443` lead to Caddy.
- **502 Bad Gateway.** Open `http://127.0.0.1:2674` on the server.
  If that fails, [check Bosh’s startup log](/docs/troubleshooting/logs/#when-bosh-wont-open).
  If only Wi-Fi fails, [check home DNS](/docs/troubleshooting/connections/#bosh-works-away-but-not-at-home).
