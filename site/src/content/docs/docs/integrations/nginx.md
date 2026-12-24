---
title: Set up HTTPS with nginx
description: Watch Bosh at your own domain and have Certbot renew the certificate while nginx keeps serving viewers.
---

If you manage proxy hosts in a web interface, follow the
[Nginx Proxy Manager guide](/docs/integrations/nginx-proxy-manager/).

## Prepare the server

This setup puts your sign-in page on the internet. It uses nginx on a
Linux host with systemd. Viewers connect directly to nginx.
Bosh can run on the same host or in Docker.

1. As the owner, [check you can forward ports](/docs/managing-your-server/away-from-home/#what-you-need)
   and [prepare Bosh and your domain](/docs/managing-your-server/away-from-home/#set-it-up).
   Replace `bosh.example.com` throughout with your domain name.
2. Install [nginx](https://nginx.org/en/linux_packages.html) and
   [Certbot](https://certbot.eff.org/instructions?ws=nginx&os=snap).
   Stop after installation. You’ll use Certbot’s **webroot** method,
   which puts a temporary file on the site to prove you control it.
3. If nginx already serves this domain, use its site file throughout.
   For a new site, check that the `http` block in `/etc/nginx/nginx.conf`
   includes `/etc/nginx/conf.d/*.conf` and create `/etc/nginx/conf.d/bosh.conf`.
4. Forward TCP ports `80` and `443` to the same ports on the server.
   Allow both through the firewall. Leave `2674` private.

## Get a certificate

1. Run `sudo mkdir -p /var/www/letsencrypt`. In your site file, add
   or update the `server` block for this domain on port `80`. It serves only the
   [certificate check](https://letsencrypt.org/docs/challenge-types/#http-01-challenge)
   and redirects everything else to HTTPS.

   ```nginx wrap
   server {
       listen 80;
       listen [::]:80;
       server_name bosh.example.com;

       location ^~ /.well-known/acme-challenge/ {
           root /var/www/letsencrypt;
       }
       location / {
           return 301 https://bosh.example.com$request_uri;
       }
   }
   ```

2. Check the file and load it. If nginx isn’t running yet, use
   `start` in place of `reload`. Fix any reported error before continuing.

   ```sh wrap
   sudo nginx -t && sudo systemctl reload nginx
   ```

3. Copy this command, change the domain and follow Certbot’s prompts.
   Note the certificate and key paths. Keep the private key on the server.

   ```sh wrap
   sudo certbot certonly --webroot -w /var/www/letsencrypt -d bosh.example.com
   ```

## Send streams to Bosh

1. In the same site file, put the `map` outside all `server` blocks.
   Add or update the block for this domain on port `443`.
   Use the two paths Certbot printed. Keep the port `80` block for
   renewals. This example uses nginx 1.25.1 or newer. On older
   versions, omit `http2 on;` and add `http2` after `ssl` on both
   `listen` lines.

   ```nginx wrap
   map $http_upgrade $bosh_connection {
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

       location / {
           proxy_pass http://127.0.0.1:2674;
           proxy_http_version 1.1;
           proxy_set_header Host $host;
           proxy_set_header X-Forwarded-For $remote_addr;
           proxy_set_header X-Forwarded-Proto $scheme;
           proxy_set_header X-Forwarded-Host $host;
           proxy_set_header Upgrade $http_upgrade;
           proxy_set_header Connection $bosh_connection;
           proxy_buffering off;
           proxy_request_buffering off;
           proxy_read_timeout 1h;
           client_max_body_size 0;
       }
   }
   ```

2. Check and reload again.

   ```sh wrap
   sudo nginx -t && sudo systemctl reload nginx
   ```

3. On another device on Wi-Fi, open `https://bosh.example.com`.
   Continue only if Bosh opens without a certificate warning.

The [proxy settings](https://nginx.org/en/docs/http/ngx_http_proxy_module.html)
pass streams and uploads through as they arrive. The size setting
removes nginx’s upload limit for backup restores. The
[WebSocket headers](https://nginx.org/en/docs/http/websocket.html)
keep live updates and remote control working.

## Check renewals

1. Have nginx load the new certificate after each renewal. Save this
   script as `/etc/letsencrypt/renewal-hooks/deploy/reload-bosh-nginx`
   as root unless you already have a hook that reloads nginx. If you do,
   skip the `chmod` command below.

   ```sh wrap
   #!/bin/sh
   nginx -t && systemctl reload nginx
   ```

2. Make the script executable and test [automatic renewal](https://eff-certbot.readthedocs.io/en/stable/using.html#renewing-certificates).
   Use the certificate name shown by `sudo certbot certificates`.
   This tests just that certificate and runs its deploy hooks.

   ```sh wrap
   sudo chmod 755 /etc/letsencrypt/renewal-hooks/deploy/reload-bosh-nginx
   sudo certbot renew --cert-name bosh.example.com --dry-run --run-deploy-hooks
   ```

3. Look for a successful renewal and check `systemctl list-timers --all`
   for Certbot’s timer. If there’s no timer, check your installation’s
   scheduled task. Keep port `80` open and the webroot in place.

## Finish in Bosh

1. Check that `X-Forwarded-For` uses `$remote_addr` as above. It replaces
   any address a viewer sends. If you’ve configured nginx to rewrite
   that value from request headers, check your real IP settings before
   trusting nginx.
2. As the owner, open **Settings → Network → Reverse proxies** at
   the HTTPS address. [Verify the proxy](/docs/managing-your-server/away-from-home/#trust-the-proxy)
   before choosing **Trust 127.0.0.1**. If Docker’s gateway appears, it
   has no Trust button. Enter it under **Add an address or network** only
   if Bosh is published on loopback alone and you trust the software on
   the host.
3. Check that Bosh shows your device’s address through nginx.
   [Set Bosh’s address](/docs/managing-your-server/away-from-home/#set-boshs-address)
   using **A reverse proxy with a domain**. Enter the name without
   `https://`.
4. [Check from home and away](/docs/managing-your-server/away-from-home/#check-that-it-works).
   Play a movie and skip ahead. The picture and sound should resume.

## If something goes wrong

- **Certbot can’t verify the name.** Check the public A and AAAA
  records and port `80`. Make sure Certbot’s `-w` path matches nginx’s
  `root`. If nginx can’t load the key, check `sudo certbot certificates`
  for the paths.
- **502 Bad Gateway.** Open `http://127.0.0.1:2674` on the server.
  If it fails, [check Bosh’s startup log](/docs/troubleshooting/logs/#when-bosh-wont-open).
- **Playback stalls or remote control disconnects.** Check that the
  request reaches the same `location /` block as the sign-in page.
  Look for timeouts in `/var/log/nginx/error.log` and check the
  buffering and upgrade settings. If only mobile data is slow,
  [check your upload speed](/docs/managing-your-server/away-from-home/#plan-for-quality-away-from-home).
