---
title: Set up HTTPS with Traefik
description: Use your own domain and let Traefik renew the certificate on port 443.
sidebar:
  order: 3
---

Both examples use Traefik 3 on Linux, facing viewers directly. Anyone
can reach the sign-in page. For private access, [use Tailscale Serve](/docs/integrations/tailscale/).

## Prepare the server

1. As the owner, [check you can forward a port](/docs/managing-your-server/away-from-home/#what-you-need)
   and [prepare Bosh and your domain](/docs/managing-your-server/away-from-home/#set-it-up).
   Replace `bosh.example.com` and `admin@example.com` with your domain
   name and email address in the setup you choose.
2. Reserve TCP port `443` for Traefik. Forward it to the same port on
   the server and allow it through the firewall. Leave it open for
   [certificate renewals](https://doc.traefik.io/traefik/reference/install-configuration/tls/certificate-resolvers/acme/).
   Keep `2674` private.
3. Keep Traefik’s default checks on forwarded addresses. Leave
   `forwardedHeaders.insecure` off and `forwardedHeaders.trustedIPs`
   empty so viewers can’t supply their own address.

## Choose where to run Traefik

- **[In Docker Compose](#run-traefik-in-docker-compose)** alongside Bosh.
  Labels on the Bosh container tell Traefik where to send requests.
  This gives Traefik access to the [Docker socket](https://doc.traefik.io/traefik/reference/install-configuration/providers/docker/),
  which can give it control of the host even with a read-only mount.
- **[On the host](#run-traefik-on-the-host)** with the route in a file.
  Use this for Bosh on Linux or in Docker without giving Traefik
  access to Docker.

## Run Traefik in Docker Compose

[Prepare the server](#prepare-the-server) before starting the containers.

1. Start from the [Docker installation](/docs/getting-started/install-bosh/#docker)
   with Bosh published only on `127.0.0.1`. In `bosh/deploy/docker`,
   repeat the installation’s three `export` commands or
   [save them in .env](/docs/reference/configuration/#with-docker-compose).
2. Pick a subnet that doesn’t overlap your home, VPN or Docker networks.
   This example reserves `172.30.42.2` for Traefik. Docker assigns other
   containers addresses from the upper half of the subnet.
3. Create `compose.override.yaml` beside the supplied `compose.yaml`.
   Merge these entries if you already have an override. Keep the base
   file for Bosh’s build, data and media folders. Use the copy button
   to keep long lines intact, then edit the domain, email and network
   addresses together.

   ```yaml wrap
   services:
     bosh:
       networks: [proxy]
       labels:
         - "traefik.enable=true"
         - "traefik.docker.network=bosh-proxy"
         - "traefik.http.routers.bosh.rule=Host(`bosh.example.com`)"
         - "traefik.http.routers.bosh.entrypoints=websecure"
         - "traefik.http.routers.bosh.tls.certresolver=letsencrypt"
         - "traefik.http.routers.bosh.service=bosh"
         - "traefik.http.services.bosh.loadbalancer.server.port=2674"

     traefik:
       image: traefik:v3.8
       restart: unless-stopped
       command:
         - --providers.docker=true
         - --providers.docker.exposedbydefault=false
         - --entrypoints.websecure.address=:443
         - --entrypoints.websecure.transport.respondingtimeouts.readtimeout=0s
         - --certificatesresolvers.letsencrypt.acme.email=admin@example.com
         - --certificatesresolvers.letsencrypt.acme.storage=/certs/acme.json
         - --certificatesresolvers.letsencrypt.acme.tlschallenge=true
       ports:
         - "443:443"
       volumes:
         - /var/run/docker.sock:/var/run/docker.sock:ro
         - certificates:/certs
       networks:
         proxy:
           ipv4_address: 172.30.42.2

   networks:
     proxy:
       name: bosh-proxy
       ipam:
         config:
           - subnet: 172.30.42.0/24
             ip_range: 172.30.42.128/25

   volumes:
     certificates:
   ```

4. Check the combined files, then start both services. Changing networks
   interrupts playback. Keep the `certificates` volume private and
   preserve it across updates. It holds the certificate and private key.

   ```sh wrap
   docker compose config --quiet && docker compose up -d
   docker compose ps
   docker compose logs traefik
   ```

5. Check that both services are running and only Traefik publishes
   port `443`. [Finish in Bosh](#finish-in-bosh).

## Run Traefik on the host

[Prepare the server](#prepare-the-server) before enabling the route.

1. Use a [Traefik installation](https://doc.traefik.io/traefik/getting-started/install-traefik/)
   that can listen on port `443`. Give its service account a private,
   writable `/var/lib/traefik` directory. Keep any existing `acme.json`
   and set its permissions to `600` so only the account can read and
   write it.
2. Add these settings to the static configuration, usually
   `/etc/traefik/traefik.yml`. Reuse matching entries if you already
   serve other sites. If your file provider already uses a directory,
   keep the `directory` setting and omit `filename`.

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
         email: admin@example.com
         storage: /var/lib/traefik/acme.json
         tlsChallenge: {}

   providers:
     file:
       filename: /etc/traefik/bosh.yml
   ```

3. Save the route in the file named by `filename` (here,
   `/etc/traefik/bosh.yml`). If you use `directory`, save it as
   `bosh.yml` inside that directory.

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

4. Restart Traefik to load the static settings. This interrupts other
   sites on the service. For a systemd service named `traefik`, run
   `sudo systemctl restart traefik`, then `sudo journalctl -u traefik -n 50`
   to check for errors.

## Finish in Bosh

1. On another device on Wi-Fi, open `https://bosh.example.com` without
   a certificate warning. As the owner, go to **Settings → Network →
   Reverse proxies** and [verify the suggested address](/docs/managing-your-server/away-from-home/#trust-the-proxy).

   - With both in Compose, choose **Trust 172.30.42.2** if that’s the
     address you assigned Traefik. Never trust the whole subnet.
   - With Traefik on the host, expect `127.0.0.1`. If Bosh runs in
     Docker, check the [conditions for trusting Docker’s gateway](/docs/managing-your-server/away-from-home/#trust-the-proxy)
     first.

2. Check that Bosh shows your device’s address through Traefik.
   [Set Bosh’s address](/docs/managing-your-server/away-from-home/#set-boshs-address)
   to **A reverse proxy with a domain** using the name alone.
3. [Check both connections](/docs/managing-your-server/away-from-home/#check-that-it-works)
   and play a movie over mobile data.

## If the connection fails

- **Certificate warning.** Stop and check the Traefik logs. Verify
  public DNS and port `443`. If Traefik can’t open `acme.json`, create
  the storage directory if missing, check its owner and permissions,
  then restart Traefik.
- **404 Not Found.** Compare the name you opened with the router’s
  `Host` rule. Check that Traefik can read the labels or route file.
- **502 Bad Gateway.** Check Bosh on `http://127.0.0.1:2674` from the
  host. In Compose, run `docker network inspect bosh-proxy`. Both
  containers should be listed. Inside Traefik, `127.0.0.1` would
  point back to Traefik.
- **Large uploads stop after a minute.** Check the active entry point.
  Both examples remove the [request read timeout](https://doc.traefik.io/traefik/reference/install-configuration/entrypoints/)
  for slow uploads such as a backup restore. This affects all sites
  on that entry point.
