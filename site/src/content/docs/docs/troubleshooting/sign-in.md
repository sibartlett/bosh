---
title: Get back into Bosh
description: Reset a forgotten password or a lost second step from the server's computer.
sidebar:
  order: 5
---

Most people get back in through an administrator. In **Settings → Users**,
an administrator can set a new password for someone, or turn off their
two-step sign-in after a lost phone. Use the commands on this page when no
administrator can help: you’re the owner, or the only administrator, and
you can’t sign in yourself.

You’ll need access to the command line on the computer running Bosh.
Stop the server before running either command, then start it again.

## Choose the command

- **You forgot your password**: run `bosh reset-password` with your
  sign-in name. Bosh asks for the new password twice. If you use
  two-step sign-in, you’ll still need your second step or a recovery
  code when you sign in with the new password.
- **You lost your phone and your recovery codes**: run
  `bosh reset-two-step` with your sign-in name. It turns off two-step
  sign-in and removes your passkeys and recovery codes. Your password
  stays the same. After signing in, [set up two-step sign-in again](/docs/managing-your-household/two-step-sign-in/).
  If everyone must use it, Bosh takes you straight to setup.

Both commands sign you out everywhere, including Jellyfin apps, and
revoke your app passwords. [Create new app passwords](/docs/reference/devices/#jellyfin-apps)
for any apps that used them.

In the examples below, replace `sam` with your sign-in name. To reset
two-step sign-in, replace `reset-password` with `reset-two-step`.

## In Docker

Run these commands from the folder with your `compose.yaml`.

```sh
docker compose stop bosh
docker compose run --rm -it bosh reset-password sam
docker compose start bosh
```

## On Linux, as a service

```sh
sudo systemctl stop bosh
sudo -u bosh BOSH_DATA_DIR=/var/lib/bosh /usr/local/bin/bosh reset-password sam
sudo systemctl start bosh
```

## Check it worked

The command says what it changed, for example
“Set a new password for sam, and signed it out everywhere.” Open Bosh and
sign in.

If it says **Bosh is running on this data folder**, the server is still
running: stop it first. If it says **no account signs in as**, check the
sign-in name in the message. It isn’t your display name.

If password sign-in is turned off, the command says so: the owner’s
password then works only on the home network. Away from home, sign in
through your [single sign-on provider](/docs/managing-your-server/single-sign-on/).

While password sign-in is off, `bosh reset-two-step` refuses to reset
someone who would then sign in only with a password, and changes
nothing. Turn password
sign-in back on in **Settings → Users → Sign-in** and run it again. Turn
it off once they’ve linked their account to your provider in
**Account → Sign-in**.

If you restored a backup with `bosh restore` and haven’t started Bosh
since, the command puts that backup in place first, so run it after the
restore, not before.
