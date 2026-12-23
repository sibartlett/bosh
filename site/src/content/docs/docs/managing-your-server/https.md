---
title: Set up HTTPS
description: Install Caddy or Tailscale Serve to give Bosh a secure address for downloads and passkeys.
sidebar:
  order: 4
---

## Choose how to connect

You’ll need the owner account and access to the server. Both options
below use a reverse proxy. It accepts HTTPS connections and passes
them to Bosh over HTTP.

- For home Wi-Fi, [use Caddy](#use-caddy-at-home).
- To give only your devices access from anywhere, [use Tailscale Serve](#use-tailscale-away-from-home).
- If someone can’t install Tailscale, compare the public options in
  [Watch away from home](/docs/managing-your-server/away-from-home/#choose-a-way)
  before making the sign-in page public.

The [Docker and Linux examples](/docs/getting-started/install-bosh/)
keep Bosh’s port private. That also means a TV can’t fetch a stream
directly from Bosh for [casting](/docs/using-bosh/watch-on-tv/).

## Use Caddy at home

Neither home setup needs port forwarding. Choose based on which
devices you want to connect.

### With your own domain

[Use a DNS challenge with Caddy](/docs/integrations/caddy/#at-home-with-your-own-domain)
for a certificate browsers already trust. You’ll need a DNS provider
with a Caddy plugin. [Prepare the server](/docs/integrations/caddy/#prepare-the-server)
before changing DNS.

### Without a domain

[Use Caddy’s local certificate](/docs/integrations/caddy/#at-home-without-a-domain)
if you can install its root certificate on each device. Start by
[preparing the server](/docs/integrations/caddy/#prepare-the-server).

## Use Tailscale away from home

[Start with Tailscale Serve](/docs/integrations/tailscale/) for a private
HTTPS address. Each viewer needs Tailscale. You can switch to public
access with Funnel later.

### Run Tailscale in Docker

[Add a sidecar](/docs/integrations/tailscale/#run-tailscale-in-docker)
for a separate address just for Bosh. First, [restrict access to port 443](/docs/integrations/tailscale/#allow-only-port-443).

### Run Tailscale on the host

[Use the server’s Tailscale address](/docs/integrations/tailscale/#run-tailscale-on-the-host)
if it’s free, even when Bosh runs in Docker.

### Check remote access

[Check that only your tailnet can connect](/docs/integrations/tailscale/#check-private-access)
before you decide whether to make the address public.

## Identify reverse proxies in Bosh

In **Settings → Network → Reverse proxies**, trust only the address
your proxy connects from. [Verify that address](/docs/managing-your-server/away-from-home/#trust-the-proxy)
before adding it. Then finish setup for [Caddy](/docs/integrations/caddy/#finish-in-bosh)
or [Tailscale](/docs/integrations/tailscale/#set-boshs-address-and-check-playback).

## Try a download

Share the HTTPS address with your household. On the device you’ll take
with you, open that address, [install the web app](/docs/using-bosh/install-the-web-app/)
and [download a movie](/docs/using-bosh/watch-offline/#download-on-this-device).
Disconnect from the network and check that the movie plays.

If the address won’t open, [check the connection](/docs/troubleshooting/connections/).
