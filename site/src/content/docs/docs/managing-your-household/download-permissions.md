---
title: Choose who can download
description: Let a profile keep movies on a family tablet and decide who can send them there.
sidebar:
  order: 3
---

## Allow downloads on one device

Alex wants Maya to download movies on the family tablet without filling
up the other devices on the account.

1. Open Bosh on the tablet and sign in to the family account. On an iPad,
   [install the web app](/docs/using-bosh/install-the-web-app/) and open
   it from the Home Screen so Bosh can list it as a download device.
2. From the main profile, go to **Account → Profiles**, select Maya and
   choose **Can do → Downloads**.
3. Choose **Only these devices** and select the tablet. New devices
   won’t be included. Choose **Any device** to include them or **Off**
   to prevent downloads.

![Only the iPad running the Bosh app is selected. The iPhones and Swiftfin are unchecked.](../../../../assets/docs/download-permissions.webp)

If the tablet is missing, check that you opened Bosh on it with the
same account. If downloads are off for everyone on that account, ask an
administrator to open **Settings → Users**, select the main profile
and check **Can do → Downloads**.

### Allow downloads in Moonfin

For [downloads in Moonfin](/docs/integrations/jellyfin/#download-a-smaller-copy-in-moonfin),
sign in to the app with Maya’s profile on the device she’ll use. Follow
steps 2 and 3 and select the Moonfin entry. For smaller copies, turn on
**Convert video when a device needs it** under **Can do → Playing**.

If you select only Jellyfin apps, Maya can download in those apps but
can’t download, send or manage copies in Bosh. The settings below apply
to Bosh downloads.

## Start a download from another device

To let Maya pick a movie on a computer and send it to the tablet, turn on
**Start downloads from another device**. She can send movies only to the
devices you’ve allowed for her profile.

**Manage everyone’s downloads** also lets someone see and remove other
profiles’ downloads on the account. Leave it off for someone who only
needs their own downloads. Profiles with narrower viewing limits can’t
manage everyone’s downloads.

## Check before a trip

If Maya’s profile has an age limit or a PIN, use **Play offline for** to
set how long downloads play between connections to Bosh. When the time
runs out, open Bosh while connected to the server to watch them again.

[See Maya’s download permissions in the demo](/demo/account/profiles/demo-jamie/can-do).
The iPad is a sample device. Demo downloads stay queued.

On your own tablet, switch to the profile you’ve set up and
[try watching a movie offline](/docs/using-bosh/watch-offline/).
