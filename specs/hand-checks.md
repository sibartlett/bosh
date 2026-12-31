# Hand checks

Status: **draft**. [Waiting](#waiting) lists the checks to run on reference
machines. [Results](#results) explains how to record a run.

CI builds and tests on Linux, Windows and macOS
([practices.md](practices.md#ci)), but its runners have none
of what real machines have: a Synology's inotify limit and `@eaDir`
folders, shares that send no events, a disk unplugged, a slow SD card, an
Apple TV. These checks are run by hand on those machines. Each has a name
(`SYN-2`) that pull requests and results use.

Contents: [Running them](#running-them) · [Synology NAS](#synology-nas) ·
[Linux VM](#linux-vm) · [Windows](#windows) · [Raspberry
Pi](#raspberry-pi) · [Mac](#mac) · [Network shares](#network-shares) ·
[Clients](#clients) · [Outside services](#outside-services) ·
[Other systems](#other-systems) · [Waiting](#waiting) ·
[Results](#results)

## Running them

- **The machines** are those in [practices.md](practices.md#devices): a
  Synology DS920+ (DSM 7.3, Intel Celeron J4125, Btrfs volume, Linux kernel
  4.4), a Debian VM on Proxmox under systemd, Windows VMs on x86-64 and
  ARM64, a Raspberry Pi 4 (Raspberry Pi OS 64-bit, 4 GB, no AES
  instructions), a Mac on Apple silicon, and an Apple TV.
- **The build** is the commit under test: the Docker image or release
  archive the Packages workflow builds ([practices.md](practices.md#ci)),
  or a local build for the machine.
- **Logs**: watching says little at `info`. Start the server with
  `BOSH_LOG=info,scan=debug,sources_local=debug` to see when a location is
  watched, walked, or why it isn't.
- **A movie library** with a handful of real movies is enough for most
  checks. Some need more folders; each says so.
- **Times** come from the code: a watched location is scanned 5 seconds
  after its changes stop; a new file is read once it has stayed the same
  for 60 seconds; a location that isn't watched is walked every 6 hours, a
  watched one daily; an offline location is looked at every 10 minutes. A
  new file is in its library within 2 minutes
  ([quality targets](overview.md#quality-targets)).
- A check that can't be run says why in the results. It's never marked as
  passing.

Each check below gives what to set up, what to do, what passes, and what
it covers.

## Synology NAS

**SYN-1 · Runs in Container Manager**
- Set up: a Container Manager project made from
  `deploy/docker/compose.yaml` (it gives the 30 seconds to stop), with
  the variables in `deploy/docker/README.md` in a `.env` file beside it: `BOSH_IMAGE` set to the
  image under test and `BOSH_PULL_POLICY=missing`; `BOSH_UID` and
  `BOSH_GID` set to a DSM user who can read the movies;
  `BOSH_PUBLISH=0.0.0.0:2674`, so other computers reach it;
  `BOSH_CONFIG_DIR` on `/volume1`, a folder made beforehand, owned by
  that user, mode `700`; `BOSH_MEDIA_DIR` at a shared folder of movies.
- Do: start it, sign in from a browser, add the library, stop the
  container, start it again.
- Pass: it serves within 5 seconds of starting; the first scan lists the
  movies; stopping takes under 30 seconds and the log ends cleanly; after
  the restart, the library and its play state are as they were.
- Then: run the same image from Container Manager's container wizard,
  which starts it as root, with `PUID` and `PGID` set to that user. It
  starts, runs as that user (`ps` on the NAS), and owns its data folder.
- Covers: [ops.md: starting and stopping](ops.md#starting-and-stopping),
  [ops.md: the data folder](ops.md#the-data-folder).

**SYN-2 · Watches stay under inotify's limit**
- Set up: one library, of one location, on a shared folder that DSM has
  indexed, so it has `@eaDir` folders; no `.ignore` files; fewer than
  7,000 folders (past nine tenths of the limit it isn't watched: LIN-2). Note
  `cat /proc/sys/fs/inotify/max_user_watches` (8,192 by default).
- Do: wait for the first scan. Count the folders a scan reads, leaving out
  those it skips (`media::left_out_folder`), as the server's user
  (`sudo -u <user>`), so folders it can't read aren't counted, and with
  the root's absolute path:
  `find <root> -type d \( -name '.*' -o -iname '@eaDir' -o -iname '#snapshot' -o -iname '#recycle' -o -iname 'sample' -o -iname 'samples' -o -iname '_UNPACK_*' -o -iname 'lost+found' -o -iname '$recycle.bin' -o -iname 'system volume information' \) -prune -o -type d -print | wc -l`.
  Count the watches the server holds: the `inotify wd:` lines in
  `/proc/<pid>/fdinfo/*` for its inotify descriptors. To see which folder
  a watch is, give its hex `ino:` to `find <root> -xdev -inum $((0x<ino>))` (`-xdev`
  keeps out Btrfs snapshots, which share the folders' numbers).
- Pass: the watches match the folders, give or take a few folders made
  or removed meanwhile; none is under `@eaDir`,
  `#snapshot` or `#recycle`. The log has no "can't be watched".
- Covers: [scanning.md: finding changes](scanning.md#finding-changes),
  `crates/sources-local/src/watch.rs`.

**SYN-3 · A new file is found by its watch**
- Set up: SYN-2's library.
- Do: from the Mac, copy a movie into it over SMB. Then copy another as
  `Movie (2020).mkv.part`, wait, and rename it to drop `.part`.
- Pass: each appears in the web client within 2 minutes of its copy or
  rename finishing, without Scan now. The `.part` file is never listed.
  A large copy isn't read until it has finished.
- Covers: [scanning.md: finding changes](scanning.md#finding-changes)
  (settling).

**SYN-4 · Snapshots and DSM's folders are left out**
- Set up: Btrfs snapshots of the shared folder, with "Make snapshot
  visible" on, so `#snapshot` shows in it; `@eaDir` folders from indexing.
- Do: take a snapshot while the server runs. Open "Add a library" and
  browse into the shared folder.
- Pass: the snapshot causes no scan (no "a location was scanned" line for
  the location follows it); no work
  comes from `#snapshot` or `@eaDir`; the folder browser doesn't list
  them.
- Covers: [scanning.md: reading a file](scanning.md#reading-a-file),
  [sources.md](sources.md#finding-changes).

**SYN-5 · A real library's NFOs**
- Set up: movies whose NFOs were written by Radarr, tinyMediaManager or
  Jellyfin: `<name>.nfo`, a stack's `Heat.nfo`, and `movie.nfo` in a
  folder holding one movie; one folder holding two movies and a
  `movie.nfo`.
- Do: scan, then edit one NFO's title.
- Pass: each movie takes its NFO's ids and title; the folder of two
  movies' `movie.nfo` gives neither of them anything; the edited title
  shows within 2 minutes.
- Covers: [scanning.md: sidecars](scanning.md#sidecars).

**SYN-6 · The package installs, upgrades and uninstalls**
- Set up: the DS920+ with SynoCommunity's package source, **ffmpeg8**
  (or **ffmpeg7**) and **SynoCli Video Driver** installed, and Bosh's
  Docker container (SYN-1) stopped, since both use port 2674. Two
  packages from the Packages workflow (the `synology-package` artifact):
  an older commit's and the one under test, whose versions end in when
  they were built (`0.0.0-513600`). Install as
  [deploy/synology/README.md](../deploy/synology/README.md) says.
- Do:
  1. Before FFmpeg is installed, or with it stopped and uninstalled, try
     a Manual Install: it refuses and says to install FFmpeg.
  2. Install the older package with Run after installation ticked.
     Open the setup link Package Center shows, from another computer,
     and make the first account. Give `bosh` read access to a media
     shared folder and add a library from it. Play a movie that needs
     a transcode.
  3. Over SSH: `ps -eo user,args | grep '[b]osh'`, `id bosh`,
     `sudo ls -la /var/packages/bosh/var /var/packages/bosh/var/logs`.
  4. Open Bosh from the DSM desktop icon. Stop and start it in Package
     Center; look at its Log tab.
  5. Install the package under test over it with Manual Install.
  6. Uninstall, keeping the data. Install the package under test again.
  7. Uninstall, deleting the data.
- Pass:
  1. The refusal names SynoCommunity and ffmpeg8.
  2. Package Center shows the setup link with the NAS's address, not
     `localhost`; it opens setup with the code filled in. The library
     scans, and the movie plays, transcoded with Quick Sync (Activity
     shows the GPU).
  3. Both programs run as `bosh`, never root; `bosh` is in
     `videodriver`; the data folder is `700` and owned by `bosh`;
     `logs/` has `bosh.log`, `transcoder.log` and `start.log`.
  4. The icon opens the web client at port 2674. Stopping takes under
     30 seconds, and `bosh.log` ends with "Bosh stopped". The Log tab
     shows `bosh.log`.
  5. The upgrade keeps the account, the library and play state, and
     starts without asking for setup again. Package Center shows the
     new version.
  6. The reinstall finds everything as it was: no setup, same library.
  7. `/volume1/@appdata/bosh` is gone. The media shared folder is
     untouched.
- Covers: [ops.md: where it runs](ops.md#where-it-runs),
  [ops.md: upgrades](ops.md#upgrades),
  [ops.md: starting and stopping](ops.md#starting-and-stopping),
  [ops.md: security](ops.md#security),
  [accounts.md: first start](accounts.md#first-start).

**SYN-7 · Activity's numbers agree with `top`**
- Set up: the package or the Docker image on the DS920+, a library, and
  a movie that needs a transcode.
- Do: play the movie in a browser. Over SSH, run `top` beside Activity's
  Dashboard for a few minutes, and note the computer's processor and
  memory and Bosh's, each side.
- Pass: Activity's numbers are within 5 points of `top`'s, and the
  conversion counts as hardware. Free space per disk agrees with
  `df -h`, with libraries in two shared folders of one volume on one row.
- Covers: [ops.md: metrics](ops.md#metrics),
  [web.md: Activity](web.md#activity).

**SYN-8 · Seek previews decode on VAAPI, one file at a time per array**
- Set up: two libraries with seek previews on, on the same array, with an
  H.264 1080p episode in an MKV file and one in an MP4 file, and an HEVC MKV
  film, among them; the server started with
  `BOSH_LOG=info,transcoder=debug`.
- Do: Make them now in Activity → Tasks, and read the transcoder's log
  while they're made.
- Pass: the H.264 episodes decode on VAAPI, falling back to software
  only for what VAAPI can't decode; no two files on the array are read
  at once. The MKV files' lines say `through the cues`, or the debug line
  before says why not, and their previews show the right pictures to the
  end. Note the times against those measured in #420.
- Covers: [scanning.md: seek previews](scanning.md#seek-previews).

## Linux VM

A Debian VM on Proxmox, the server run by the systemd unit in
`deploy/systemd`.

**LIN-1 · The systemd unit**
- Set up: install as the unit's comments say; media in a folder the `bosh`
  user can read.
- Do: `systemctl start bosh`, add a library, then `systemctl stop bosh`.
  Start it, and kill the process with `kill -9`.
- Pass: `/var/lib/bosh` is `0700` and its keys `0600`; the library scans
  under the unit's hardening; the stop ends cleanly within the unit's
  timeout; after `kill -9` systemd starts it again and nothing is lost.
- Covers: [ops.md: starting and stopping](ops.md#starting-and-stopping),
  [ops.md: the data folder](ops.md#the-data-folder).

**LIN-2 · Too many folders to watch**
- Set up: `sysctl fs.inotify.max_user_watches=2000`. A small library, and
  a second location with 2,000 empty folders
  (`mkdir -p big/{1..2000}`) and one movie.
- Do: add both, restart the server, and copy a movie into each.
  Then, the server running, make 1,800 folders in the small library's
  folder (`mkdir -p x/{1..1800}` there) and copy another movie into it.
- Pass: the log says the big location "can't be watched, so it's walked",
  giving how many watches were left for it and the limit; the small one is still
  watched and its new movie appears within 2 minutes; the big one's appears
  only after Scan now. Once the small one has grown past nine tenths, the
  log says it "can't be watched", and its second movie appears only after
  Scan now or its next walk. With the limit raised back and the server
  restarted, both are watched.
- Covers: [scanning.md: finding changes](scanning.md#finding-changes).

**LIN-3 · A watched disk unmounted**
- Set up: a second virtual disk mounted at `/mnt/media`, a watched library
  on it.
- Do: `umount /mnt/media`, wait 10 minutes, then mount it again. Repeat by
  renaming the location's root folder and back.
- Pass: the location goes offline: its movies show as unavailable and
  none is removed. Within about 10 minutes of the disk coming back, they're
  available, and a new file is found by the watch again.
- Covers: [scanning.md: finding changes](scanning.md#finding-changes)
  (offline locations), `crates/scan/src/watch.rs`.

**LIN-4 · `.ignore` changes**
- Set up: a watched library with movies in two folders.
- Do: create an empty `.ignore` in one folder, wait, then delete it.
- Pass: creating it queues a scan within seconds, and that folder's movies
  are missing, as removed files are; deleting it within a day brings them
  back with their play state. No other hidden file's change queues a scan.
- Covers: [scanning.md: reading a file](scanning.md#reading-a-file).

**LIN-5 · Getting back in from the command line**
- Set up: the server as LIN-1, an owner with two-step sign-in on (an app
  and a passkey), signed in in a browser; and the Docker image on the same
  VM, with its compose file.
- Do: with the server running, `sudo -u bosh BOSH_DATA_DIR=/var/lib/bosh
  bosh reset-password <name>`. Stop it, run that again, then
  `bosh reset-two-step <name>`, and start it. Repeat both in Docker with
  `docker compose stop bosh` and `docker compose run --rm -it bosh
  reset-password <name>`, as the guide has it.
- Pass: while it runs, each says Bosh is running and changes nothing.
  Stopped, the password is asked twice, never shown, and a weak one is
  refused; the browser is signed out; the new password signs in with the
  app's code; after `reset-two-step` it signs in with the password alone,
  the passkey no longer signs in, and the account shows two-step off. In
  Docker the files it touches keep the container's owner.
- Covers: [accounts.md: getting back in](accounts.md#getting-back-in),
  [ops.md: the command line](ops.md#the-command-line).

**LIN-6 · HDR on the processor**
- Set up: the Docker image on the VM, with no GPU passed to it and
  `BOSH_LOG=info,transcoder=debug`. A library with an HDR10 movie, an HLG
  clip and a Dolby Vision profile 5 movie.
- Do: read the transcoder's `detected` line. Play each in a browser that
  shows no HDR, at 720p, and read each job's log line.
- Pass: the `detected` line's tone mappers include `tonemapx`. The HDR10
  and profile 5 jobs say `tonemap tonemapx`, the HLG one `tonemap
  zscale`. The HDR10 picture is neither washed out nor too dark, with
  detail in its highlights; profile 5 has its own colors, not purple and
  green. Note the processor and the frame rates the log gives.
- Covers: [playback.md: HDR and Dolby Vision](playback.md#hdr-and-dolby-vision),
  [TRANSCODER.md: on the CPU](../docs/TRANSCODER.md#on-the-cpu).

## Windows

A Windows VM, on x86-64 and on ARM64, with the release archive run from a
console.

**WIN-1 · Watching with ReadDirectoryChangesW**
- Set up: a library on an NTFS folder.
- Do: play a movie partway; rename its folder; copy a new movie in.
- Pass: the new movie appears within 2 minutes; the renamed folder's movie
  keeps its work and resume point; nothing scans over and over while the
  folder sits still.
- Covers: [scanning.md: finding changes](scanning.md#finding-changes)
  (moves and renames).

**WIN-2 · Case and odd names**
- Set up: WIN-1's library, with an NFO named `MOVIE.NFO`.
- Do: rename `Heat (1995).mkv` to `heat (1995).mkv`. Try to add a library
  whose root ends in a space or a dot. Open the folder browser at the top.
- Pass: the case-only rename keeps the work and its resume point; the NFO
  is read; the root is refused with a clear error; the browser lists the
  drives.
- Covers: [scanning.md: paths](scanning.md#paths),
  [scanning.md: sidecars](scanning.md#sidecars).

**WIN-3 · A share on Windows**
- Set up: a location at a UNC path (`\\<nas>\video`).
- Do: copy a movie into the share from another machine.
- Pass: it's watched, as the code expects of Windows' shares, and the
  movie appears within 2 minutes. If it doesn't, file a bug: the code says
  Windows' shares send others' changes.
- Covers: `unwatchable` in `crates/sources-local/src/watch.rs`.

**WIN-4 · Stopping and the lock**
- Do: start a second server on the same data folder. Then press Ctrl-C in
  the first one's console.
- Pass: the second stops at once, saying another Bosh uses the data
  folder (Windows locks the whole file, so it can't name the process, as
  Linux and macOS do); Ctrl-C stops the first within 30 seconds.
- Covers: [ops.md: starting and stopping](ops.md#starting-and-stopping).

## Raspberry Pi

A Raspberry Pi 4 on its SD card, with media on a USB disk.

**PI-1 · Start and first scan on slow disks**
- Set up: the ARM64 archive or Docker image; a library of a few hundred
  movies on the USB disk.
- Do: start the server, add the library, and watch
  `vcgencmd get_throttled` while it scans and probes.
- Pass: it serves within 5 seconds; the scan finishes and the library is
  browsable; probes go one at a time on the disk. Note the times and
  whether it throttled.
- Covers: [ops.md: where it runs](ops.md#where-it-runs),
  [quality targets](overview.md#quality-targets).

**PI-2 · Playing without a hardware encoder**
- Do: play a movie that plays directly in a browser. Then play one that
  needs converting, and a second conversion from another browser.
- Pass: the direct one plays and seeks without stalls; the first
  conversion plays, or the log says why it can't keep up; the second is
  refused rather than slowing the first. Note what each client shows.
- Covers: [playback.md: sessions](playback.md#sessions).

**PI-3 · The USB disk unplugged**
- Do: unplug the disk while the library is watched, wait 10 minutes, plug
  it in and mount it again.
- Pass: as LIN-3: offline, nothing removed, back and watched again.
- Covers: [scanning.md: finding changes](scanning.md#finding-changes).

## Mac

The archive on a Mac on Apple silicon. CI tests on macOS, but on a
runner with none of a Mac's own folders, disks or sleep.

**MAC-1 · Watching with FSEvents**
- Set up: a library on the Mac's APFS disk.
- Do: copy a movie in; rename a folder only by its case; add a movie whose
  name has an accent (`Amélie (2001)`), with its NFO beside it.
- Pass: each appears within 2 minutes; the renamed one keeps its resume
  point; the accented name and its NFO match.
- Covers: [scanning.md: finding changes](scanning.md#finding-changes),
  [scanning.md: paths](scanning.md#paths).

**MAC-2 · HDR and subtitles on the Mac's GPU, with Metal**
- Set up: the archive run from launchd with
  [deploy/launchd/bosh.plist](../deploy/launchd/bosh.plist)'s
  `BOSH_FFMPEG` and `BOSH_FFPROBE` set to Pley's FFmpeg for macOS
  (`ghcr.io/pley-media-server/pley-ffmpeg-macos`, the tag beside the
  Docker image's in [deploy/docker/Dockerfile](../deploy/docker/Dockerfile),
  unpacked to the folder the plist names). A library with an HDR10 movie
  with a PGS track and an SRT one, an HLG clip, and a Dolby Vision profile
  5 movie.
- Do: start it with `BOSH_LOG=info,transcoder=debug` and read the
  transcoder's `detected` line. Play each HDR movie in a browser at a
  quality that needs converting to H.264, then the HDR10 one again with
  each subtitle track burned in. Read each job's status in Activity and
  its FFmpeg command (logged at debug). Then point `BOSH_FFMPEG` and
  `BOSH_FFPROBE` back at Homebrew's `ffmpeg-full`, restart, and play the
  HDR10 movie again.
- Pass: the `detected` line's tone mappers include `tonemap_lut`,
  `tonemapx` and `tonemap_videotoolbox`. Each HDR movie's job says `tonemap:
  tonemap_videotoolbox` and `pipeline: gpu`; its command decodes with
  `-hwaccel videotoolbox`, tone maps with `tonemap_videotoolbox=w=…:h=…`
  (`lut=1` but for profile 5) and encodes with `h264_videotoolbox`, with
  no `hwdownload`. The pictures look as libplacebo's do on the same movies
  elsewhere: not washed out or too dark, profile 5 not purple and green.
  The PGS track is laid on with `overlay_videotoolbox`, the SRT one with
  `subtitles_videotoolbox`, both still `pipeline: gpu`, the subtitles
  where the processor puts them. Seeks keep playing. With
  `ffmpeg-full` the HDR10 movie plays tone mapped on the processor
  (`tonemap: zscale`). Note the Mac and the frame rates the log gives.
- Covers: [playback.md: HDR and Dolby Vision](playback.md#hdr-and-dolby-vision),
  [TRANSCODER.md: on NVIDIA's GPU and the
  Mac's](../docs/TRANSCODER.md#on-nvidias-gpu-and-the-macs).

## Network shares

A Synology shared folder, mounted over SMB and over NFS, on the Linux VM
(`mount -t cifs`, `mount -t nfs`) and on the Mac (Finder's `smb://`,
`mount -t nfs`).

**SHR-1 · Shares aren't watched**
- Set up: a library on each of the four mounts.
- Do: start the server; copy a movie onto the share from another machine.
- Pass: the debug log says each location "isn't watched, but walked",
  naming SMB or NFS. The new movie appears only after Scan now, or at the
  location's walk, 6 hours after its last one.
- Covers: [scanning.md: finding changes](scanning.md#finding-changes)
  (shares on this computer).

**SHR-2 · A share that goes offline mid-scan**
- Set up: a share with a few hundred movies, not yet scanned, mounted
  over SMB, and over NFS with `soft` (a `hard` mount, the default, makes
  reads wait for the server instead: note whether the scan waits and
  goes on).
- Do: start the first scan, and partway through stop the NAS's SMB or NFS
  service. Press Scan now while it's down, and leave it down for more
  than 10 minutes. Start the service again.
- Pass: no movie is removed or shown missing: folders the first scan
  couldn't read keep what they had. The scan while it's down marks the
  location offline, and it's scanned again by itself every 10 minutes
  (the log shows each). Within 10 minutes of it being back, a scan
  finishes the library.
- Covers: [scanning.md: finding changes](scanning.md#finding-changes)
  (offline locations).

**SHR-3 · An empty mount point**
- Do: unmount a scanned share, leaving its empty mount point, and press
  Scan now.
- Pass: the location is offline, not empty: nothing is removed. Mounting
  it again brings everything back.
- Covers: [scanning.md: finding changes](scanning.md#finding-changes).

**SHR-4 · Case and accents over SMB**
- Set up: a share mounted over SMB on the Mac and the Linux VM, with
  `Heat (1995)/Heat (1995).mkv` and `Heat (1995).NFO`, and a folder made on
  the Mac with an accented name.
- Do: scan; play Heat partway; rename the file to `heat (1995).mkv` from
  the other machine; scan again.
- Pass: the NFO is read despite its case; the rename keeps the work and
  its resume point; the accented folder's movie and its NFO match from
  both machines.
- Covers: [scanning.md: paths](scanning.md#paths),
  [scanning.md: sidecars](scanning.md#sidecars).

**SHR-5 · Remounting doesn't read everything again**
- Set up: on the Linux VM, the share mounted with
  `mount -t cifs -o noserverino`, which numbers inodes afresh on each
  mount (NFS and CIFS's default keep the server's numbers); a library on
  it, scanned.
- Do: note a file's `ls -i`, unmount and mount the share again, check
  `ls -i` shows another number, then press Scan now.
- Pass: the scan finds no changes: no file is fingerprinted or probed
  again.
- Covers: `version` in `crates/sources-local/src/lib.rs`.

**SHR-6 · A share that drops while seek previews are made**
- Set up: on the Linux VM, a share mounted over SMB, and over NFS with
  `soft`; a library on it with seek previews on and a film of two hours
  or more whose previews aren't made, in an MP4 file (an MKV one's take too
  little time to stop them part way).
- Do: open the film's page, and once Activity → Tasks says its previews
  are past a third, stop the NAS's SMB or NFS service. Start it again
  after a minute, wait 10 minutes and open the page again.
- Pass: the transcoder's log says the file couldn't be read, and the film
  isn't among the files that failed. The second run goes on from a sheet
  (the log's "on from sheet"), and the player shows the right picture
  before and after where the share dropped.
- Covers: [scanning.md: seek previews](scanning.md#seek-previews).

**SHR-7 · A drive mounted inside a library's folder**
- Set up: on the Linux VM, a movie library in `/mnt/media` with a second
  virtual disk mounted at `/mnt/media/More` and a share at
  `/mnt/media/Share`, each with a few movies, one watched partway; scanned.
  The same library in Docker, its volume mounted with `rslave` so that
  mounts made on the host reach the container.
- Do: unmount both, press Scan now, and move the server's clock on two
  days (or leave it that long) before scanning again. Mount them again
  with one movie deleted from the disk, and wait 10 minutes without
  pressing Scan now.
- Pass: while they're away, their movies show as missing and none is
  hidden or removed; Settings → Libraries counts them. Once back, they
  play from where they were left, and only the deleted movie is hidden.
- Covers: [scanning.md: finding changes](scanning.md#finding-changes)
  (drives inside a location), `crates/scan/src/drives.rs`.

**SHR-8 · A share that drops while files are probed**
- Set up: on the Linux VM, a share mounted over SMB, and over NFS with
  `soft`; a library on it with a few hundred films, some of them `.ts`, not
  scanned yet, and one file that is damaged (a text file named `.mkv`). A
  second library on the VM's own disk, not scanned yet, with a damaged file
  of its own.
- Do: press Scan now for both, and while Activity → Tasks shows files being probed,
  stop the NAS's SMB or NFS service. Start it again after a minute, and
  wait 10 minutes.
- Pass: while it's down, Files with problems says when each file is tried
  again, and gives none but the damaged ones as files FFprobe can't read,
  the one on the VM's own disk even while the share is down.
  Once it's back, every other file is probed, and each `.ts` file shows its
  whole length.
- Again with NFS mounted `hard`, which hangs rather than fails: while the
  service is stopped, play a film on the VM's own disk with an embedded text
  track, then open one on the share. The first starts, and its subtitles
  show, as when nothing is scanned; the damaged file on the VM's own disk is
  still found out. Once the service is back, the share's files are probed
  without a restart.
- With the share still mounted `hard`, start a film on it whose embedded text
  track is burned in, and stop the service once its page is open or as it
  starts. A film with a copy on the VM's own disk too plays from that copy
  within a minute or so; one without says the transcoder can't make its stream,
  not that it can't make streams now. Meanwhile, films on the VM's own disk start, seek and show
  their text and picture subtitles as before.
- With the share slowed to about 10 MB/s, start a film of 20 GB or more on it
  (`.mkv`) whose embedded text track is burned in. It starts within a minute,
  with its subtitles, and at the right times after a seek.
- Covers: [scanning.md: reading a file](scanning.md#reading-a-file),
  [TRANSCODER.md: drives that don't answer](../docs/TRANSCODER.md#drives-that-dont-answer).

## Clients

Against the Synology unless the results say otherwise.

**CLI-1 · The early resume check**
- Set up: a scanned and probed movie library; Swiftfin or Infuse on the
  Apple TV, the server added as a Jellyfin server at its address and port,
  signed in with a Bosh name and password.
- Do: in the web client, play a movie to about 10 minutes and stop. On the
  Apple TV, open it, resume, watch to about 20 minutes and stop. Open it
  in the web client.
- Pass: the Apple TV shows it partly watched and resumes at about 10
  minutes; the web client then resumes at about 20 minutes. Note the app
  and its version.
- Covers: [jellyfin.md: the early resume check](jellyfin.md#the-early-resume-check).

**CLI-2 · Pausing and finishing on the Apple TV**
- Do: pause for more than 90 seconds, resume, and stop. Then play to the
  end.
- Pass: the position still carries over to the web client; at the end
  the movie is marked watched once.
- Covers: [playback.md: sessions](playback.md#sessions),
  [playback.md: progress and markers](playback.md#progress-and-markers).

**CLI-3 · Playing in browsers**
- Set up: one movie that plays directly (H.264 in MP4), one that
  doesn't (HEVC in MKV), and an H.264 recording in `.ts`, which is
  streamed with its video copied.
- Do: play each in Safari on the Mac and in Chrome or Firefox; seek; stop
  partway in one browser and open it in the other.
- Pass: the first plays directly and the others through HLS; seeking
  works, near the end too; the other browser resumes where the first
  stopped.
- Covers: [playback.md: sessions](playback.md#sessions),
  [web.md: browsers and devices](web.md#browsers-and-devices).

**CLI-4 · Search on the reference machine**
- Set up: the largest library at hand; the server running for a few
  minutes, so its index of words for slips is built.
- Do: in a browser, search a title, a title with a slip (`matirx`), one
  with its year, one without its accent, and a single letter. Note each
  `/api/v1/search` time in the browser's network panel.
- Pass: each finds what was meant, first; each answers in under 100 ms,
  search's target. Search wasn't measured on the DS920+ before.
- Covers: [catalog.md: search](catalog.md#search).

**CLI-5 · Subtitles in browsers**
- Set up: movies with embedded subtitles: SubRip and styled ASS in MKV;
  `mov_text` in MP4; PGS from a Blu-ray remux, one of them 4K HDR; a
  forced English track beside English audio; a foreign film whose
  English track is marked default.
- Do: play each in Safari and in Chrome or Firefox. Choose a track from
  the Subtitles menu, seek past the first minutes, choose Off, then play
  the next episode of a show whose subtitles were chosen.
- Pass: text shows within a few seconds of choosing, still showing after
  a seek far ahead (the cues come as they're read); ASS shows as plain
  text; PGS is drawn into the video, the details say so, and the 4K HDR
  one is tone mapped. On the Synology, note the CPU while PGS is drawn
  in (Quick Sync lays it on). The forced track and the foreign film's
  shown unasked; Off stays off; the next episode keeps the choice.
- Covers: [playback.md: subtitles](playback.md#subtitles),
  [web.md: the player](web.md#the-player).

**CLI-6 · Portrait video and retries**
- Set up: a phone's portrait video (1080×1920, H.264 in MP4); a device
  whose profile declares an H.264 decoder of 1920×1080; a movie with two
  English SubRip tracks alike, the second chosen.
- Do: play the portrait video on that device. Then play the movie, stop
  the server's transcoder for a moment so the stream fails, and let the
  player ask again.
- Pass: the portrait video plays directly, upright and full size. After
  the retry the second English track shows, not the first.
- Covers: [playback.md: device profiles](playback.md#device-profiles),
  [playback.md: subtitles](playback.md#subtitles).

**CLI-7 · A movie on two files**
- Set up: a movie split in two, `Movie (Year) - cd1.mkv` and
  `- cd2.mkv`, scanned into one copy; one pair the browser plays as it
  is (H.264 and AAC in MP4) and one it doesn't (HEVC in MKV); English
  SubRip beside each part (`… - cd1.en.srt`, `… - cd2.en.srt`).
- Do: play each pair in Safari and in Chrome or Firefox, with the
  subtitles on; seek within the first part, then let it run past the end
  of the first part, or play from a few minutes before it. Stop ten
  minutes into the second part and open the movie in the other browser,
  and in Swiftfin or Infuse on the Apple TV.
- Pass: the MP4 pair plays as it is, file after file, the player saying
  "Part 2 of 2" after the first ends, without a pause longer than a
  moment; the MKV pair plays as one stream through the end of the first
  part without stopping, its seek bar the whole movie's. The subtitles
  show in both parts, on time. Each player resumes ten minutes into the
  second part; the Apple TV shows the whole runtime.
- Covers: [playback.md: streams](playback.md#streams),
  [jellyfin.md: playing](jellyfin.md#playing).

**CLI-8 · Live TV in Swiftfin**
- Set up: an IPTV provider (M3U with an XMLTV guide, or Xtream) with a
  connection limit of 1, and a few hundred channels in several groups,
  one of them sport; Swiftfin on the Apple TV and on an iPhone, signed in
  as the same person; a member profile limited to one Live TV group.
- Do: on the Apple TV, open Live TV: scroll the channels, open the guide,
  and play a channel. Pause for a minute, then resume; change channel
  three times; stop. Play one again, and on the iPhone play another.
  Then in the web client take the connection over from the Apple TV.
  Turn Settings → Live TV's channels for Jellyfin apps to Favorites and
  pinned groups (through the API until the web client has the switch)
  and open Live TV again. Sign in as the member profile.
- Pass: the channels come in group order with their logos and what's on
  now; the guide fills as it scrolls; a channel plays within a few
  seconds and resumes after the pause; changing channel never shows
  "every connection is in use". After stopping, the provider's
  connection is free at once (Settings → Live TV shows nothing playing).
  The iPhone shows that every connection is in use, or a playback error
  (note which). Taken over, the Apple TV stops and says who took it. With
  the setting on, only favorites and pinned groups are listed. The member
  sees only their group's channels. Note Swiftfin's version.
- Covers: [jellyfin.md: Live TV](jellyfin.md#live-tv).

**CLI-9 · Recording from Jellyfin apps**
- Set up: as CLI-8, with a shows and a movies library; Swiftfin on the
  iPhone, and Jellyfin Media Player on the Mac (jellyfin-web inside);
  a member profile whose limits don't record.
- Do: in Swiftfin, open a program starting in a few minutes and record
  it (if this version of Swiftfin has no record button, note it and do
  this step in Jellyfin Media Player). In Jellyfin Media Player, record a
  series from one of its episodes, give it a minute's padding in its
  editor, and cancel one of its episodes; record a program on another
  channel at the same time as the first (the provider has one
  connection), and a film. Wait until the first has recorded, then play it from
  Recordings and from its show in the library, and delete it. Sign in as
  the member profile.
- Pass: the guide marks each program as it's recorded (the red dot), and
  as recording while it records. The schedule lists the series' episodes
  with their padding; the canceled one leaves it and the series stays.
  The film is scheduled as a movie, into the movies library. The program
  in conflict shows it (note how each app shows a timer in
  conflict), and once its time passes it shows as failed, without an
  error. The finished recording is under Recordings and in its show,
  plays from the start, and once deleted is gone from both and from the
  recordings folder. The web client's rules and schedule agree. The
  member sees no record buttons and no recordings. Note the apps'
  versions.
- Covers: [jellyfin.md: Live TV](jellyfin.md#live-tv).

**CLI-10 · Subtitles and playing from the guide in Swiftfin**
- Set up: Swiftfin on the Apple TV and an iPhone, its maximum bitrate left
  on Auto; an episode in MKV with an English SubRip track and PGS, and a
  French `.fr.srt` beside it; a movie in MP4 that plays as it is; Live TV
  with a guide.
- Do: with Swiftfin's mpv player (the default), play the episode and
  choose each subtitle track in turn, then Off, seek far ahead with the
  English track on. Switch Swiftfin to AVPlayer (Settings → Video Player),
  play the episode with the English track, then choose the French one in
  AVPlayer's own menu. Then open the guide, choose
  a program on now, and play it.
- Pass: each title starts at once, no error after the bitrate test. With
  mpv, the French file shows within a few seconds, the English and PGS
  tracks from the file; choosing another track, or Off, takes no more than
  a moment's restart, and the French file none (it's beside the stream
  already). With AVPlayer the English text shows from the stream's
  playlist, in time with the picture through a seek, the video copied, not
  converted; the menu lists both text tracks, and the French shows at
  once when chosen. Skip Intro shows only on a title with markers
  (CLI-17 checks it). The program
  plays its channel live. Note Swiftfin's version and each player's
  delivery (the stream's details in Swiftfin's info panel).
- Covers: [jellyfin.md: playing](jellyfin.md#playing),
  [jellyfin.md: Live TV](jellyfin.md#live-tv).

**CLI-11 · Shows in Swiftfin**
- Set up: a show library scanned and matched, with a show of two seasons
  part watched; a member profile whose limits hide one of its episodes;
  Swiftfin on the Apple TV.
- Do: in the web client, play an episode to about 10 minutes and stop.
  On the Apple TV, open the show from its library and from Next up,
  resume the episode, and let it run into the next. Mark a season played.
  Sign in as the member profile.
- Pass: the episode is in Next up and Continue Watching, and resumes at
  about 10 minutes; the next episode follows in order, and the web client
  agrees on what's next; the season's mark shows in the web client. The
  member doesn't see the hidden episode, and the show's counts agree
  with the web client's. Note Swiftfin's version.
- Covers: phase 1b2's test ([PLAN.md](../PLAN.md#phases)),
  [jellyfin.md: shows](jellyfin.md#shows).

**CLI-12 · Apps find the server**
- Set up: the server on the home network; Swiftfin or Moonfin on a phone
  on the same Wi-Fi.
- Do: open the app's Add server (Swiftfin: Connect to server; Moonfin:
  the server list). Then turn off Settings → Other apps → answering apps
  looking for servers, and look again.
- Pass: the server shows under its name with `http://<its address>:2674`;
  with the setting off, it no longer shows.
- Covers: [jellyfin.md: discovery](jellyfin.md#discovery).

**CLI-13 · Activity sees and stops a session**
- Set up: a movie playing in the web client as the owner, and an episode
  playing in Swiftfin on the Apple TV; a second administrator account.
- Do: as the owner, open Activity's Now playing, then stop the Apple
  TV's session with a message. Sign in as the other administrator. Pause
  a kind in Tasks while it has work waiting, and restart the server.
- Pass: the owner sees both sessions, each with its play mode; Swiftfin
  stops and shows the message; the other administrator doesn't see the
  owner's session; the paused kind is still paused after the restart.
- Covers: phase 1b3's test ([PLAN.md](../PLAN.md#phases)),
  [web.md: Activity](web.md#activity).

**CLI-14 · Casting a channel to a Chromecast**
- Set up: Live TV with an IPTV provider limited to 2 connections and an
  HDHomeRun, a Chromecast or Google TV on the same network as the server
  (Docker's host network, or the package), and a member profile on a
  phone's browser.
- Do: as the owner in the web client, choose the Chromecast in Casting,
  then open the guide and Watch a channel. Change the volume and mute from
  the remote; channel up and down three times, past the last channel and
  back; leave the remote and use Casting's Now playing to change channel
  and Stop. Watch a channel here, then use the player's cast button to
  move it to the Chromecast, and Watch here to bring it back. With both of
  the provider's connections in use by the member, cast a third of its
  channels, then Take over. Turn the Chromecast off while it plays.
- Pass: Watch says "Watch … on" the Chromecast and the picture starts on
  it within a few seconds, from live; the remote's volume moves the TV's;
  channel up and down follow the guide's order and wrap at the ends, each
  change within a few seconds, and Settings → Live TV never shows two
  connections held for the cast; moving here and back keeps the tuner
  (no second connection while it moves). The third channel shows "No
  connection free" for the Chromecast, and Take over plays it at once
  while the member's player says who took it. Turned off, the remote says
  the Chromecast stopped playing within a minute, and the connection is
  free. The device is never given the provider's address (the server's
  log at `debug` shows only the server's own stream address).
- Covers: [casting.md: Live TV](casting.md#live-tv),
  [web.md: Casting a channel](web.md#live-tv).

**CLI-15 · Casting a channel to an Apple TV, and channel up and down**
- Set up: as CLI-14, with the Apple TV in place of the Chromecast,
  paired with its PIN if it asks.
- Do: cast a channel from the program dialog's ▾ (Watch on the Apple TV,
  just this time), then press Page Up and Page Down on the remote, and
  Space. Change channel from the guide band (G). Have an administrator on
  another device take over the cast's connection.
- Pass: the channel plays on the Apple TV from live; the remote has no
  volume (the Apple TV's own remote keeps it) and Space says the device
  has no pause; each channel change plays within a few seconds, and the
  band marks the channel "On" the Apple TV. Taken over, the Apple TV
  stops and the remote says who took the connection.
- Covers: [casting.md: Live TV](casting.md#live-tv).

**CLI-16 · Seek previews in Swiftfin and Infuse**
- Set up: a movie library on the Synology with seek previews on (Edit
  library → Background work) and quiet hours set to the hour now
  (Settings → Server → Quiet hours), or Make them now in Activity →
  Tasks; Swiftfin
  and Infuse on the Apple TV and the iPhone, signed in. Note the time
  the first film's set took, and the sheets' size on disk under
  `generated/` for a two-hour film and a 45-minute episode, to correct
  the estimates in [scanning.md](scanning.md#seek-previews).
- Do: open a film whose previews aren't made yet, wait a minute, and
  play it. Scrub the seek bar in each app. Start a second film while
  `GET /api/v1/libraries/background` says making, and watch it go to
  waiting on playback. Then play a film of two parts.
- Pass: opening the film makes its set at once, whatever the hour.
  Swiftfin (a sheet by index, `/Videos/{id}/Trickplay/320/{n}.jpg`) shows
  thumbnails matching the picture at each point; Infuse shows them too,
  and the server's log at `debug` says which route it asked for
  (`tiles.m3u8` or the sheets) — note it in
  [jellyfin.md](jellyfin.md#apps-tested). While a film plays, nothing
  more is made; a minute after it stops, the backlog goes on. The film of
  two parts shows no thumbnails, and nothing is broken.
- Covers: [jellyfin.md: Trickplay](jellyfin.md#trickplay),
  [scanning.md: background work](scanning.md#background-work).

**CLI-17 · Skip intro and the credits**
- Set up: an episode moved in from Plex with intro and credits markers,
  and a file with chapters named "Intro" and "End Credits" and no Plex
  markers; Swiftfin on the Apple TV.
- Do: play each in the web player, on a computer and with `?tv=1`. Press
  Skip intro, let it run into the credits, then stop. Do the same in
  Swiftfin.
- Pass: Skip intro shows in the intro and seeks to its end; on a TV it
  takes the focus and OK presses it. Up next comes at the credits, and
  stopping there marks the episode watched. The file with chapters gets
  its markers from them. Swiftfin offers to skip from `/MediaSegments`.
  Infuse is CLI-26.
- Covers: [playback.md: progress and
  markers](playback.md#progress-and-markers).

**CLI-18 · Collections, box sets, playlists and favorites in Jellyfin's apps**
- Set up: a movie library with a collection, a smart collection, two
  films of one TMDB box set, and a playlist each for two profiles, one
  of whose limits hide one of the set's films; Swiftfin and Infuse
  signed in as each profile.
- Do: open Collections, Box sets and Playlists in each app, and each one
  in them. Favorite a film; in the web client, add another to My List.
- Pass: Collections lists the two collections; Box sets is its own view,
  with the films the server has; the limited profile doesn't see the
  hidden film; each profile sees only its own playlist. The favorite is
  in the web client's My List, and the web client's addition is a
  favorite in the apps.
- Covers: [jellyfin.md: collections, playlists and
  editing](jellyfin.md#collections-playlists-and-editing),
  [box sets](jellyfin.md#box-sets).

**CLI-19 · Resized pictures on the Apple TV**
- Set up: the Synology with `cache/pictures/` emptied; Swiftfin on the
  Apple TV.
- Do: open Swiftfin's home and a large library, timing the first screen.
  Use a generated 640×960 poster with marks at the edges. Ask twice
  with `maxWidth=300`, the second time with its `ETag` in `If-None-Match`.
  Repeat with `maxHeight=280` on index 0 and compare the decoded sizes.
- Pass: posters fill within a few seconds. Expect 300×450 and 187×280
  with all four edges intact, private caching and `304` on each repeat.
  Record the time and the cache's size.
- Covers: [jellyfin.md: pictures](jellyfin.md#pictures).

**CLI-20 · Live TV falls back to 1080p**
- Set up: a 4K channel that needs converting, and a browser that can't
  decode the 4K picture.
- Do: watch the channel in that browser, and in one that can at the same
  time.
- Pass: the first plays after a moment, from
  `POST /api/v1/live/sessions/{id}/smaller`; the second keeps 4K. Note
  the browser.
- Covers: [live.md: as built: tuning](live.md#as-built-tuning),
  [web.md: Live TV](web.md#live-tv).

**CLI-21 · A game controller**
- Set up: a desktop browser with a game controller.
- Do: connect it, leave it idle, then move about Home and a long library with the stick and
  the d-pad, open a title with A and go back with B, then use the
  shoulder buttons and triggers in the player. As an administrator, step
  a title's release date in Edit details.
- Pass: connecting leaves layout and focus unchanged. The first input
  enables TV mode unless explicitly disabled. Focus moves as the arrow
  keys move it. A presses and B goes back. On the date, A starts and
  ends editing, and the part marked is the one that changes. Note the
  browser and the controller.
- Covers: [DESIGN.md: focus and keyboard](../DESIGN.md#focus-and-keyboard).

**CLI-22 · Offline files on an iPhone**
- Set up: a test page on an HTTPS address that writes a 2 GB MP4 into the
  Origin Private File System in 8 MiB chunks, plays it from there, and
  shows `navigator.storage.estimate()` and `navigator.storage.persist()`'s
  answer. Use a fragmented MP4 from a converted download. Repeat with
  an original HEVC video copied into MP4 on a device that plays it.
  An iPhone on the current iOS.
- Do: open it in Safari, write the file, and play it with seeks in
  airplane mode. Add it to the Home Screen and do the same from there.
  Then, for two weeks, open neither, but use Safari on other sites on
  at least 8 separate days (Safari counts days it's used, not days
  passed); then open each in airplane mode.
- Pass: this is a finding, not a pass or fail. Write down the quota and
  persistence each reports, whether writing pauses when the app is left
  or the screen locks and goes on after, how long the file takes to
  open, whether playing seeks smoothly, and which still has the file
  after two weeks. Expected: the Home Screen app keeps it; Safari alone
  doesn't.
- In the installed Bosh app, start a large conversion. Interrupt Wi-Fi
  after the first 8 MiB arrives, close the app and reopen it. Check that
  only whole verified chunks survive, the next range resumes there and
  nothing plays before **Downloaded**. Repeat with little space left.
- Covers: [web.md: offline downloads](web.md#offline-downloads).

**CLI-23 · Background Fetch on an Android phone**
- Set up: CLI-22's test page, installed from Chrome on an Android phone,
  fetching the rest of the file with Background Fetch.
- Do: start it, close the app, and turn Wi-Fi off and on again partway;
  then open the app.
- Pass: the browser's own progress shows while the app is closed; the
  fetch carries on after Wi-Fi returns (or note that it fails, and what
  the app sees); the service worker moves the file into the private
  storage and it plays offline. Seek near the end and check audio sync.
  Repeat in Bosh with a download begun during conversion. Check that
  the browser takes only the remaining range once conversion finishes,
  or the page resumes there if the browser refuses. Repeat with Bosh
  closed until after conversion. Note the phone, Android and Chrome
  versions.
- Covers: [web.md: offline downloads](web.md#offline-downloads).

**CLI-24 · Notifications on a phone**
- Set up: Bosh at an HTTPS address, with web push on; an iPhone with Bosh
  on its Home Screen, and an Android phone with it installed from
  Chrome, each allowed to notify at its first download.
- Do: on another device, download a film for each phone; close the app
  on both and lock them. Once each is told, tap the notification; then,
  for one phone, leave it locked 15 minutes past being told, without
  opening Bosh.
- Pass: each locked screen shows "1 download is ready for iPhone. Open
  Bosh to download it." (its own device's name, never the film's); a tap
  opens Bosh at Downloads, which collects (on Android, the browser's own
  Background Fetch progress takes over, and the app can be closed). The
  phone left alone is reminded once, replacing the first. Note the
  phones, their systems and browsers.
- Also turn on Pause notifications every day, around the current time, in
  Account → Notifications. Queue another download. Check it appears in the bell,
  then change the account password without ending this session. The
  security notice should arrive at once and open Sessions. The download
  reminder should wait until the pause ends.
- During the pause, sign in from a fresh browser. Check both phones
  get the browser, place and time and open Sessions. Sign out and back
  in there without clearing cookies. No second notice should arrive.
  Try five wrong passwords for that account from one address. Both
  phones should get the account warning without a name or address.
- Covers: [notifications.md: downloads by web push](notifications.md#downloads-by-web-push),
  [web.md: offline downloads](web.md#offline-downloads).

**CLI-25 · A recording downloaded and played offline**
- Set up: Bosh at an HTTPS address with a tuner whose feed is MPEG-TS
  with MPEG-2 video (a DVB-T or ATSC channel), recording into a library;
  an iPhone with Bosh on its Home Screen and an Android phone with it
  installed from Chrome.
- Do: record 10 minutes of the channel. Once it's recorded, use
  **Download** on its row in Recordings → Recorded for each phone, at
  720p; open Bosh on each to collect it, turn on airplane mode, and play
  it with seeks.
- Pass: it's converted (Activity's Downloads shows it converting, then
  ready), collected, and plays offline on both phones with its sound in
  step and seeks landing where asked; no "can't play" notice. Note the
  feed's codecs, its size before and after, and the phones' systems.
- Covers: [live.md: recordings](live.md#recordings),
  [web.md: offline downloads](web.md#offline-downloads).

**CLI-26 · Skip intro in Infuse**
- Set up: CLI-17's episode moved in from Plex with intro and credits
  markers, and its file with chapters named "Intro" and "End Credits";
  Infuse on the Apple TV and on an iPhone, signed in to Bosh as a
  Jellyfin server.
- Do: play each from its start, and wait through the intro; then play
  it again and seek into the intro from before it. Let one run into the
  credits.
- Pass: Infuse offers to skip the intro, from Bosh's `/MediaSegments`,
  and skipping lands at the intro's end; or, if it offers nothing, note
  that, and whether Infuse's own intro detection steps in instead. Note
  what it does at the credits, and Infuse's version, in
  [jellyfin.md](jellyfin.md#apps-tested).
- Covers: [jellyfin.md: playing](jellyfin.md#playing),
  [playback.md: progress and
  markers](playback.md#progress-and-markers).

**CLI-27 · Arrows in TV mode and on a controller**
- Set up: a desktop browser, once in TV mode with only the keyboard's
  arrows and Enter, and once with a game controller and TV mode turned
  off; a server with Live TV and a library with long shelves. On the
  keyboard, Back is Escape while something is open, a dialog or a panel,
  and the browser's Back to leave a page with nothing open.
  No TV's own browser or remote is covered
  ([web.md](web.md#browsers-and-devices)).
- Do, with each: open a later program in the guide, go Back, then press
  Right. Hold Right across a long shelf, let go, then go the other way.
  In a library with several pages, move along the alphabet, choose a
  late letter, choose Show earlier titles and move up through earlier rows. Try a year in Release date.
  Open the player's queue, move inside it and go Back once. In Settings,
  open an area, a dialog, a dropdown and the folder picker, and go Back
  from each.
- Pass: Right lands on the next program on the same channel. The
  focused title and its whole ring stay in view. The bars skip empty
  stops and focus the first matching title. Loading earlier rows keeps
  focus on the same title. Playback stays open
  after Back, and the next arrow moves from a player control in sight.
  In Settings, the arrows reach what each of the four holds, stay inside
  an open dialog or dropdown, and Back closes only what's open. Gaps already listed in issue #491 aren't new
  failures. Note the browser and the controller.
- Covers: [DESIGN.md: focus and keyboard](../DESIGN.md#focus-and-keyboard),
  [web.md: browsers and devices](web.md#browsers-and-devices).

**CLI-28 · Casting to a Chromecast from Jellyfin apps**
- Set up: a Chromecast on the server's network; Streamyfin, Swiftfin (its
  experimental Google Cast setting on), Moonfin and Jellyfin's own app
  (which opens Jellyfin's receiver) on a phone, each signed in to Bosh as a
  Jellyfin server; an MP4 of H.264 and AAC, and an MKV in
  HEVC with English SubRip inside and a `.fr.srt` beside it. Try the
  server at its `http://` address, and at its `https://` one if it has one.
- Do, from each app: cast the MP4, pause, seek and stop it part way. Cast
  the MKV, choose each subtitle track, seek, and stop. Then open each
  title in the web client.
- Pass: each title starts within a few seconds with its picture and
  sound, seeks land where asked, and both subtitle tracks show in time.
  Activity shows the play while it runs and nothing after it stops.
  From Streamyfin and Jellyfin's app, the web client resumes where the cast
  stopped, and the phone's app keeps its own name in the device menu; note
  whether it does from Swiftfin and Moonfin, whose receiver reports
  nothing itself. For a cast that fails, note the app, whether the
  address was `http` or `https`, and the server's log. Note the
  apps' versions and the Chromecast's model.
- Covers: [casting.md: casting from Jellyfin's
  apps](casting.md#casting-from-jellyfins-apps),
  [jellyfin.md: other origins](jellyfin.md#other-origins).

**CLI-29 · The swipe back with a dialog open**
- Set up: an iPhone in Safari and with the web client on its Home Screen,
  and an Android phone in Chrome. Sign in, and open Account from Home, then
  Profiles.
- Do, on each: open Add a profile, and swipe back from the edge (on
  Android, also its Back button). Open it again, type a name, swipe back,
  choose Keep editing, swipe back again and choose Discard changes. Then
  swipe back twice more.
- Pass: the first swipe closes the dialog and stays on Profiles. With a
  name typed it asks "Discard changes?", and Keep editing leaves the name
  there. With the dialog closed, each swipe goes back one page, to Account
  and then Home. Note whether the page flickers as the dialog closes.
- Covers: [web.md: Back with a dialog
  open](web.md#back-with-a-dialog-open).

**CLI-30 · A movie moved from the player to a TV**
- Set up: a Chromecast or Google TV and an Apple TV on the server's network;
  a movie with two soundtracks and subtitles, and one the browser needs
  converted.
- Do: play the movie in a browser on a computer, choose the second soundtrack
  and subtitles, add a title to the queue and seek to the middle. Use the
  player's cast button to move it to the Chromecast. Play it here again and
  move it to the Apple TV, once with full screen on and once with picture in
  picture. With one video conversion allowed (Settings → Playback), move the
  converted movie. Turn the TV off at the wall and move a movie to it.
- Pass: it pauses here and goes on from the same place on the device, with the
  soundtrack, subtitles and queue chosen; then the player closes to the page
  it was opened from. The converted movie moves too, with one conversion in
  Activity at a time. For the TV that's off, the movie plays on here and the
  player says why within 3 minutes.
- Covers: [web.md: Casting and remote
  control](web.md#casting-and-remote-control),
  [casting.md: Casting a title](casting.md#casting-a-title).

**CLI-31 · Swiftfin and Moonfin on the home network**
- Set up a disposable server with two profiles on one account and another
  account without access to Movies. Use two generated films, a subtitle
  file and a queue. Note the app, platform and server versions for each
  run. Keep codes, credentials, addresses and raw logs out of results.
- Run CLI-12 in each app. With Quick Connect off in Settings → Other apps,
  try to pair. Swiftfin should hide the button and Moonfin should explain
  that pairing is off. Turn it on and approve each app from Account →
  Quick Connect as the second profile. Check the library and resume point
  against that profile. Sign in with a password separately.
- Use a 640×960 test poster and a non-square profile picture. Check
  the library and profile picker for distortion. For Moonfin's 280-high
  request expect 187×280, with or without the 480-wide limit. Replace
  both pictures, refresh and check for the new pictures with caching on.
  Record any stale result separately from the server response.
- Open the web device menu as the same profile. Check each app's name,
  version and icon, then the playing title, position and tracks. Send
  a partly watched film to the app. On the player itself check resume,
  pause, seek, next, previous, subtitles on and off, and stop. Check
  volume and mute for Moonfin. Swiftfin should have no volume control.
- From Moonfin control the web player and another app. From Swiftfin's
  admin sessions pause, resume, message and stop Moonfin. Ask a player
  advertising DisplayContent to open a movie and check its details appear.
  Try PlayNext and PlayLast on Swiftfin. Record whether they queue the
  requested film, change tracks or do nothing.
- Interrupt the player's connection, reconnect and repeat pause. Expect
  one working player with no repeated reconnects over several minutes.
  The other account should see and control none of the first account's
  devices in the apps or on the web. Sign out and check removal at once.
- Record the first failed operation, response status or event type, and
  what the player did. Separate unsupported controls from failures.
  Check Live TV, recording and casting separately in CLI-8 to CLI-10
  and CLI-28.
- Covers [sessions and remote control](jellyfin.md#sessions-and-remote-control)
  and [Quick Connect](jellyfin.md#quick-connect).

**CLI-32 · Infuse sync and loss of access**
- Set up as in CLI-31 with a generated poster, a collection and both
  movies visible to a member. In a fresh Infuse library on Apple TV or
  iPhone, add the server as Jellyfin. Record versions and sync mode.
- Sync, then add one movie, change a poster and remove another movie
  on the test server. Refresh and check titles, artwork and collection
  contents against the web client. Record picture dimensions requested,
  decoded sizes, pagination offsets and the first stale result, if any.
  Check a portrait, landscape and square source for missing edges or
  stretching in the response and in the app separately.
- Run CLI-1, CLI-2, CLI-16, CLI-18 and CLI-26. Check playback, seeking
  and resume in both directions. Record preview and marker requests
  separately from any features Infuse supplies itself.
- Remove the member's access to Movies without signing out. Try to start
  a new stream from a cached entry, sync and reopen the app. The stream
  must be refused. Record whether cached titles, posters and collection
  entries disappear, and whether they return when access is restored.
- Covers [apps tested](jellyfin.md#apps-tested) and
  [pictures](jellyfin.md#pictures).

**CLI-33 · Home Assistant with a household player**
- On a test instance add Jellyfin with a disposable account. Repeat in
  a fresh instance with a Bosh app password for the player's profile.
  Check the player and sensor as playback starts. Browse to a movie and
  play it from the media browser. Check title, poster, position and state.
  For a 640×960 poster requested with `MaxWidth=500&format=jpg`, expect
  a 500×750 JPEG. Keep tokens and picture URLs out of the results.
- Pause and play from Home Assistant. Watch the player and the following
  poll. Restart the test server, reconnect the player and repeat. Expect
  commands to work again and no duplicate active player.
- Try another account and a second server of the same kind separately.
  Record any "already configured" refusal and which players remain after
  the next poll and a reload. Compare with the
  [isolated client run](../docs/jellyfin-clients.md).
- With two compatible players on that profile, save a group and select
  its idle player in Home Assistant. Play a movie, pause, seek, resume,
  queue another title and stop. Check both screens and their separate
  sound settings. Rename the group, restart Bosh and reconnect the
  players. Check that the same automation still addresses one group.
  Disconnect one player before Play and check neither starts. Check a
  second home account can't see the group. Delete the group and check
  its entity becomes unavailable.
- Covers [Home Assistant](jellyfin.md#home-assistant).

**CLI-34 · Moonfin on a phone, desktop and TV**
- Use a clean native app profile on each platform. Record the app build,
  OS, hardware and each result separately. Use the two films and accounts
  from CLI-31 on disposable Bosh, plain Jellyfin 12.4 and Jellyfin with
  [Moonbase 3.2.0.0](../docs/moonbase.md#reproduce-it). Allow only the
  private test network. Use no personal keys, services or media.
- Pair, reconnect, sign out and switch accounts twice without closing the
  app. Remove library access while a title is open. Check Home, search,
  More Like This, personal ratings, collection order and cached pictures.
  No old account's private data should appear. Try the switch again while
  the network is down, then restore it and check the active account.
- On Bosh expect authenticated discovery to return 200 and offer similar
  titles, with announcements and the pack picker off. On plain Jellyfin
  expect 404. Check browsing and playback on both and with plugin sync
  disabled. Record any offered action that fails or appears to succeed
  without saving.
- With [synthetic TMDB responses](../docs/moonbase.md#external-rows)
  on the test network, sync a custom list and a movie collection. Check
  their generated names, styles and media bar selection on a second
  device. With discovery access and both request destinations, try
  Popular Movies with no local key. Note any missing-key warning.
  Add a dummy MDBList key. Bosh leaves the shared discovery switch off.
  Record any JustWatch action the app still offers.
- Warm a list and a title preview. Compare the open screen and a fresh
  request after switching accounts, losing access, an empty refresh,
  throttling and a refused server key. Record any cached cards that
  remain and for which user. Check that library browsing and playback
  still work. Compare Since You Watched with More Like This for the
  same film, including when the server has no suggestions.
- On Bosh and the enabled plugin, change the clock and autoplay, reset a device and
  then all devices. Check inheritance on the other two devices, including
  after a restart and with local sync off. Rate a film and reorder a
  collection, then reopen both on another device.
- On Bosh, use disposable markers for personal TMDB and MDBList keys.
  For Global, Desktop, Mobile and TV check first sign-in, sync off,
  enabling sync and an explicit save separately. Block marker-bearing
  app writes before transmission. Replay only against disposable Bosh
  on the isolated network. Check the second device’s resolved settings
  and local preferences. Personal keys must never enable server lookups.
- Abort a save, then simulate HTTP 503. Compare the confirmation and
  any unsaved choices with a second device’s read. Reset one override
  and check inheritance. Reset all settings from another device while
  one is offline. Check for 404 before reconnecting it. Observe whether
  a later upload restores its local keys. Switch profiles and accounts
  and revoke the sign-in. Check that the old token gets 401 and no
  further updates. Record only outcomes, never keys or payloads.
- On the enabled plugin only, check a pack selection
  and replacement. Leave an inbox open past a notice's end, then refresh
  and switch to a user outside the notice's audience. Compare what stays
  on screen with a fresh feed. Never publish a body, key, code or URL.
- Covers the [Moonbase client checks](../docs/moonbase-compatibility.md).

**CLI-35 · Moonfin native download progress**
- Use CLI-34's servers and accounts. On each native phone, desktop or TV
  app that offers downloads, try Original and a lower quality. Record
  unavailable controls separately. Check offline playback of the result.
- On Bosh and the plugin, compare a running encode's play session and percentage
  with the visible progress and estimate. Start another on a second device.
  Neither device should show the other's job. Interrupt, resume, cancel,
  complete and fail a transfer. Repeat after access removal and sign-out.
- On Bosh, allow just one Moonfin device and enable conversion. Check
  that the second device can't download. Turn conversion off and check
  Original still works on the first. Retry a broken conversion from the
  start. Check the resume point with activity reporting on. With an empty
  list or absent progress route, check for a usable download without an
  invented estimate. Record the actual file and player behavior
  separately from a server response.
  Covers [download progress](jellyfin.md#moonbase-similar-titles-and-download-progress).

**CLI-36 · Synchronized playback in several rooms**
- Use a test account with two paired Apple TVs over AirPlay. Repeat
  with a browser and a TV, then two browsers, as the clients support it.
  Start a movie, pause and resume several times, seek both ways,
  buffer one player for over ten seconds and let it catch up. Remove
  one device and join again. Check the others keep their sound choices.
- Force video conversion at the same quality and tracks on compatible
  players. Check Dashboard counts one conversion. Change one player's
  quality, check for two, then stop that player. Verify the first keeps
  playing and stopping the last leaves no conversion running.
- Repeat with cold and recent timing estimates. For 30 continuous minutes
  compare the earliest and latest playheads at the same instant. Aim for
  99% of steady playback within 20 ms, a median of at most 5 ms and a
  95th percentile of at most 15 ms. Record coverage, uncertainty, time
  outside 20 ms, corrections and changes of speed. Measure each recovery
  from the control, including the wait for media. Aim for two seconds
  after resume or seek. Check rendered output and sound separately.
- Check a sleeping TV, a profile that can't see the next movie and an older player that
  cannot join. The older player must never start on its own.
- Check a second home account sees only the shared TV and can stop
  it without stopping the group. Stop from the original account
  and check all the players close. Try an ordinary cast afterward.
- Repeat with a synthetic live channel, a saved group and a one-time
  selection. Check a late join after the playlist rolls, time shifts,
  an expired pause, Back to live, rapid channel changes, a feed break
  and reconnect. Verify one connection and compatible output, separate
  viewer keys and uninterrupted recording. Check a revoked profile,
  busy TV and a failed join. Back out during startup. Repeat at the
  profile limit with the same devices in reverse order. Stop one TV
  from another home account. Stop the group from the small player,
  then try a single-device cast. Check the live label and holds on a
  stream with widely spaced keyframes.
- With two Apple TVs on a live channel, record each TV's offset from
  the shared clock and its status for 30 minutes. Check **In sync**
  after three seconds of fresh readings at normal speed within 20 ms
  of each other and 100 ms of the clock. If either goes beyond 100 ms,
  check that the pair loses that status and record the correction.
- For an authorized idle Apple TV, compare the first segment actually
  loaded on each queue replacement with the requested start and reported
  position. Check readiness, pause and rate changes on the rolling HLS
  output. Record receiver software, measured coverage and missing timing.
  Measure broadcast lag, rendered output and speaker delay separately.
- Covers [playing devices](playback.md#playing-devices) and
  [live groups](playback.md#live-tv-groups).

**CLI-37 · Join a running play from a Jellyfin app**
- Sign in to Bosh and an unmodified Jellyfin Web client as the same
  profile. Use the server's own routes with no test adapter. Repeat with
  Jellyfin Media Player. Record the app, version and platform.
- Start an on-demand video in one Bosh browser, then repeat with one
  paired Apple TV, a one-time selection and a saved group. Queue the same
  next title twice. Check SyncPlay lists the running play once. An idle
  group stays available to the remote. Check a second account and a
  different profile see no SyncPlay entry for this play.
- Join through SyncPlay. Watch for a pause, seek or reload on any
  original player. Delay readiness beyond ten seconds on a separate
  attempt. Only the newcomer should fail. Pause during another join.
  Try local stop and resume. Disconnect and rejoin from a fresh list.
  With default correction settings, pause, seek
  both ways while paused and resume from each side. Seek during play.
  Check the queue still has both entries. Advance once and check the
  next occurrence starts once. Try a stale selection for the previous
  occurrence from another app. It must fail without interrupting play.
- Interrupt the original browser's socket during preparation and again
  after the app starts. Reconnect the same tab within ten seconds.
  Repeat with a longer interruption and with a reload. Check the
  surviving player keeps the queue. With only the app playing, check
  History follows its progress past the join point. Leave during a
  seek and during a pause. A local action after disconnect must
  survive a late release.
  On the TV, compare resuming from a frozen frame with resuming after
  a seek. Check a short startup delay and a sustained stall separately.
- Record time to first advance and recovery after each change. Compare
  positions at the same instant throughout steady playback. Flag gaps
  over 100 ms, record the largest and how long they last. Include a
  30-minute run. Check speaker delay separately as in CLI-36.
- Leave from the app. Check the original players continue and keep
  their sound settings. Repeat with an app disconnect. Stop from
  Bosh and check one History entry and resume point per partially
  watched title for this profile. Check a late app report changes
  neither. Verify the saved group's membership never changed.
- Covers [joining from Jellyfin apps](syncplay.md).

## Outside services

**SVC-1 · A lapsed Schedules Direct account**
- Set up: a Schedules Direct connection whose subscription has lapsed
  (or is let lapse), with a guide already kept.
- Do: open Settings → Live TV and the connection's health; use Test;
  open the guide.
- Pass: the connection is offline with `schedulesdirect.lapsed` and its
  date, Test says lapsed, and the guide kept is still served until it
  runs out. Note whether the service still gave a token and the status:
  that isn't documented.
- Covers: [live.md: Schedules Direct](live.md#schedules-direct).

**SVC-2 · Places' country list from DB-IP**
- Set up: the Synology reaching the internet; a phone on mobile data
  signed in.
- Do: in Settings → Network, turn on Places for addresses. Then give it a
  file of your own instead, by `places_file` in `bosh.toml`.
- Pass: the list is downloaded and the phone's session shows its country
  in Activity, with DB-IP credited, while addresses at home show the
  home network. With the file, nothing is downloaded, and a change to the
  file is read again.
- Covers: [ops.md: places for addresses](ops.md#places-for-addresses).

**SVC-3 · Signing in with Tailscale on a real tailnet**
- Set up: Bosh on the Synology (Tailscale's package) and on the Linux VM
  in Docker (the host's `tailscaled.sock` mounted, the host's network),
  each on a tailnet of its own made for the check; on it, a phone and a
  laptop signed in as one user, a tagged device, a device shared in from
  another tailnet, an exit node, and Caddy on an untagged device in front
  of Bosh. Turn Tailscale sign-in on in Settings → Users → Sign-in.
- Do: on the laptop, open Bosh at its tailnet address, sign in with a
  password, link the device's user in Account → Sign-in, sign out; then
  continue as the account; then from the phone. Join with an invitation
  on another user's device. Then try the tagged, shared-in and exit-node
  devices, the server's own browser, Bosh through Caddy, through Tailscale
  Serve, and through Funnel, and at its LAN address.
- Check Settings → Network → Address from the phone on the same Wi-Fi,
  with Serve trusted and a direct endpoint on the home network. Expect
  Passed. Switch to mobile data, wait five seconds and check again.
  Expect Over Tailscale. Repeat on Wi-Fi over a relay and expect the
  same caution. Neither path grants a sign-in through Serve.
- Pass: the linked user's devices offer "Continue as" and sign in with
  one click, never confirming administration; the joined account has a
  password and the link; tagged, shared-in and exit-node devices are told
  why and sign in no other way; Caddy, Serve, Funnel and the LAN address
  never offer Tailscale sign-in.
  Settings shows the tailnet and the server's address on it; with
  `tailscaled` stopped, it says it can't reach it.
- Covers: [accounts.md: Tailscale](accounts.md#tailscale),
  [ops.md: configuration](ops.md#configuration).

**SVC-4 · Requests through real Radarr and Sonarr** (phase 7's exit test)
- Set up: Radarr and Sonarr in Docker, with a local fake Torznab indexer
  and a fake qBittorrent that serve a small test file, each download its
  own bytes, so nothing real is fetched; their root folders the folders of
  Bosh's Movies and TV Shows libraries, seen by another path inside the
  containers. Bosh built from the commit under test, with TMDB. Add Radarr
  and Sonarr in Settings → Automation, and their webhooks.
- Do: Search everywhere for a film that isn't here and request it; request
  a missing season of a show that is; watch both on Requests while they
  download (a download of several minutes, so a read finds it). Fail one
  download in Sonarr (remove it from the queue, blocklisted). Point a
  film's import at a folder outside the library. Restart Bosh while a want
  is on its way.
- Pass: each request is in Radarr or Sonarr within seconds, shows "On its
  way" with its progress and time left, then "Adding to", then "Ready to
  watch", and plays; the season joins the show already there, though
  Sonarr names its folder its own way. The failed one reads "Couldn't get
  it" with Request again. The film outside the library is noted for
  administrators 30 minutes after its file is there. After the restart,
  the connections are read as soon as they open.
- Covers: [automation.md: phase 7](automation.md#phase-7-requests-through-radarr-and-sonarr),
  [web.md: requests and the calendar](web.md#requests-and-the-calendar).

**SVC-5 · Mail server sign-in**
- Use a test mailbox at a provider that supports password authentication.
  In Settings → Connections, test and save with STARTTLS on 587, then
  restart Bosh and test the saved connection.
- Try replacing it with a wrong password. Cancel and test the original
  again. Replace it with TLS on 465 where supported, then disconnect.
- Pass when both secure modes sign in, a refused replacement leaves the
  original working, no test sends mail and disconnection clears the sender.
- With Bosh’s HTTPS address set and mail connected, add a test address
  in Account → Email. Open the message in HTML and plain text. Check
  both links reach that server and ask before verifying. Verify once,
  then check that opening the link again shows no address.
- Covers [the mail server](integrations.md#mail-server) and
  [account email](accounts.md#account-email).

**SVC-6 · Address checks and prompts**
- On a test server at Home only, sign in as owner on a phone on Wi-Fi.
  Invite someone outside the household and approve a Jellyfin app with
  Quick Connect. Check that each offers address setup once across devices.
  Opening setup from the invitation should leave its link available.
- Set a test name in Settings → Network → Address. Check from home
  immediately, reload when asked and repeat. Verify the phone check
  from mobile data still has its own report.
- Remove the test DNS record and let its cache expire. Check Address
  health after a network change and again the next day. Administrators
  should hear about it once it has failed for a day, not before. Restore
  DNS and check recovery within 15 minutes.
- Put a real reverse proxy that sends `X-Forwarded-For` in front of the
  server and take it off Reverse proxies' list. Check from a phone on Wi-Fi,
  then on mobile data. Each time the phone should say Bosh can't tell where
  it is, Settings should name the proxy and say Not checked, and the same
  code should still work.
- As the owner, choose Trust there. The same code should show again. On the
  phone's open page, choose Check again on Wi-Fi: it should say the phone is
  at home. Turn Wi-Fi off and check again: it should pass.
- Covers [the address checks](remote.md#the-check).

**SVC-8 · An HDHomeRun added by name**
- Set up: an HDHomeRun on the same network as Bosh, whose computer finds
  `hdhomerun.local` (or `<device id>.local`) by name.
- Do: in Settings → Live TV → Providers, add it by that name in place of
  its IP address. Watch a channel. Give the tuner another IP address on
  the router, restart it, wait for it to answer by name again, refresh the
  provider and watch again.
- Pass: Test counts the tuner's channels, as many as when it's added by its
  IP address, and they play before and after its address changes.
- Covers: [live.md: providers](live.md#providers).

**PLX-1 · Moving in from a real Plex server** (a Plex Media Server the
owner's Plex account owns, with a Plex Pass for the DVR)
- Set up: on Plex, a movie and a show library; a Home of three (a managed
  user with "little kid", a member with a PIN); watched, part-watched and
  rated titles for each. Edit a movie's summary, title and content rating;
  upload a poster, a background, and a show's logo; give a season a
  background. Add labels, and the `Overlay` label to one poster. Make a
  manual collection with its own order, sort title and poster, promoted
  to Home and Recommended in library; a smart collection on genre and
  year; one on something this server can't express (title begins with);
  one Kometa made. Make video playlists for two people, one smart; and a
  music playlist. Analyze a few episodes for intro and credits markers.
  Behind Threadfin with free streams and their guide, set up the DVR and
  make a series rule (start 2 minutes early, keep the latest 5) and a
  rule on a channel this server's Live TV won't have.
- Do: set up Live TV here with the same playlist and guide; move in with
  everything on; then Move in again.
- Pass: as part 1's checks in #363; and the collections, in order, with
  their sort titles and rows (the poster left behind, the report saying
  so), the smart one translated and listing what Plex lists, the
  untranslatable one as Plex lists it with why in plain words, Kometa's
  marked as kept by a tool without naming it; each person's video
  playlists, the music one left behind; the edits as the owner's,
  surviving Refresh metadata; the pictures, but not the overlaid poster;
  markers for the analyzed episodes in the report's count, with Skip
  intro offered on them in the player; each person's Plex plays in
  Activity → History, marked "Played on Plex"; the series rule with its padding and keep, the
  other listed with its channel. Move in again makes nothing twice, and a
  collection removed here stays removed. The report and log hold no Plex
  token.
  Note: whether listings give `Field` (or only the item's own page);
  whether `includeMarkers=1` works on listings; the field name Plex locks
  for a logo; the shape of `media/subscriptions` and its settings, and
  what it answers without a Plex Pass; the guid Plex gives a DVR rule's
  program (Gracenote's `SH…`/`EP…` ids, matched to the guide's
  `SH…0000`); the units Plex uses for `duration` in filters; and whether
  `>>=` is "greater than" or "at least".
- Covers: [moving-in.md: the library's care](moving-in.md#the-librarys-care),
  [smart collections](moving-in.md#smart-collections-and-playlists),
  [recording rules](moving-in.md#recording-rules).

**PLX-2 · A shared Plex account reads the original** (before the owner
decides on friends' Plex shares; the household's own Plex doesn't wait for
it;
[considered/media-server-sources.md](considered/media-server-sources.md#plex))
- Set up: PLX-1's Plex Media Server (the owner's account, with its Plex
  Pass), on the current release; a second Plex account (a test one) it shares a movie library
  with, with "Allow downloads" off. Sign the test account in with
  `python-plexapi` and take the server's token for it from
  `/api/v2/resources`.
- Do: on the local network, as the test account, call
  `/video/:/transcode/universal/decision` for a movie with direct play,
  then fetch its part (`/library/parts/{part}/{changestamp}/file.mkv`)
  with `Range: bytes=0-1023`, once without `download=1` and once with it.
  Then turn "Allow downloads" on and do both again.
- Pass: without `download=1`, `206` with 1,024 bytes whether downloads
  are allowed or not; with it, `403` while they're off. Note the server's
  version, whether listings show the shared account `Part.file` paths,
  whether the test account can open `/:/websockets/notifications`, and
  whether a file renamed on Plex keeps its part id.
- Covers: [considered/media-server-sources.md: Plex](considered/media-server-sources.md#plex).

**PLX-3 · Plex's remote playback check** (before the owner decides on
friends' Plex shares, as PLX-2 is; with PLX-2's test account;
needs a second network, such as a phone's hotspot, and a second Plex
server, in a VM, signed in to a Plex account with no Plex Pass, sharing a
movie library with the test account, which has no pass either; both
servers with remote access on through a forwarded port, not Plex's relay,
whose low speed would confuse the result)
- Do: from the second network, as the test account, at each server's
  remote address: list the library, then ask for a part (without
  `download=1`) and for a conversion
  (`/video/:/transcode/universal/start.m3u8` at 4 Mbps), and let the
  conversion run five minutes fetching segments, with no `/:/timeline`
  reports. First the passless server, then PLX-2's (with PLX-1's Plex
  Pass, which covers everyone it shares with).
- Pass: this is a finding, not a pass or fail. Write down which requests
  each server refused, with their status, the line each left in
  `Plex Media Server.log` (`(WAN)` or `(LAN)`), and whether the
  conversion kept running without timeline reports. Expected: listing
  works on both; the part and the conversion are refused `403` by the
  passless server and answered by PLX-2's.
- Covers: [considered/media-server-sources.md: Plex](considered/media-server-sources.md#plex).

**SVC-7 · Notification delivery**
- Set up a test household with a verified main profile, a second profile,
  a mail server, an ntfy topic and a Discord webhook in a private test channel.
- Enable all three services for everyone. Send a test from Account →
  Notifications. Try shared administrator destinations separately. Change
  the account password while notifications are paused, then turn the services off.
- Pass when the test reaches the selected destinations, the second profile
  has no email option, only the verified mailbox and private Bosh and push
  channels receive the password notice, and paused destinations stay silent.
- Covers [notifications](notifications.md#the-notifier-role).

## Other systems

**FRE-1 · FreeBSD isn't watched** (only when someone builds it there; it
isn't a release platform)
- Do: add a library, then copy a movie in.
- Pass: the debug log says the location isn't watched ("watch with
  kqueue"); the movie appears after Scan now, or at the 6-hour walk.
- Covers: `unwatchable` in `crates/sources-local/src/watch.rs`.

**RKM-1 · Rockchip hardware transcoding** (needs an RK3588 board on
Rockchip's own kernel, which has `/dev/mpp_service`; the bench has none)
- Set up: the ARM64 Docker image with
  [compose.rockchip.yaml](../deploy/docker/compose.rockchip.yaml) and
  `BOSH_ROCKCHIP_GID` set to `stat -c %g /dev/mpp_service` (and
  [compose.rockchip.apparmor.yaml](../deploy/docker/compose.rockchip.apparmor.yaml)
  on a host with AppArmor); a library with an H.264 1080p movie, an HEVC
  10-bit HDR10 movie, an anamorphic DVD (720×576 or 720×480) and an
  interlaced recording.
- Do: start it with `BOSH_LOG=info,transcoder=debug` and read the
  transcoder's `detected` line. Play each movie in a browser at a quality
  that needs converting, seek in each, and play a live channel that needs
  converting if a tuner is set up.
- Pass: the `detected` line lists `h264_rkmpp` and `hevc_rkmpp`. The
  H.264 movie's FFmpeg command (logged at debug) decodes with `-hwaccel
  rkmpp`, scales with `scale_rkrga` and encodes with `h264_rkmpp`; the
  HDR10 one is tone mapped on the processor from RGA's 10-bit frames
  and encoded by MPP; the DVD plays with its picture's shape, not
  squashed; the interlaced recording is deinterlaced on the processor;
  seeks keep playing; the dashboard counts the conversions as the
  hardware's. `top` shows FFmpeg using far less processor than x264
  would. The log has no "Rockchip's MPP can't read the device tree"
  warning and Settings → Playback no notice of it; started once without
  `compose.rockchip.yaml`'s `security_opt` (and once without the AppArmor
  add-on, on such a host), it has both, the warning naming the option
  left out, and the `detected` line lacks `hevc_rkmpp`. Note the board,
  its kernel and how many 1080p conversions keep up at once.
- Covers: [playback.md: the transcoder](playback.md#the-transcoder),
  [deploy/docker/README.md](../deploy/docker/README.md#hardware-transcoding).

**RKM-2 · Rockchip keeps Dolby Vision, turned and 8-bit HDR video on the
chip** (needs an RK3588 board as RKM-1 does; the bench has none)
- Set up: RKM-1's, with OpenCL working on the board's Mali GPU (the
  `detected` line lists it among the tone mappers), and a library with a Dolby Vision profile 5 movie
  and a profile 8.1 one in Matroska, the profile 5 one also as a bare
  `.hevc` stream, a phone's portrait video (turned 90 or -90), a front
  camera's mirrored portrait video, and an HDR10 movie stored in 8 bits.
- Do: start it with `BOSH_LOG=info,transcoder=debug`, read the
  transcoder's `detected` line, and play each in a browser at a quality
  that needs converting.
- Pass: the `detected` line ends with `Dolby Vision's metadata from
  Rockchip's decoder, turned pictures turned by RGA`. Both Dolby Vision
  movies decode with `-hwaccel rkmpp`, come to memory through
  `scale_rkrga=…format=p010le…,hwdownload` and are tone mapped by
  `tonemap_opencl` with the right colors (not the purple and green of
  profile 5 read without its metadata); the bare stream is decoded on the
  processor, its job's warning naming presentation times. The portrait
  video plays upright, not on its side or turned twice, its command
  setting `-display_rotation:0 0` and turning with
  `vpp_rkrga=…:transpose=…`; the mirrored one plays as the phone showed
  it, decoded on the processor, its warning saying it is mirrored as well
  as turned. The 8-bit HDR movie decodes with `-hwaccel rkmpp` into P010.
  Where a start-up test failed instead, the log says which and what
  FFmpeg said; note the board, its kernel and its FFmpeg.
- Covers: [playback.md: the transcoder](playback.md#the-transcoder),
  [TRANSCODER.md: Rockchip](../docs/TRANSCODER.md#rockchip).

**NVD-1 · HDR and subtitles on an NVIDIA GPU** (needs a Linux machine or
VM with an NVIDIA GPU; the bench has none)
- Set up: the Docker image with the GPU passed through
  ([deploy/docker/README.md](../deploy/docker/README.md#hardware-transcoding)),
  with `NVIDIA_DRIVER_CAPABILITIES=compute,video,utility` (no `graphics`,
  so no Vulkan: with it, libplacebo tone maps, as it should);
  a library with an HDR10 movie with a PGS track and an SRT one, an HDR10
  file with no mastering display or content light levels, and a Dolby
  Vision profile 8.1 movie.
- Do: start it with `BOSH_LOG=info,transcoder=debug` and read the
  transcoder's `detected` line. Play each in a browser at a quality that
  needs converting to H.264, then the first again with each subtitle track
  burned in. Read each job's status in Activity and its FFmpeg command.
- Pass: the `detected` line's tone mappers include `tonemap_cuda`. Each
  job says `tonemap: tonemap_cuda` and `pipeline: gpu`; its command
  decodes with `-hwaccel cuda`, scales with `scale_cuda=…:format=p010le`,
  tone maps with `tonemap_cuda=tonemap=bt2390:tonemap_mode=max:desat=0…`
  (`peak=100` for the file without metadata) and encodes with
  `h264_nvenc`, with no `hwdownload`. The file without metadata isn't far
  too dark. The PGS track is laid on with `overlay_cuda`, the SRT one with
  `subtitles_cuda`, both still `pipeline: gpu`. Seeks keep playing.
  `nvidia-smi` shows the GPU's decoder and encoder busy and FFmpeg using
  little processor. Where a start-up test failed instead, the log says
  which and what FFmpeg said; note the GPU, its driver and how many 4K
  HDR conversions keep up at once. Started again with the image's own
  `NVIDIA_DRIVER_CAPABILITIES`, the HDR10 movie says `tonemap:
  libplacebo`.
- Covers: [playback.md: HDR and Dolby Vision](playback.md#hdr-and-dolby-vision),
  [TRANSCODER.md: on NVIDIA's GPU and the
  Mac's](../docs/TRANSCODER.md#on-nvidias-gpu-and-the-macs).

## Waiting

The owner runs these checks on the reference machines. FRE-1 waits for
someone building on FreeBSD. A result on another machine can help
diagnose problems before the reference run.

- **1a and 1b**: SYN-1 to SYN-5, MAC-1, SHR-1 to SHR-5 and CLI-1 to
  CLI-7; and, on the secondary machines before a release, LIN-1 to LIN-5,
  WIN-1 to WIN-4 and PI-1 to PI-3.
- **The Synology package**: SYN-6.
- **1b2, Shows**: CLI-11.
- **1b3, Activity**: SYN-7 and CLI-13.
- **Drives mounted inside a library's folder**: SHR-7.
- **Files that can't be read now**: SHR-8.
- **Seek previews cut short**: SHR-6, and CLI-3 again for its `.ts`
  recording.
- **Live TV**: CLI-8, CLI-9, CLI-10 and SVC-1; casting a channel,
  CLI-14 and CLI-15; an HDHomeRun added by name, SVC-8.
- **Jellyfin apps**: CLI-10 (subtitles), CLI-12 (discovery), CLI-16
  (seek previews), CLI-28 (Google Cast), CLI-31 (Swiftfin and Moonfin),
  CLI-32 (Infuse), CLI-33 (Home Assistant), CLI-34 (Moonfin native apps),
  CLI-35 (Moonfin downloads) and CLI-37 (Jellyfin Media Player, paired TV,
  stalls and speaker timing after the [browser run](../bench-results/2026-12-30-mac.md)).
  Jellyfin Media Player and
  Jellyfin for Android TV on Fire TV wait for their first run through
  [the apps' checklist](jellyfin.md#apps-tested), which has no check here yet.
- **Rockchip hardware transcoding**: RKM-1 and RKM-2, which also wait
  for an RK3588 board.
- **HDR and subtitles on the GPU with Pley's FFmpeg 9.1**: MAC-2, and
  NVD-1, which also waits for a machine with an NVIDIA GPU.
- **HDR on the processor with Pley's FFmpeg**: LIN-6.
- **Moving in from Plex**: PLX-1, and CLI-17 and CLI-26 for its markers.
- **Built ahead for phase 1c**: CLI-17 (markers), CLI-18 (collections, box sets, playlists and
  favorites), CLI-19 (resized pictures) and SYN-8 (seek previews on
  VAAPI).
- **Live TV's 1080p feed**: CLI-20.
- **Game controllers**: CLI-21.
- **Arrows in TV mode and on a controller**: CLI-27.
- **The swipe back with a dialog open**: CLI-29.
- **Places for addresses**: SVC-2.
- **Signing in with Tailscale**: SVC-3.
- **Mail server sign-in**: SVC-5.
- **Address checks and prompts**: SVC-6.
- **Notification delivery**: SVC-7.
- **Requests through Radarr and Sonarr**: SVC-4, [passed on a Mac with both
  services in Docker](../bench-results/2026-12-18-mac.md). Repeat on the reference
  machines before a release.
- **Before friends' Plex shares are decided** (under consideration): PLX-2 and PLX-3.
- **[Offline downloads](web.md#offline-downloads)**: CLI-22 (iPhone storage),
  CLI-23 (Android Background Fetch) and CLI-24 (notifications).
- **Recordings downloaded**: CLI-25.

## Results

Each run is written up in `bench-results/`, one Markdown file per machine
and day, named `<date>-<platform>.md` (`2026-12-01-synology.md`; a second
run that day, after a fix, adds `-2`), from the
template in [bench-results/README.md](../bench-results/README.md). It
records:

- the commit tested, and how it was installed;
- the machine: its kind, system and version, processor and memory, and
  the disks or shares used;
- each check run, by name, with pass, fail or not run, and notes: times,
  the app and version, what a client showed;
- what failed, with a link to the issue or pull request that follows it.

It names kinds of machine, never a person's: no addresses, host names,
user names or keys ([practices.md](practices.md#devices)). A release's notes say which
checks ran and on what ([practices.md](practices.md#releases)).
