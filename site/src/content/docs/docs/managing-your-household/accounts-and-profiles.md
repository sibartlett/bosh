---
title: Invite someone or add a profile
description: Give someone their own sign-in or let them watch on your account.
sidebar:
  order: 1
---

## Choose between an account and a profile

Alex wants to share a library with a friend who lives across town. An
**account** gives the friend their own sign-in.

Alex’s daughter Maya watches on the family TV. A **profile** lets her
choose her picture on the TV and keep her own watch history, playlists
and **My List**. Alex signs in once for the household.

## Invite someone to the server

Administrators can invite members. Only the owner can invite another
administrator. If your friend lives elsewhere, first check that they can
[reach Bosh away from home](/docs/managing-your-server/away-from-home/).

1. Go to **Settings → Users → Invite someone**.
2. Choose **Member** for someone who just wants to watch. Administrators
   can change server settings and see every library and rating.
3. Choose the libraries they can use, set any age limit and check when
   the invitation expires.
4. Choose how to share the invitation.
   - **Copy a link.** Leave the email address blank if you see it. Choose
     **Make the invitation**, then **Copy**. Send the link privately.
     Bosh only shows it once.
   - **Send by email** (development builds). Check whether your friend
     needs to be on your home network or connected through Tailscale.
     Enter one address and choose **Send invitation**.

If **Email address (optional)** is missing, check two settings.

1. In **Settings → Connections**, look for **Manage mail server**. If you
   see **Set up email**, [connect an outgoing mail server](/docs/reference/configuration/#mail-server).
2. In **Settings → Network → Address**, check which address Bosh can
   put in the link. It uses Bosh’s HTTPS address or, if none is set, the
   address **On this network**. If neither appears, ask the owner to
   [set up HTTPS](/docs/managing-your-server/away-from-home/#choose-a-way).
   If HTTPS already works, the owner can [set Bosh’s address](/docs/managing-your-server/away-from-home/#set-boshs-address).

**Invitation sent** means the mail server accepted the message. Look in
**Settings → Users → Invitations** to see whether your friend has joined.
You can see the original address only while the invitation is waiting.

If sending fails, choose **Try again** on the same page or copy the link.
At the send limit, wait a minute before trying again. If Bosh can’t tell
whether the message went through, check with your friend first.

The email link fills in the original address, so avoid forwarding it.
Your friend can edit or clear it before creating their account. A copied
link leaves it blank. They [verify their address separately](#verify-your-email-address).
Verification needs Bosh’s HTTPS address even for someone at home.

Each link works once. If [password sign-in is off](/docs/managing-your-server/single-sign-on/#turn-off-password-sign-in),
the person you invite must join through your sign-in provider.

If the link expires or your friend sees a message that a different
version of Bosh made the invitation, make a new one.
If you lose the link, withdraw the old invitation first.

## Make an account with a password

With password sign-in on, an administrator can open **Settings → Users →
Make an account with a password**. Choose a sign-in name. In development
builds you can also enter the person’s email address. Only they can
verify it. Choose **Make the account** and give them the sign-in name
and temporary password privately. They’ll choose a new password when
they sign in.

## Verify your email address

In development builds, open **Account → Email** on your main profile.
Email doesn’t let you sign in or recover a password. If an address is
already pending, skip to step 3. If you have the message, go to step 4.

1. Choose **Add email address** or **Change address** and enter the address.
2. Choose **Send verification link** or, if Bosh can’t send mail yet,
   **Save address**. Confirm the change with your password or sign-in
   provider. If you return from your provider, repeat the change within
   two minutes. Complete the second step if asked.
3. If you saved an address without sending a link, wait until the owner
   has set [Bosh’s HTTPS address](/docs/managing-your-server/https/) and
   an administrator has connected a [mail server](/docs/reference/configuration/#mail-server).
   Return to **Account → Email** and choose **Send verification link**.
4. Open the newest message, sign in to the same account if asked and
   choose **Verify email**. Look for **Verified** beside the address.

A link works once and expires after 24 hours. If it expires or doesn’t
arrive, check the address and your spam folder, then choose **Send
another link**. If sending failed, wait a minute and choose **Try again**.

Your verified address stays active until you verify its replacement.
**Discard pending address** keeps the old one. **Remove both addresses**
stops email and invalidates the pending link. With just one address,
choose **Remove address**.

Invitations and verification links work with email notifications off.
For alerts, an administrator must [offer email notifications](/docs/reference/configuration/#notifications).
Once you’ve verified your address, [choose alerts on your main profile](/docs/using-bosh/lists-and-playlists/#hear-about-new-episodes).

## Add a profile to your account

1. From your account’s main profile, select your profile picture and
   choose **Account → Profiles → Add a profile**.
2. Enter a name and choose **Add, then set limits**.
3. [Choose libraries and an age limit](/docs/managing-your-household/viewing-limits/)
   before handing over the remote. A new profile starts with the main
   profile’s viewing limits, which may allow every title.

Open the profile menu and switch to the new profile. Check that its Home
page shows the titles you expect.
[Try switching between Alex and Maya in the demo](/demo/). The demo uses
sample profiles and doesn’t send invitations. In **Account → Profile**,
change a name or subtitle preference, then switch profiles to see which
settings belong to each person.

## Protect a profile with a PIN

On your main profile, go to **Account → Profile → PIN** and choose
**Set a PIN**. Protect any other profile with wider access, too. Without
a PIN, anyone using the TV can switch to it.

The main profile can switch to any other profile without entering a PIN.
Alex switches to Maya’s profile before handing her the remote.

## Check a sign-in alert

In development builds, Bosh alerts your main profile when a new browser
or app signs in. Open the bell and choose the alert to see your sessions
or apps. A browser can look new after you clear its cookies, end its
session from another device or go 90 days without using it. A warning about too
many attempts means someone tried the wrong password or code repeatedly.
It doesn’t mean they got in.

From your main profile, open **Account → Sessions** to check browsers
and **Account → Apps and devices** to check apps. If you don’t recognize
a browser, choose **Sign out** beside it and check that it disappears.
If someone else may know your password, change it in **Account → Sign-in**
and [set up two-step sign-in](/docs/managing-your-household/two-step-sign-in/).
