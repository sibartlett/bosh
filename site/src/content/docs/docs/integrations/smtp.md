---
title: Send email from Bosh
description: Connect an outgoing mail server for invitations, verification links and notifications.
sidebar:
  order: 6.75
---

## Get your provider’s settings

As an administrator on a [development build of Bosh](/docs/getting-started/install-bosh/),
you can connect one mail server for everyone. Ask your provider for
its outgoing mail (SMTP) server, port, encryption, username and an
address you’re allowed to send from.

Bosh signs in with a username and password. If your provider requires
an app password, create one just for Bosh. Keep it private.

- **Gmail** — If your account allows [Google app passwords](https://support.google.com/accounts/answer/185833),
  turn on **2-Step Verification** and create one. Use `smtp.gmail.com`,
  **STARTTLS**, port **587** and your full email address as the username.
  Changing your Google password revokes the app password.
- **iCloud Mail** — With two-factor authentication on, [generate an
  app-specific password](https://support.apple.com/en-us/102654).
  Use [Apple’s outgoing server](https://support.apple.com/en-us/102525),
  `smtp.mail.me.com`, **STARTTLS**, port **587** and your full iCloud
  Mail address as the username.

If your provider only allows sign-in through a browser, ask for a
mail service that supports SMTP with a password.

## Connect in Settings

1. Open **Settings → Connections → Set up email**.
2. Enter the **SMTP server** name without a protocol or port.
   Set **Encryption** and **Port** together. **STARTTLS** usually
   uses **587**. **TLS** encrypts from the start and usually uses **465**.
3. Enter the **From address**, **Username** and **Password**, then
   choose **Test and save**. Check the server and sender Bosh shows.

Bosh encrypts the saved sign-in details and hides them. Under **Manage mail server**,
**Test connection** checks sign-in again. Neither test sends an email
or confirms that the provider accepts your sender address.
[Check delivery](#check-delivery) with your own inbox.

To change a saved connection, choose **Replace…** and enter both
sign-in fields again. Bosh keeps using the old server until the new
one passes the test. **Disconnect…** removes the saved credentials
and stops mail. People keep their notification preferences.

## Connect with Docker Compose

To set the server at startup instead, add these four settings to
[the Compose `.env` file](/docs/reference/configuration/#with-docker-compose).
Replace the examples with your provider’s values.

```sh wrap
BOSH_SMTP_HOST=smtp.example.com
BOSH_SMTP_FROM=bosh@example.com
BOSH_SMTP_USERNAME=bosh@example.com
BOSH_SMTP_PASSWORD='your app password'
```

Bosh uses STARTTLS on port 587. For TLS from the start, add
`BOSH_SMTP_ENCRYPTION=tls`, which uses port 465. For a different port,
set `BOSH_SMTP_PORT`.

`docker compose config` prints the password. To keep it out of the
output, replace `BOSH_SMTP_PASSWORD` with `BOSH_SMTP_PASSWORD_FILE`
and use [a Docker secret](https://github.com/sibartlett/bosh/blob/main/deploy/docker/README.md#the-mail-server).

1. Run `docker compose up -d` from your Compose folder. If a required
   value is missing, Bosh won’t start. [Check the startup log](/docs/troubleshooting/logs/#when-bosh-wont-open).
2. Open **Settings → Connections → Manage mail server**. Look for the
   note that the environment sets it. Choose **Test connection** to
   check sign-in.

After changing your Compose settings, run `docker compose up -d` again.
If you changed only the contents of a secret file, run
`docker compose up -d --force-recreate bosh` instead. This restarts
Bosh so it reads the new sign-in details. Choose **Test connection** again.

To [use a previously saved server](/docs/reference/configuration/#docker-compose-settings),
remove all the `BOSH_SMTP_` variables and run `docker compose up -d`.

## Check delivery

Invitations and verification links work even when email notifications
are off. You can check delivery without changing who gets alerts.

If your address is verified and email notifications are available to
you, [send yourself a test email](#send-a-test-email). If you only
use email for invitations, ask the next person you [invite by email](#send-an-invitation)
to confirm they received it.

If you haven’t verified your address yet, check delivery with a
verification link.

1. Ask the owner to [set Bosh’s HTTPS address](/docs/managing-your-server/away-from-home/#set-boshs-address).
   Bosh uses it for verification links, even at home.
2. On your main profile, open **Account → Email** and [verify your
   address](/docs/managing-your-household/accounts-and-profiles/#verify-your-email-address).
   Open the newest message, choose **Verify email** and look for
   **Verified** back in Bosh.

## Send an invitation

[Invite someone by email](/docs/managing-your-household/accounts-and-profiles/#invite-someone-to-the-server)
from **Settings → Users**. The invitation guide covers who can join
and which address Bosh uses for the link.

**Invitation sent** means the mail server accepted the message. Check
with the recipient before trying again. They’ll verify their address
separately after joining.

## Turn on email notifications

As an administrator, open **Settings → Connections**. If you see
**Set up email**, [connect a mail server](#connect-in-settings) first.
Then open **Manage mail server → Notification settings** and check
**Available to**.

- If email is already on, leave the setting as it is to [test delivery](#send-a-test-email).
  Changing **Everyone** to **Administrators only** cancels members’
  queued email alerts.
- If it’s **Off** (the default), decide who should receive security
  alerts. Bosh sends them automatically to verified addresses in the
  group you choose. To offer email alerts, select **Administrators
  only** or **Everyone**.

### Send a test email

1. On your main profile, open **Account → Notifications**. Under
   **Email**, check the address. If you see **Manage account email**
   without **Test**, follow that link to [verify your address](/docs/managing-your-household/accounts-and-profiles/#verify-your-email-address),
   then return to **Notifications**.
2. Choose **Test** under **Email** and check your inbox.

To get library alerts too, [choose which alerts to receive](/docs/using-bosh/manage-notifications/#email)
under **Your library**. Each person makes their own choices.

## If mail doesn’t arrive

- **Connection failed.** Check the server name, port and encryption.
  Bosh needs a valid certificate for that name. For a refused sign-in,
  check that SMTP is allowed and the app password is still valid.
  After five tests in a minute, wait a minute before trying again.
- **Sign-in works, but sending fails.** Check the **From address**
  against the senders your provider allows and check its sending limits.
- **Message accepted, inbox empty.** Check the recipient address,
  spam folder and any rejection message in the sender’s inbox.
  For a missing verification link, choose **Send another link** and
  use only the newest one.
- **Only alerts are missing.** Check who can receive email, the main
  profile’s verified address and [quiet hours and delivery errors](/docs/using-bosh/manage-notifications/#if-an-alert-is-missing).
