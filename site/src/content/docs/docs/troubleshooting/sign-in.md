---
title: Get back into Bosh
description: Reset a forgotten password or get back in if you lost your second step.
sidebar:
  order: 5
---

## How do I recover my account?

If you’ve lost the device you sign in with, try a [recovery code](/docs/managing-your-household/two-step-sign-in/#sign-in-with-a-code)
or a passkey on another device. If you forgot your password or you’re
still locked out, follow the steps for your role.

- **Member.** Ask an administrator for help. In **Settings → Users**,
  they can reset your password or turn off two-step sign-in.
- **Administrator.** Ask the server owner. Only the owner can make
  those changes for an administrator.
- **Owner.** Use the commands below. You’ll need access to the command
  line on the computer running Bosh. Stop the server before running
  either command, then start it again.

If an administrator or the owner gives you a temporary password, sign in
to Bosh in a browser and choose your own password before signing in to
a Jellyfin app again.

## Choose the command

- **You forgot your password**: run `bosh reset-password` with your
  sign-in name. Bosh asks for the new password twice. If you use
  two-step sign-in, you’ll still need your second step or a recovery
  code when you sign in with the new password.
- **You lost your second step and your recovery codes**: run
  `bosh reset-two-step` with your sign-in name. It turns off two-step
  sign-in and removes your passkeys and recovery codes. Your password
  stays the same. After signing in, [set up two-step sign-in again](/docs/managing-your-household/two-step-sign-in/).
  If everyone must use it, Bosh takes you straight to setup.

Both commands sign you out everywhere, including Jellyfin apps, and
revoke your app passwords. [Create new app passwords](/docs/integrations/jellyfin/#use-an-app-password)
for any apps that used them.

In the examples below, replace `sam` with your sign-in name. To reset
two-step sign-in, replace `reset-password` with `reset-two-step`.

## In Docker

From the folder with your `compose.yaml`, repeat the three `export`
commands from [installation](/docs/getting-started/install-bosh/#docker)
with your original values if you’re in a new terminal and don’t
[keep them in `.env`](/docs/reference/configuration/#with-docker-compose).

```sh
docker compose stop bosh
docker compose run --rm -it bosh reset-password sam
docker compose start bosh
```

## On Linux, from a terminal

If you followed the [Linux installation guide](/docs/getting-started/install-bosh/#linux),
press **Ctrl+C** in the terminal running Bosh. From the same folder,
use the same account and data folder to reset your sign-in and restart Bosh.

```sh wrap
./bosh --data-dir "$HOME/bosh-test" reset-password sam
./bosh --data-dir "$HOME/bosh-test" --listen 127.0.0.1:2674
```

## On Linux, as a service

This example assumes the service and user are both named `bosh`.
Use your service’s actual paths for the data folder and executable.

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
nothing. The owner can turn password sign-in back on in
**Settings → Users → Sign-in**. Stop Bosh again before retrying the
command. Once the person has [linked their provider account](/docs/managing-your-server/single-sign-on/#link-an-existing-account),
the owner can turn password sign-in off again.

If you restored a backup with `bosh restore` and haven’t started Bosh
since, the command puts that backup in place first, so run it after the
restore, not before.
