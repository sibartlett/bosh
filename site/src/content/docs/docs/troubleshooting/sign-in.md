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

You need to be able to run commands on the computer Bosh runs on. Bosh
must be stopped while a command runs, and starts again afterwards.

## Choose the command

- **You forgot your password**: run `bosh reset-password` with your
  sign-in name. Bosh asks for the new password twice.
- **You lost your phone and your recovery codes**: run
  `bosh reset-two-step` with your sign-in name. It turns off two-step
  sign-in and removes your passkeys, since a lost phone often held one.

Both sign the account out everywhere, including Jellyfin apps and app
passwords. Sign in again afterwards, and turn two-step sign-in back on in
**Account → Sign-in**. If two-step sign-in is required of everyone, Bosh
asks you to set it up before anything else.

## In Docker

From the folder with your `compose.yaml`:

```sh
docker compose stop bosh
docker compose run --rm -it bosh reset-password sam
docker compose start bosh
```

Replace `sam` with your sign-in name, and `reset-password` with
`reset-two-step` if that’s the one you need.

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
