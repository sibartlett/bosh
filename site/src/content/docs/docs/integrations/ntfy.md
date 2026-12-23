---
title: Send alerts with ntfy
description: Keep show updates private and share server alerts with administrators.
sidebar:
  order: 7
---

If your administrator already offers ntfy, start with
[personal alerts](#get-personal-alerts). To set it up for the household,
you’ll need an administrator account on a [development build of Bosh](/docs/getting-started/install-bosh/)
and access to the ntfy server.

A topic is a named stream of messages. Anyone who can read it can
see the alerts, including titles. Bosh controls who can set up alerts.
The ntfy server controls who can read and post to each topic.
ntfy administrators can always read and post to every topic.

## Host a private ntfy server

This example uses ntfy 2.39.0 in Docker with Caddy already running on
the Linux host. Choose who can reach the sign-in page.

- **On the internet**, anyone can reach the sign-in page.
- **At home only**, leave port forwarding off. In the firewall, allow port
  `443` (TCP and UDP) only from your home network, including on IPv6.
  If Caddy already serves public sites, use a separate home-only server
  for this setup.

Point a separate name such as `alerts.example.com` at Caddy. Use
`alerts.home.arpa` if you’re setting up a local certificate without a
domain. Replace `alerts.example.com` throughout with your ntfy name.
Both Bosh and your devices must be able to reach that name and trust
its HTTPS certificate.

**Running Bosh in Docker?** The Bosh container has its own trusted
certificates. Installing Caddy’s root certificate on the host alone
won’t make Bosh trust it. For home-only access, use the [DNS challenge
with your own domain](/docs/integrations/caddy/#at-home-with-your-own-domain)
unless you can keep the root certificate trusted inside the container
when you recreate it.

1. For a new [ntfy installation](https://docs.ntfy.sh/install/), run
   the following on the host. The volume keeps the account database
   across container updates. Keep it private.

   ```sh wrap
   docker run -d --name ntfy --restart unless-stopped \
     -p 127.0.0.1:8088:80 \
     -v ntfy-data:/var/lib/ntfy \
     -e NTFY_BASE_URL=https://alerts.example.com \
     -e NTFY_BEHIND_PROXY=true \
     -e NTFY_AUTH_FILE=/var/lib/ntfy/user.db \
     -e NTFY_AUTH_DEFAULT_ACCESS=deny-all \
     -e NTFY_ENABLE_LOGIN=true \
     binwiederhier/ntfy:v2.39.0 serve
   ```

   On an existing server, check [access control](https://docs.ntfy.sh/config/#access-control)
   first. This setup assumes `auth-default-access: deny-all`. Changing
   the default can interrupt other subscriptions. If other users need
   a more permissive default, consider a separate ntfy server for Bosh.

   Check the [web app settings](https://docs.ntfy.sh/config/#config-options).
   The steps below use the default `web-root` of `/` and require
   `enable-login: true` (`NTFY_ENABLE_LOGIN=true` in Docker). If ntfy
   already works over HTTPS, keep your proxy settings and skip to step 3.

2. Add a separate site for ntfy to the host’s Caddyfile. Keep port
   `8088` private. Choose one setup. Once Caddy has the certificate,
   return here for step 3. Leave Bosh’s own address unchanged.

   - **On the internet** with the [standard Caddy service](/docs/integrations/caddy/#on-the-internet),
     add this block and [validate and reload Caddy](/docs/integrations/caddy/#load-the-caddyfile).

     ```text wrap
     alerts.example.com {
         reverse_proxy 127.0.0.1:8088
     }
     ```

   - **At home with your own domain**, follow the [DNS challenge
     steps](/docs/integrations/caddy/#at-home-with-your-own-domain)
     with the ntfy name and `reverse_proxy 127.0.0.1:8088`. Validate
     with the plugin build and token, then restart Caddy as shown there.
     Skip the standard reload commands.
   - **At home without a domain**, follow the [local certificate
     steps](/docs/integrations/caddy/#at-home-without-a-domain) with a
     name such as `alerts.home.arpa` and `reverse_proxy 127.0.0.1:8088`.
     Install Caddy’s root certificate where Bosh runs and on every
     device that uses ntfy.

3. On home Wi-Fi, open `https://alerts.example.com` with your ntfy
   name in a private window. Look for **Sign in** in the web app.
   If it’s missing, check `enable-login` before continuing.
   Then open `https://alerts.example.com/v1/health` with the same name
   and check that `healthy` is `true`. For home-only access, try the
   health address on mobile data with Wi-Fi and any VPN off. It should
   be unreachable. If it opens, check the firewall and port forwarding
   before continuing.
4. Back on home Wi-Fi, open a private window and visit
   `https://alerts.example.com/maya-shows/json?poll=1`. Expect a
   forbidden response. If you can read the topic without signing in,
   fix the permissions before sending any alerts.

## Give each topic its own permissions

Before creating accounts, list the [access rules](https://docs.ntfy.sh/config/#access-control-list-acl).
Check them again after setup, before sending any alerts.

```sh wrap
docker exec ntfy ntfy access
```

- Under `user *` (anonymous), look for **no access to any (other) topics**.
  If the default allows reading or posting, stop and check the server
  settings first.
- For each topic, check every account, including `user *`, for exact
  names such as `server-alerts` and patterns such as `server-*`. If a
  rule gives someone unintended access, fix it or choose a different
  topic and check again.
- Give readers read-only access (`ro`). Choose an unused publisher name
  for each topic and give it write-only access (`wo`) to that topic
  alone. A [token](https://docs.ntfy.sh/config/#access-tokens) carries
  its account’s permissions. Never put an ntfy administrator token in Bosh.

Stop if a command fails. If a publisher name is taken, choose a new
one and repeat the publisher commands with that name.

1. Create a reader for Maya. Use a different strong password for
   each new account.

   ```sh wrap
   docker exec -it ntfy ntfy user add maya &&
     docker exec ntfy ntfy access maya maya-shows ro
   ```

   Create a publisher for her profile and get its token.

   ```sh wrap
   docker exec -it ntfy ntfy user add bosh-maya &&
     docker exec ntfy ntfy access bosh-maya maya-shows wo &&
     docker exec ntfy ntfy token add bosh-maya
   ```

   Privately give Maya the server address (`https://alerts.example.com`),
   topic name (`maya-shows`), reader login and printed publisher token.
   She’ll use the login to subscribe and the token to let Bosh post.
   Repeat with different names for each profile.

2. For shared alerts, give each Bosh administrator their own reader
   login. If Alex already uses `alex` for personal alerts, skip the
   next command and use that same login for both topics.

   ```sh wrap
   docker exec -it ntfy ntfy user add alex
   ```

   Grant read access to Alex. Repeat for each administrator with
   their own username.

   ```sh wrap
   docker exec ntfy ntfy access alex server-alerts ro
   ```

   Create the shared publisher just once.

   ```sh wrap
   docker exec -it ntfy ntfy user add bosh-server &&
     docker exec ntfy ntfy access bosh-server server-alerts wo &&
     docker exec ntfy ntfy token add bosh-server
   ```

   Keep this token for shared alerts. If someone stops managing Bosh,
   revoke their access to `server-alerts` in ntfy too.

## Add ntfy to Bosh

If ntfy is already connected, open **Settings → Notifications → ntfy**.
If you’re replacing the server, [change the ntfy server](#change-the-ntfy-server)
before turning delivery back on. If you’re keeping it, choose **Everyone**
under **Available to** to let viewers set up personal alerts.

To connect ntfy for the first time, sign in as an administrator.

1. Open **Settings → Connections**. Under **Notifications**, choose
   **Add ntfy**. If Discord is already connected, you’ll find
   **Add ntfy** in **Settings → Notifications** instead.
2. Under **Available to**, choose **Administrators only** or **Everyone**.
   Choose **Everyone** for Maya to set up her own alerts as a viewer.
3. Enter `https://alerts.example.com` under **ntfy server address (HTTPS)**
   and choose **Add**. Use your own server address without a topic,
   path or login. Bosh uses this one server for all profiles.
4. Check that **ntfy** now appears in **Settings → Notifications**.

## Get personal alerts

Ask your administrator for the ntfy server’s HTTPS address, your topic
name, your reader login and the publisher token for that topic.

1. In Bosh, switch to the profile you watch with. Open **Account →
   Notifications → Delivery → Set up ntfy**. Check that the address
   matches the one your administrator gave you. If it differs, stop
   and ask your administrator before entering any credentials.
2. Open that HTTPS address in a new tab. Sign in to ntfy with your
   reader login and subscribe to your topic, such as `maya-shows`.
3. Back in Bosh, enter the name alone under **Topic**. Use 1 to 64 characters.
   Stick to English letters, digits, hyphens and underscores. Paste
   the publisher token into **Access token**. The private server above
   requires it even though the field says optional.
4. Choose **Test** and look for **Notifications are working** in ntfy.
   Choose **Save** and check for **Connected**. Under **Your library**, check **ntfy**
   beside the alerts you want. [Follow a show](/docs/using-bosh/manage-notifications/#follow-a-show)
   to hear about new episodes.

## Share server alerts

1. Have each administrator sign in to ntfy and subscribe to
   `server-alerts`. Check that a viewer’s login can’t read it.
2. In **Settings → Notifications → ntfy**, find **Server alerts for
   administrators** and choose **Set up ntfy**.
3. Enter `server-alerts` and the token for `bosh-server`. Choose
   **Test and save**. Check for the message with the other administrators.

Personal choices don’t change this destination. Account security
alerts never go to ntfy.

## Change the ntfy server

To pause delivery, set **Available to** to **Off**. Bosh keeps saved
topics and tokens but drops queued messages. Turning delivery back on
sends only future alerts. To change one topic, [check pending deliveries
before replacing it](/docs/using-bosh/manage-notifications/#if-an-alert-is-missing).

Changing the server removes **every personal and shared topic and
token from Bosh** and cancels pending sends to the old server. Switching
back won’t restore them.

1. Tell everyone first. Prepare private topics, logins and new tokens
   on the new server.
2. In **Settings → Notifications → ntfy**, enter the new HTTPS address.
   Choose **Save address**, check the warning and confirm.
3. Check that Bosh shows the new address. **Available to** keeps its
   previous setting. If you paused delivery, change **Off** to
   **Administrators only** or **Everyone** to bring back the setup
   buttons. Choose **Everyone** if viewers need to reconnect.
4. Have each person [set up and test personal alerts](#get-personal-alerts)
   on the new server. Repeat the [shared server alert setup and test](#share-server-alerts)
   if you used it. Revoke unused tokens on the old server.

## If a message is missing

- **No setup button or Paused.** Ask the administrator to check
  **Available to** and confirm which profile you’re using.
- **Certificate warning or health page won’t open.** Check that the
  ntfy name points to Caddy from both Bosh and your device. Check the
  [certificate setup](/docs/integrations/caddy/#choose-a-certificate)
  for that name. Resolve any warning before signing in.
- **The health page opens but Bosh can’t connect.** If Bosh runs in
  Docker, check that the container trusts the certificate. After a
  change, choose **Test** beside the saved destination in Bosh. For a
  new topic, test it while setting up [personal alerts](#get-personal-alerts)
  or [shared alerts](#share-server-alerts). Check that the message
  arrives in ntfy.
- **Test fails.** Check the health address from the Bosh server. Bosh
  won’t follow redirects. Check the exact topic and the token’s write
  permission. If you’ve run several tests, wait ten minutes.
- **Test sent but nothing in ntfy.** Check the subscription’s server,
  topic and reader permissions. Look in the ntfy web app first to
  separate delivery from phone notification settings.
- **Tests work but a show is missing.** Check the profile’s bell,
  quiet hours and [delivery settings](/docs/using-bosh/manage-notifications/#if-an-alert-is-missing).
