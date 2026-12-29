---
title: Back up and restore Bosh
description: Keep a copy of your accounts, libraries, settings and watch history in case the server fails.
sidebar:
  order: 8
---

## Choose what to protect

As an administrator, open **Settings → Backups**. Bosh backs up its
database and uploaded files such as custom artwork and subtitles.
Back up your movies, TV shows and Live TV recordings separately.
Bosh can fetch downloaded artwork and rebuild previews.

Under **The server’s keys**, choose **Set a passphrase** to include the
server’s identity and the keys that protect connection passwords,
two-step sign-in and [personal keys synced by Moonfin](/docs/integrations/jellyfin/#personal-keys-in-moonfin).
Use at least 12 characters. Store the passphrase in a
password manager. If you change it, keep the old one for older backups.

Backups include encrypted Moonfin keys even without a passphrase.
Restoring an older backup with the matching server keys can bring back
a key someone removed later.

The passphrase protects the server’s keys only. Treat the whole backup as private.

## Make a backup

1. Under **When**, check the daily backup time in the server’s time zone.
2. Under **Where**, check the destination. Bosh uses the `backups`
   folder inside its data folder by default. To use a different drive,
   create a writable folder there, enter its full path on the server
   and choose **Save**.
3. Choose **Back up now**. Wait for **Backed up and checked**.
4. Under **Backups to restore**, check the date and look for **With keys**
   if you set a passphrase. Check for any uploads Bosh left out because
   of the 2 GB limit. Copy those separately.
5. Copy the finished `.backup` file to a private location on another device.

If the backup fails, check that the destination is mounted, has space
and is writable by Bosh. Changing the destination leaves earlier backups
in the old folder.

If **Where** says `BOSH_BACKUP_DIR` sets the folder, change it
[with the rest of your deployment](/docs/reference/configuration/#set-the-backups-folder-with-docker-compose).

If a backup is marked **Damaged**, read the reason below it and try
another copy. If backups run at the wrong time, check **Settings → Server**.
When Bosh no longer recognizes a saved time zone, it shows the old name
and uses the computer’s time zone. Choose another, or
**Use the server's own** to keep the computer’s.

## Restore on the same server

:::caution[Before you replace the current data]
Restoring interrupts playback, signs everyone out and replaces changes
since the backup, including new accounts and watch history. Bosh first
backs up the current state. Your media files stay where they are.
:::

1. In **Settings → Backups**, choose **Restore** beside the date you want,
   or **Restore from a file** to select a copy from another device.
2. Wait for Bosh to check the file. Verify the date, account count and
   libraries. If prompted, enter the passphrase you used for that backup.
3. Review what will change, then confirm the replacement. Wait for
   Bosh to restart.

## Restore on a new server

1. [Install Bosh](/docs/getting-started/install-bosh/) with an empty
   data folder. Start with the same build that made the backup if you can.
2. Open the setup link and choose **Restore it from a backup** before
   creating an owner account.
3. Enter the new server’s setup code, select the backup file and choose
   **Check the backup**. Review the details, enter the backup passphrase
   if prompted and confirm the restore.

## Check the restored server

If Bosh asks you to restart the server, do that to finish the restore.
Sign in with an account and password from the date of the backup.
Check a list and play a movie. If you moved your media, [update the library
folders](/docs/managing-your-server/libraries/) to point to the new locations.

If the original keys are missing, reconnect your services, pair devices
and ask everyone to set up two-step sign-in again. Bosh can’t read
or replace saved Moonfin keys without the original server key.
If you can’t recover it, ask each affected viewer to open Moonfin’s
**Settings Sync**. Reset the device type where the key was saved before
saving again. If the key was saved under **Global**, resetting it
clears all four sets of settings.

Check the backup schedule and make sure the next backup includes the keys.
