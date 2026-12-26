---
title: Sign in with a passkey
description: Use your fingerprint, face or screen lock in place of a password and code.
sidebar:
  order: 5
---

A passkey replaces both your password and your second step when you
sign in to Bosh. It won’t work on a fake sign-in page.

Adding a passkey doesn’t remove your password. If you use two-step
sign-in or the owner has turned off password sign-in, use
[Quick Connect or an app password](/docs/integrations/jellyfin/#choose-a-profile)
to sign in to Jellyfin apps.

## What you need

Passkeys work only when Bosh is open at an HTTPS address with a domain
name, such as `https://bosh.example.com`. They don’t work over plain HTTP
or at an IP address such as `http://192.168.1.20:2674`. To give Bosh an
HTTPS address, see [Set up HTTPS](/docs/managing-your-server/https/).

By default, passkeys work at [Bosh’s address](/docs/managing-your-server/away-from-home/#set-boshs-address).
If the owner has already set it, open Bosh there and [add a passkey](#add-a-passkey).

If Bosh’s address isn’t set yet, the owner can choose where to use passkeys:

1. Open Bosh at its HTTPS address.
2. Open **Settings → Users → Sign-in**.
3. Under **Passkeys belong to**, choose this address.

If you open Bosh at a different address, Bosh tells you which one to use.

## Add a passkey

1. Open **Account → Sign-in** and choose **Add a passkey…** under
   **Passkeys**.
2. Enter your password, and your second step if two-step sign-in is on,
   then choose **Continue**.
3. Your browser asks to make the passkey. Use your fingerprint, face or
   screen lock, or choose another device such as your phone.
4. Name it, so you can tell it apart later, then choose **Save**.

If Bosh says your passkey wasn’t added, remove it from the device’s saved
passwords, then add it again.

The passkey now shows in the list. You can add up to 10, one for each
device you use. Choose **Rename…** or **Remove…** beside one to change it.
Removing it from Bosh doesn’t remove it from the device, so remove it from
the device’s saved passwords too. If your passkeys are your only second
step, the last one stays until you add an authenticator app or another
passkey, or turn two-step sign-in off.

## Sign in

Choose **Sign in with a passkey**. You can also select **Sign-in name**
and choose a saved passkey from your browser’s suggestions. Bosh signs
you in without asking for a password or a code.

If no passkey was used, Bosh says so. Try again, or sign in another way.

## Use it as your second step

With two-step sign-in on, a passkey works in place of the code from your
authenticator app. After your password, choose **Use a passkey instead**.
The same goes for confirming it’s you before changing the server, or
before changing your password.

You can also turn on two-step sign-in with your passkeys alone. See
[Use two-step sign-in](/docs/managing-your-household/two-step-sign-in/).

## If the address changes

Changing Bosh’s address also changes where you can use passkeys, unless
the owner chose a separate address under **Passkeys belong to**.

Passkeys made at the old address stop working. Bosh marks them **Made at
bosh.example.com, so it no longer works** and offers only **Remove…**.
Open Bosh at the new address and add a new passkey. If a passkey was
your only second step, [use a recovery code](/docs/managing-your-household/two-step-sign-in/#sign-in-with-a-code)
to sign in first.

Passkeys people already made stay at the old address instead when [the
server’s environment sets the address](/docs/reference/configuration/#set-boshs-address-with-docker-compose),
or Bosh had no address in between. To move them, the owner opens Bosh at
the new address, goes to **Settings → Users** and changes **Passkeys
belong to**.
