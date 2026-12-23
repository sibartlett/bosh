---
title: Send alerts with Discord
description: Send episode alerts to your own Discord channel or share server alerts with other administrators.
sidebar:
  order: 7.5
---

## Choose who can read the alerts

A webhook is a private address that lets Bosh post to a Discord text
channel. Anyone who can read the channel can see the messages, including
titles you follow. Anyone with the address can post there.

Even in a private channel, the Discord server owner and anyone with
[Administrator permission](https://support.discord.com/hc/en-us/articles/214836687-Discord-Roles-and-Permissions)
can read the alerts. If any of them shouldn’t see the messages,
choose a different Discord server.

- **Personal alerts** belong to the profile you watch with. Choose a
  channel such as `#my-shows` and check who can see it in Discord.
- **Shared server alerts** go to one destination for Bosh administrators.
  Use a separate channel such as `#server-alerts` and restrict it to
  those administrators in Discord. Review channel access whenever
  someone stops managing Bosh.

On a [development build of Bosh](/docs/getting-started/install-bosh/),
open **Account → Notifications → Delivery**. If you see **Set up Discord**,
[create a webhook](#create-a-webhook) for your profile. If you see
**Connected**, check **Discord** under **Your library** for each alert
you want. If Discord is missing or **Paused**, ask a Bosh
administrator about access.

## Make Discord available in Bosh

If **Available to** is already set to **Everyone**, you can leave it
there and [create a webhook for the administrators’ channel](#create-a-webhook).
**Everyone** lets each profile set up a personal webhook. It doesn’t
subscribe anyone to server alerts or change who can read the channel
in Discord.

Changing **Everyone** to **Administrators only** takes effect immediately.
Bosh keeps the saved webhooks for profiles that lose access but cancels
their pending Discord deliveries. If you restore access, those profiles
will receive only future alerts.

1. Sign in as an administrator. If this is your first
   [notification service](/docs/reference/configuration/#notifications)
   for ntfy or Discord, choose **Settings → Connections → Add Discord**.
   Otherwise, open **Settings → Notifications** and look for
   **Add Discord** or the existing **Discord** section.
2. Under **Available to**, choose **Administrators only** or **Everyone**.
   For a new connection, choose **Add**.

Bosh never sends your [personal sign-in and security alerts](/docs/using-bosh/manage-notifications/#check-security-alerts)
to Discord. Administrators can receive a separate warning about
repeated sign-in failures. It includes no names, addresses or device
details.

## Create a webhook

You need **Manage Webhooks** permission in Discord for the channel.
Use a different webhook for each destination so you can replace one
without interrupting the others.

1. In Discord, open **Server Settings → Integrations**. Under
   **Webhooks**, choose [**Create Webhook**](https://support.discord.com/hc/en-us/articles/228383668-Intro-to-Webhooks).
2. Give it a name you’ll recognize, such as **Bosh episodes**.
   Select the text channel you checked and save your changes.
3. Choose **Copy Webhook URL**. Keep the whole address private.
   Paste it into Bosh in one of the two places below.

### Get personal alerts

1. Switch to your viewing profile in Bosh. Open **Account →
   Notifications → Delivery → Set up Discord**.
2. Paste the address into **Discord webhook URL**. Choose **Test**.
   Look for **Notifications are working** in the channel you chose.
3. Choose **Save** and check for **Connected**. Under **Your library**,
   check **Discord** for the alerts you want. For episode alerts,
   [follow a show](/docs/using-bosh/manage-notifications/#follow-a-show).

### Share server alerts

1. As an administrator, open **Settings → Notifications → Discord**.
   Under **Server alerts for administrators**, choose **Set up Discord**.
2. Paste the webhook URL for the administrators’ channel. Choose
   **Test and save**. Check for the test message in that channel
   and **Connected** in Bosh.

If a test fails, check that you used **Copy Webhook URL**. A link to
the channel or a message won’t work. If the test arrives but an
episode alert doesn’t, [check the bell, delivery choices and quiet hours](/docs/using-bosh/manage-notifications/#if-an-alert-is-missing).

## Replace a compromised webhook

1. In **Server Settings → Integrations → Webhooks** in Discord, select
   the exposed webhook and delete it immediately. Disconnecting it
   in Bosh alone leaves the address usable by anyone who copied it.
2. In Bosh, return to the personal or shared destination. Choose
   **Disconnect** and confirm to cancel pending deliveries. **Replace**
   forwards waiting alerts to the new channel. Use it only if
   everyone there should see those alerts.
3. Check the channel’s permissions, [create a fresh webhook](#create-a-webhook)
   and repeat the test and save steps for that destination. Check
   your personal alert choices again if you disconnected your profile.
