---
title: Use two-step sign-in
description: Use an authenticator app or a passkey to protect your account if someone learns your password.
sidebar:
  order: 4
---

## Turn it on

Choose an authenticator app or [use your passkeys instead](#with-your-passkeys-instead).
You’ll need your Bosh password for either option. If you sign in only
through single sign-on, use your provider’s own second step.

### With an authenticator app

1. Open **Account → Sign-in** and choose **Turn on…** under **Two-step sign-in**.
   If Bosh offers a choice, select **An authenticator app**, then **Continue**.
2. Scan the code with an app such as 1Password, Google Authenticator or
   Aegis. If you’re using Bosh on your phone, choose **Open in your
   authenticator app** or copy the key and paste it into the app.
3. Enter your password and the 6-digit code your app shows, then choose
   **Check the code**.
4. Keep the ten recovery codes Bosh shows. Copy them into your password
   manager, or choose **Print**. Bosh shows them only once.

Two-step sign-in now shows **On**. The next time you sign in, Bosh asks
for the code from your app after your password.

### With your passkeys instead

If you haven’t already, [add a passkey](/docs/managing-your-household/passkeys/#add-a-passkey)
before turning on two-step sign-in.

1. Open **Account → Sign-in** and choose **Turn on…** under **Two-step sign-in**.
   Select **Your passkeys**, then **Continue**.
2. Enter your password, then choose **Continue** and use one of your
   passkeys.
3. Save the ten recovery codes in your password manager or choose **Print**.
   Bosh shows them only once.

To add an app later, choose **Add an authenticator app…**.

## Sign in with a code

After your password, enter the code your authenticator app shows for
Bosh and choose **Continue**. Codes change every 30 seconds, so if one
doesn’t work, wait for the next one.

With passkeys, choose **Use a passkey instead**, or **Use your passkey**
if you have no app.

If your phone isn’t with you, choose **Use a recovery code** and enter one
of your recovery codes. Each works once. Bosh then says how many you have
left. Make new ones in **Account → Sign-in** before they run out.

Jellyfin apps can’t ask for your second step. Sign in with
[Quick Connect](/docs/integrations/jellyfin/#use-quick-connect) or
[make an app password](/docs/integrations/jellyfin/#use-an-app-password).

## Move to a new phone

1. In **Account → Sign-in**, choose **Move to another app…**.
2. Enter your password and a code from your current app, or a recovery
   code.
3. Scan the new code with the app on your new phone, then enter the code
   it shows and choose **Check the code**.

Only the new app’s codes work after that. Your recovery codes still work.

## If your app stopped working

After 100 wrong codes in a row, Bosh stops accepting your app’s codes.
That only happens after someone entered your password, so they may know
it. Sign in with a recovery code, change your password in
**Account → Sign-in**, then choose **Set up your app again…**.

If you’ve lost your devices and your recovery codes, follow the steps for
your role in [Get back into Bosh](/docs/troubleshooting/sign-in/). Once
two-step sign-in is off, sign in with your password and set it up again.

## Require it of everyone

Administrators can require two-step sign-in once their own is on.

1. Open **Settings → Users → Sign-in**. **Two-step sign-in** shows how
   many accounts with a password have a second step. Choose
   **See who doesn’t** to list the others.
2. Turn on **Require it of everyone**. Before you confirm, Bosh names
   who will be signed out and shows how many accounts will start using
   passkeys as their second step.

People without a second step are signed out everywhere, including their
Jellyfin apps. At their next sign-in, Bosh asks them to set up an
authenticator app, or a passkey where passkeys work, before anything else.
People with a passkey already aren’t signed out: their passkeys become
their second step, and Bosh shows them ten recovery codes at their next
sign-in. If the connection drops before the codes show, Bosh says so, and they
make new ones in **Account → Sign-in** with **New recovery codes…**.

To turn it off for someone who lost their devices and recovery codes, open
their account in **Settings → Users**, then choose **Turn off…** beside
**Two-step sign-in**. They’re signed out everywhere. Their passkeys still
sign them in, unless you tick **Also remove their passkeys**, for when a
device with one was lost too. While two-step sign-in is required, their
passkeys are always removed, and they set it up again at their next
sign-in.
