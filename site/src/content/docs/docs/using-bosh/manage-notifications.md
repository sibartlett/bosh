---
title: Manage notifications
description: Follow a show to hear when new episodes are ready to watch, and choose where Bosh sends alerts.
sidebar:
  order: 4.5
---

## Follow a show

In development builds, start with the profile you use to watch the show.

1. Open a show and look for **Following** beside its details. If you
   don’t see it, choose **More → Follow**.
2. Open **Account → Notifications** for that profile.
3. Under **Your library**, find **New episodes of shows you follow**.
   Check **Bosh** to see new episodes in the bell. You can also check
   other ways to receive the same alert.

### When Bosh follows a show automatically

Bosh follows shows on **My List** and shows you’ve watched in the
last 60 days. If you [record a series](/docs/using-bosh/live-tv/#record-a-program-or-series),
Bosh also follows the show while at least one of those recordings
matches an episode in your library and hasn’t been canceled.

Removing a show from My List stops Bosh from following it if the list
was the only reason. If you watched an episode yesterday, you’ll still see
**Following** after you remove it. If you chose **Follow** yourself,
that choice lasts until you choose **Stop following**.

Choose **More → Stop following** to stop even if you keep watching or
add the show back to My List. Choose **Follow** to start again.

[Open _Caminandes_ in the demo](/demo/works/caminandes). Alex follows
it automatically after watching an episode. Choose **More → Stop
following**, then **Undo**. Look for **Following** again.

Add [_Short Takes_](/demo/works/short-takes) to **My List** and look
for both shows under **Coming soon** on Home. Open the bell to read
sample alerts. The demo simulates episode arrivals and sends nothing
outside your browser.

## Read your notification history

Open the bell. On a computer, choose **View all notifications**.
On a phone or TV, the bell opens the full list directly.

Choose **Unread** to catch up or **All** to find an older alert.
Opening an alert marks it as read and takes you to what it’s about.
Choose **Mark as unread** to come back to it later. Bosh keeps up to
500 notifications per profile for 30 days.

## Get push notifications on this device

Use a browser that supports web push and open Bosh at its `https://`
address. If you don’t have one, ask the owner to [set up HTTPS](/docs/managing-your-server/https/). On an
iPhone or iPad, [install the Bosh web app](/docs/using-bosh/install-the-web-app/)
and open it from the Home Screen.

1. Open **Account → Notifications** and turn on **Push notifications
   on this browser**. Allow notifications when asked.
2. Under **Your library**, check **Push** for each alert you want.
3. The test goes to every browser with push turned on for this profile
   and to your other connected destinations. Choose **Send a test**.
   When you see **Test queued**, check the bell and your device’s notifications.

An alert for new episodes names the show and how many arrived. Your
device may show it on its lock screen. If the browser has switched to
another profile, the alert gives only the number.

Repeat the first step in each browser where you want alerts. Signing
out turns off push in that browser. So does someone signing in there with a
different account.

To stop push reminders to [collect downloads](/docs/using-bosh/watch-offline/#send-a-movie-to-a-tablet)
on every device that uses this profile, turn off **Notify me when
downloads are ready** in **Downloads**. Other alerts stay on.

## Get alerts by email, ntfy or Discord

An administrator [chooses who can use each service](/docs/reference/configuration/#notifications).
Open **Account → Notifications** to see what’s available to your profile
under **Delivery**. Your choices don’t change shared server alerts.

### Email

1. On your account’s main profile, [verify your email address](/docs/managing-your-household/accounts-and-profiles/#verify-your-email-address).
2. Return to **Account → Notifications**. Under **Email**, check the
   address, choose **Test** and look in your inbox.
3. Under **Your library**, check **Email** for each alert you want.

### ntfy and Discord

Anyone who can read the topic or channel can see your alerts.

- **ntfy** — Choose **Set up ntfy** and check the server address.
  For a private server, [check which login and token to use](/docs/integrations/ntfy/#get-personal-alerts).
  In ntfy, subscribe to your topic on that server. Back in Bosh,
  enter the **Topic** and an **Access token** if needed. Choose **Test**,
  check the topic for the message, then choose **Save**. Under
  **Your library**, check **ntfy** for the alerts you want.
- **Discord** — [Choose a channel, create a webhook and test it](/docs/integrations/discord/).
  If you already have the address, [set up personal alerts](/docs/integrations/discord/#get-personal-alerts).

## Pause notifications every day

In **Account → Notifications → Timing**, turn on
**Pause notifications every day**. Set **From** and **Until**, then check
**Time zone**. Bosh uses the server’s time zone unless you choose another one.

The bell still fills during the pause. Bosh holds routine alerts
outside the app until the pause ends, then sends them together.

## Check security alerts

Your main profile always gets sign-in and security alerts in Bosh,
even during a daily pause. They also go to browsers with push enabled
for that profile and to your verified email address if email alerts
are available. They never go to ntfy or Discord.

If you don’t recognize a sign-in or see a warning about repeated
attempts, [check your sessions and apps](/docs/managing-your-household/accounts-and-profiles/#check-a-sign-in-alert).

## If an alert is missing

You can test the bell with push off in this browser. Bosh still sends
the test to other browsers with push turned on for this profile and
to your other connected destinations.

In **Account → Notifications**, look under **Delivery** and choose
**Test in Bosh** or **Send a test**, whichever you see. Open the bell
and look for **Notifications are working**.

- **No episode alert yet?** Bosh waits 10 minutes after the last
  episode arrives so a whole season can appear in one alert. If a show
  just became available, look for a My List or request alert that
  covers those episodes.
- **Nothing in the bell?** Check **All**, the active profile and the
  **Bosh** box for that alert. For a new episode, you need to follow
  the show when it arrives and still follow it when Bosh sends the
  alert. Bosh only shows episodes your profile can play.
- **In the bell but missing elsewhere?** Check **Pause notifications
  every day** and the box for that destination. Look for a delivery error
  on the alert, then test the destination.
- **No push?** Allow notifications for Bosh in your browser settings
  and check your device’s notification settings. Reopen Bosh and
  check **Push notifications on this browser**. If Bosh couldn’t turn
  it on, open **Downloads** for details. Each profile can receive push
  notifications on up to 10 devices.
- **No email?** Check your spam folder and the verified address in
  **Account → Email**. If **Email** is missing from **Notifications**
  on the main profile, ask your administrator to [check who can receive
  email alerts](/docs/integrations/smtp/#turn-on-email-notifications).
- **No ntfy or Discord message?** Before you choose **Replace** to
  correct a topic, token or webhook, check who can read the topic or
  channel. Bosh sends any alerts still waiting for the old destination
  to the new one. To cancel those deliveries, choose **Disconnect**
  first, then set up the new destination. If you see **Paused**, ask
  your administrator about access. You can still disconnect. If the
  ntfy server changed, set up your topic again.
