# bosh-transcoder

From Pley's docs/TRANSCODER.md (https://github.com/pley-media-server/pley,
commit 3eb451cce; Rockchip from commit f1abe05b7, #361; the automatic preset's
rework from commit b1699ddf1, #301; CUDA and Metal from commit 280997b26,
#468), Copyright (c) 2026 the Pley authors,
AGPL-3.0-only.

`bosh-transcoder` is the part of Bosh that runs FFmpeg. It probes media,
makes HLS streams (transcodes and remuxes) and whole-file conversions, tone
maps HDR or keeps it, burns in and extracts subtitles, makes thumbnails, seek
previews and live channels, and indexes keyframes.

It is a separate program, and the only one in Bosh that runs FFmpeg. The
server runs it as a child process, or connects to one elsewhere, and
talks to it only through the HTTP API below. The request and response types
are in the `transcoder-api` crate (`crates/transcoder-api/src/lib.rs`),
with every field.

This page is for people who run a transcoder on its own, write a client for
it, or work on it.

**Contents**

- [Running](#running): flags, [managed and external mode](#managed-and-external-mode), [work folder](#work-folder), [authentication](#authentication), [errors](#errors)
- [Endpoints](#endpoints): [info](#info-and-capabilities), [media](#media), [subtitles](#subtitles), [background work](#background-work), [jobs](#jobs)
- [Conversions](#conversions) · [Live channels](#live-channels)
- [How HLS jobs work](#how-hls-jobs-work): segments, throttling, [the automatic preset](#the-automatic-preset), housekeeping, renditions, bitrates, [segments in memory](#segments-in-memory)
- [Transcoding features](#transcoding-features): encoders, hardware decoding, tone mapping, HDR, subtitles, audio, remux, Dolby Vision
- [Audio fingerprints](#audio-fingerprints) · [Reading ahead](#reading-ahead) · [Background work and playback](#background-work-and-playback)
- [Metrics](#metrics) · [Benchmark](#benchmark) · [License](#license)

## Running

```
bosh-transcoder [OPTIONS]
```

| Flag | Env | Default | Meaning |
|---|---|---|---|
| `--listen <ADDR>` | `BOSH_TRANSCODER_LISTEN` | `127.0.0.1:7540` | Address to listen on. Port 0 picks a free port. |
| `--token <TOKEN>` | `BOSH_TRANSCODER_TOKEN` | none | Shared secret, at least 16 characters. Required unless `--listen` is a loopback address. Prefer the env var: every account can read a command line. |
| `--work-dir <DIR>` | `BOSH_TRANSCODER_WORK_DIR` | `bosh-transcoder` in the user's cache folder | Segments and caches ([Work folder](#work-folder)). |
| `--ffmpeg <PATH>` | `BOSH_FFMPEG` | `ffmpeg` from `PATH` | FFmpeg binary. |
| `--ffprobe <PATH>` | `BOSH_FFPROBE` | `ffprobe` from `PATH` | FFprobe binary. |
| `--max-jobs <N>` | `BOSH_TRANSCODER_MAX_JOBS` | 8 | Concurrent FFmpeg transcodes (transcode slots). |
| `--max-hw-jobs <N>` | `BOSH_TRANSCODER_MAX_HW_JOBS` | 8 | Concurrent hardware encoder sessions. Extra jobs encode in software. |
| `--cpu-decode <auto\|never>` | `BOSH_TRANSCODER_CPU_DECODE` | `auto` | Whether the CPU may decode jobs the GPU can't keep ahead ([Sharing the GPU](#sharing-the-gpu)). |
| `--probe-concurrency <N>` | – | 8 | Concurrent probes, half of them at most for files on one drive. Subtitle extractions and other quick FFmpeg runs take half as many for each drive, and as many again for players ([Drives that don't answer](#drives-that-dont-answer)). |
| `--max-previews <N>` | `BOSH_TRANSCODER_MAX_PREVIEWS` | 5 (1 where runs can't be paused: macOS) | Seek-preview sets made at once, 1 to 16; files on one drive have half of them, rounded up, and both of two ([Media](#media)). Pley's server sent no more: one for a title someone opens, four for the libraries. 1 makes them one at a time. |
| `--announce` | – | off | Print `{"event":"listening","addr":"…"}` on stdout once ready. |
| `--exit-with-parent` | – | off | Exit when stdin closes (managed mode). |
| `--redetect` | – | off | Ignore the cached capability detection. |
| `--log <FILTER>` | `BOSH_LOG` | `info` | Log filter, e.g. `info` or `debug`. |
| `--log-format <text\|json>` | – | `text` | How log lines are written: for people, or one JSON object each, as the server keeps them. |
| `--license` | – | – | Print the license notice and exit. |

Other environment variables:

- `BOSH_VAAPI_DEVICE`: the VAAPI render node (default: the first Intel or
  AMD one), and Quick Sync's on Linux unless it is another maker's GPU
  (default: the first Intel one; [Quick Sync on Linux](#quick-sync-on-linux)).

### Managed and external mode

- **Managed (default).** The server starts
  `bosh-transcoder --listen 127.0.0.1:0 --announce --exit-with-parent
  --work-dir <data>/transcode` from the server binary's folder (or the
  server's `--transcoder`, `BOSH_TRANSCODER` or `transcoder` in
  `bosh.toml`), with a token made for each start in its environment and the
  server's FFmpeg paths, if set, in `BOSH_FFMPEG` and `BOSH_FFPROBE`. It
  reads the announced address, speaks to it only if it's a loopback one,
  and restarts the transcoder with backoff (1 s, doubling to a minute) if it
  dies. The transcoder exits with the server; its log is the data folder's
  `logs/transcoder.log`, written as JSON (`--log-format json`).
- **Upgrading a transcoder given by hand.** The server starts the one it's
  given with the flags of its own release: a build from before Settings →
  Logs refuses `--log-format` and doesn't start, so Playback shows the
  transcoder down. Upgrade it with the server; the bundled one always
  matches.
- **External.** Start the transcoder yourself (on a computer with a GPU, say)
  with its token in `BOSH_TRANSCODER_TOKEN`. The server's setting for its
  address and token comes with Settings → Playback
  ([playback.md](../specs/playback.md#the-transcoder)); Bosh doesn't speak
  to one yet.

### Work folder

Default: `%LOCALAPPDATA%\bosh-transcoder` on Windows,
`~/Library/Caches/bosh-transcoder` on macOS, `$XDG_CACHE_HOME/bosh-transcoder`
or `~/.cache/bosh-transcoder` on Linux.

| Path | Holds | Pruned |
|---|---|---|
| `jobs/<id>/` | a job's segments on disk | [Housekeeping](#housekeeping); emptied at start |
| `live/<id>/` | a live channel's segments | a sliding window; emptied at start |
| `conversions/` | converted files | unused 7 days, then past 64 GB |
| `keyframes/` | keyframe indexes | unused 90 days, then past 256 MB |
| `subtitles/` | converted and extracted subtitles, picture tracks and burned-in text tracks as `.mks`, those only FFmpeg can read as `.ass`, fonts attached to files | unused 60 days, then past 512 MB |
| `trickplay/` | seek-preview sheets | unused 1 day, then past 1 GB |
| `libplacebo/` | libplacebo's compiled shaders | unused 30 days, then past 128 MB |
| `capabilities.json` | the cached encoder and filter detection | see [Encoders](#encoders) |

- The caches are pruned every hour, first two minutes after start: entries
  unused past their age, then the least recently used until the folder fits.
  Reading an entry counts as using it.
- A subtitle track kept [as far as it goes](#ffmpeg-fallback) (`.cut`) is dated by
  when its file was read for it last, not by its use.
- Temporaries left by a crash go after 3 hours untouched (a long subtitle pass
  touches its outputs every 10 minutes, and seek previews their folder, even
  while paused). A seek-preview set made in part is kept and counted as a set
  is (a day), for its next run to go on with; one being made (marked in
  the last 20 minutes) is neither counted nor removed for the size.
- What the transcoder keeps here is private to its user, live channels'
  segments included, and so is the work folder when the transcoder creates
  it or it is the default. A folder that already exists (such as `/tmp`)
  keeps its permissions.
- In a work folder other accounts may write in (on Unix, one that isn't the
  transcoder's account's or that its group or others may write in; on
  Windows, one whose permissions are the drive's), a link or a junction in
  place of one of these is removed at start rather than followed, segments'
  folders are checked again before each job and channel, and the caches'
  clean-up leaves alone one that becomes a link later. In any other work
  folder, a cache may be a link the transcoder's account made, to keep it on
  another disk. On Unix, one another account made first can't be made
  private, and the transcoder doesn't start.

### Authentication

- With a token, every endpoint except `GET /health` needs
  `Authorization: Bearer <token>`.
- Without a token (loopback addresses only), only requests whose `Host` is
  `localhost`, `127.0.0.1` or `[::1]` (any port) are answered, which blocks
  DNS rebinding. Other accounts on the same computer can still reach it: give
  it a token where that matters.

### Errors

Errors are `{"code": "...", "message": "..."}`:

| Status | Code | Meaning |
|---|---|---|
| 400 | `bad_request` | invalid request |
| 401 | `unauthorized` | missing or wrong token |
| 403 | `forbidden` | no token, and the request is addressed to another host than this computer |
| 404 | `job_not_found` | unknown job (expired, deleted, or the transcoder restarted) |
| 404 | `not_found` | unknown file, or segment out of range |
| 500 | `no_sound` | A seek past the usable sound. Other readers can keep playing. |
| 500 | `no_picture` | A seek past the picture. Other readers can keep playing. |
| 500 | `ffmpeg_failed` | FFmpeg or FFprobe could not process the file |
| 500 | `unread` | the file can't be read now, or not to its end (its share dropped, a disk's read error, no permission): worth asking again later |
| 500 | `internal` | anything else (FFprobe could not be started, say) |
| 503 | `busy` | every transcode slot is in use, or the transcoder is shutting down |
| 504 | `timeout` | the operation took too long (a segment not ready in 45 s, say) |

## Endpoints

`?` marks an optional field.

| Method | Path | What |
|---|---|---|
| GET | `/health` | `ok`. Needs no token. |
| GET | `/v1/info` | `TranscoderInfo`: version, capabilities, limits |
| GET | `/v1/status` | `TranscoderStatus`: counters, processes, jobs, live channels, load ([Metrics](#metrics)) |
| GET | `/metrics` | Prometheus text format |
| POST | `/v1/probe` | `MediaInfo` of a file |
| POST | `/v1/thumbnail` | one frame, `image/jpeg` |
| POST | `/v1/cover` | embedded cover art |
| POST | `/v1/trickplay` | make seek-bar preview sheets |
| GET | `/v1/trickplay/progress` | how far the sets being made have read |
| GET | `/v1/trickplay/{id}/{n}.jpg` | preview sheet `n` |
| POST | `/v1/subtitles` | a text subtitle track as `text/vtt` |
| POST | `/v1/subtitles/mks` | a subtitle track copied into a Matroska file of its own |
| POST | `/v1/keyframes` | index a file's keyframes |
| POST | `/v1/prefetch` | read ahead what a playback reads first |
| POST | `/v1/hold` | pause background work while a direct play starts |
| POST | `/v1/fingerprint` | Chromaprint values of part of the audio |
| POST | `/v1/frames` | darkness and contrast of key frames, for credits detection |
| POST | `/v1/jobs` | create an HLS job |
| GET | `/v1/jobs` | every job's `JobStatus` |
| GET | `/v1/jobs/{id}` | one job's `JobStatus` |
| DELETE | `/v1/jobs/{id}` | `204`: kill its FFmpeg, delete its segments |
| POST | `/v1/jobs/{id}/touch` | `204`: keep a paused session alive |
| POST | `/v1/jobs/{id}/bitrate` | change a transcode's video bitrate as it plays |
| GET | `/v1/jobs/{id}/index.m3u8` | HLS VOD playlist |
| GET | `/v1/jobs/{id}/master.m3u8` | multivariant playlist |
| GET | `/v1/jobs/{id}/{n}.ts` | MPEG-TS segment `n` |
| GET | `/v1/jobs/{id}/init.mp4` | an fMP4 job's initialization segment |
| GET | `/v1/jobs/{id}/{n}.m4s` | fMP4 segment `n` |
| GET | `/v1/jobs/{id}/v{k}.m3u8` | rendition `k`'s playlist |
| GET | `/v1/jobs/{id}/v{k}-{n}.ts` | rendition `k`'s segment `n` (`v{k}-init.mp4`, `v{k}-{n}.m4s` for fMP4) |
| POST | `/v1/conversions` | convert a whole file |
| GET | `/v1/conversions/{id}` | `ConversionStatus` |
| DELETE | `/v1/conversions/{id}` | `204`: stop its FFmpeg, delete the file |
| GET | `/v1/conversions/{id}/prefix/{attempt}/{start}/{end}` | an immutable interval of one MP4 attempt |
| GET | `/v1/conversions/{id}/file` | the converted file |
| POST | `/v1/live` | `LiveRequest` → `201 LiveCreated {id}`: a live channel |
| GET | `/v1/live` | every live channel's `LiveStatus` |
| GET | `/v1/live/{id}` | one live channel's `LiveStatus` |
| DELETE | `/v1/live/{id}` | `204`: stop it, delete its segments |
| PUT | `/v1/live/{id}/input` | the channel's MPEG-TS as it comes; answered `204` when it ends |
| GET | `/v1/live/{id}/index.m3u8` | its live playlist, once 2 s of media is made |
| GET | `/v1/live/{id}/s{n}.ts` | its segment `n` |

### Info and capabilities

`GET /v1/info` returns `TranscoderInfo`:

| Field | Meaning |
|---|---|
| `name`, `version`, `api_version` | the program and its API version |
| `commit` | the build's short hash, when known |
| `license` | the program's license, as SPDX: `AGPL-3.0-only` |
| `source` | where its source can be obtained: Bosh's repository, or a changed build's own |
| `started_at_ms` | start time |
| `capabilities` | what this transcoder and its FFmpeg can do (below) |
| `limits` | `max_jobs`, `max_hw_jobs` |
| `memory` | `{available, reason?, path?, budget_bytes}`: whether segments can be kept in memory ([Segments in memory](#segments-in-memory)) |

`capabilities`, every field always sent: the server talks only to a transcoder of
its own release ([ops.md](../specs/ops.md#upgrades)), so what every build of it
does (master playlists, Matroska subtitle tracks, conversions, variants, live
channels, fMP4 segments, previews' progress, remote inputs, sample rates) isn't
a flag:

| Field | Meaning |
|---|---|
| `ffmpeg_available`, `ffprobe_available`, `ffmpeg_path`, `ffprobe_path`, `ffmpeg_version` | the binaries found |
| `encoders` | video encoders that passed a test encode, best first; `main10` on HEVC ones that passed in 10 bits too; `max_sizes` (`[[width, height], …]`, the frames each fits within) on those that stop short of 4K ([Rockchip](#rockchip)); `reorder_frames` on hardware ones, the frames each shows a keyframe after it decodes it ([Encoders](#encoders)) |
| `hwaccels` | decoding hwaccels `ffmpeg -hwaccels` reports |
| `tonemappers` | working tone mappers, best first: `libplacebo`, `opencl`, `zscale` (the CPU's, whichever filter runs it) |
| `tonemapx`, `tonemap_lut` | the CPU also tone maps with `tonemapx` (pley-ffmpeg, jellyfin-ffmpeg) or `tonemap_lut` (pley-ffmpeg), in place of `zscale` ([On the CPU](#on-the-cpu)); `tonemap_lut` only on a Mac whose GPU tone maps |
| `dolby_vision` | Dolby Vision profile 5 renders with correct colors: by libplacebo, `tonemap_opencl` with BT.2390's curve or pley-ffmpeg's `tonemapx` |
| `vulkan_decode` | codecs the GPU decodes straight into Vulkan memory, for libplacebo |
| `vulkan_encode` | `h264_vulkan` encodes libplacebo's output on the GPU |
| `gpu_pipelines` | GPU-only decode → scale → encode pipelines, with the codecs each passed for, and `main10`: those Quick Sync's keeps in 10 bits into its HEVC Main 10 encoder (HDR kept); `p010` and `to_memory`: those Rockchip's scaler brings to memory in 10 bits and in 8 ([Rockchip](#rockchip)) |
| `qsv_tonemap` | Quick Sync's scaler (VAAPI's `tonemap_vaapi` on Linux) tone maps HDR10 its decoder decoded into `h264_qsv` ([Sharing the GPU](#sharing-the-gpu)) |
| `qsv_opencl_dovi` | OpenCL tone maps Dolby Vision by its metadata between FFmpeg's decoder on Direct3D 11 and `h264_qsv`, the frames mapped rather than copied (Windows, pley-ffmpeg and jellyfin-ffmpeg; [Sharing the GPU](#sharing-the-gpu)) |
| `qsv_opencl_hdr10` | The same for HDR10 and HDR10+, by HDR10's static metadata, with HDR10's own curve (BT.2390 on ICtCp's intensity): a test of its own, so that one failing leaves the other ([Sharing the GPU](#sharing-the-gpu)) |
| `rkmpp_dovi` | Rockchip's decoder brings Dolby Vision's metadata from 10-bit HEVC with every frame RGA brings to memory ([Rockchip](#rockchip)) |
| `rga_turns` | RGA turns a picture shown turned as it scales it, from Rockchip's decoder ([Rockchip](#rockchip)) |
| `vaapi_tonemappers` | tone mappers whose frames reach a VAAPI encoder ([VAAPI encoders](#vaapi-encoders)) |
| `vaapi_vulkan_decode` | `vulkan_decode` on the Vulkan device made from the VAAPI one |
| `placebo_fallback_peak` | libplacebo takes `fallback_peak` (Pley's FFmpeg): HDR10 without metadata of its brightness is tone mapped from 1000 cd/m² ([Tone mapping](#tone-mapping)) |
| `opencl_bt2390` | `tonemap_opencl` has BT.2390 (pley-ffmpeg, jellyfin-ffmpeg), and is given it ([Tone mapping](#tone-mapping)) |
| `tonemap_speed?` | `{high, balanced, fast}`: frames a second libplacebo tone maps 4K to 4K at each quality ([libplacebo quality](#libplacebo-quality)) |
| `placebo_software` | libplacebo runs on a CPU's Vulkan (Mesa's llvmpipe), where no GPU is: it tone maps at `fast` ([libplacebo quality](#libplacebo-quality)) |
| `amf_upload` | FFmpeg uploads AMF's frames to the AMD GPU ([AMF on Windows](#amf-on-windows)) |
| `h264_metadata` | FFmpeg has the `h264_metadata` bitstream filter, which writes the color primaries `h264_amf` and the sample aspect ratio `h264_rkmpp` leave out |
| `hevc_metadata` | FFmpeg has the `hevc_metadata` bitstream filter, which writes the sample aspect ratio `hevc_rkmpp` leaves out |
| `rockchip_chip_unknown` | Rockchip's MPP can't read the device tree it tells the chip by, which a container hides, and `hevc_rkmpp` failed its test: it has H.264 and none of HEVC, VP9 or AV1 ([Rockchip](#rockchip)) |
| `subtitle_burn_image`, `subtitle_burn_text` | picture and text subtitles can be burned in |
| `qsv_overlay` | Quick Sync lays picture subtitles on frames it decoded ([Subtitle burn-in](#subtitle-burn-in)) |
| `cuda_tonemap`, `vt_tonemap` | NVIDIA's GPU (`tonemap_cuda`) or the Mac's (`tonemap_videotoolbox`, in Metal) tone maps HDR10 its decoder decoded into its H.264 encoder (NVIDIA's in pley-ffmpeg and jellyfin-ffmpeg, the Mac's in pley-ffmpeg, which scales it in the same pass by its table; [On NVIDIA's GPU and the Mac's](#on-nvidias-gpu-and-the-macs)) |
| `cuda_overlay`, `vt_overlay` | NVIDIA's GPU (`overlay_cuda`) or the Mac's (`overlay_videotoolbox`) lays picture subtitles on frames it decoded ([Subtitle burn-in](#subtitle-burn-in)) |
| `cuda_subtitles`, `vt_subtitles` | NVIDIA's GPU (pley-ffmpeg's `subtitles_cuda`) or the Mac's (pley-ffmpeg's `subtitles_videotoolbox`) lays text subtitles on frames it decoded ([Subtitle burn-in](#subtitle-burn-in)) |
| `readrate`, `readrate_catchup` | `-readrate` and `-readrate_catchup` work ([Throttling](#throttling)) |
| `noise_drop` | the `noise` bitstream filter takes `drop` (FFmpeg 5.1), which cuts copied sound read apart from the video ([Segments on demand](#segments-on-demand)) |
| `chromaprint` | `POST /v1/fingerprint` works |
| `hdr_transcode` | a 10-bit HEVC encoder works: transcodes can keep HDR |
| `trickplay_version` | the version of the seek previews it makes (`TrickplayInfo.version`) |
| `trickplay_runs` | how many seek-preview sets it makes at once |
| `probe_version` | the version of what `POST /v1/probe` reads: it goes up whenever probes read more of a file that servers use (1: the first; 3: where each track ends; 4: the same where a file says how long a track lasts instead; not for `hdr10_metadata` and `hdr10_peak`, which the jobs whose tone mapper is told them read, once a file until a restart), and a server probes again what an older version probed |

### Media

`POST /v1/probe` takes `{path, urgent?}` and returns `MediaInfo`, cached per file
version (path, size, modification time). With `urgent` (someone waits to
play the media), it waits for no playback starting and runs on the slots
of a job's own probe. At most `--probe-concurrency` run at once, but for a
job's own probe of its file (when the server's `media` lacks what the job
needs, such as the start time a remux needs) and a subtitle track's that
someone waits for (`urgent`): two more slots are kept for those, so that they
don't wait in line behind a library scan's. The log says how long each job took to make,
of it probing and reading keyframes, and how long after it its first
segment was out.

FFprobe fails alike on a damaged file and on one that can't be read now (its
share dropped, a disk's read error, no permission). So when it fails, a little
of the file is read, in 16 places from its start to its end. If that fails, or
takes more than a minute, the probe answers `unread`: the file may be fine,
and is asked for again later. If it can be read, FFprobe is run once more, as
a share that reconnects fails only the reads under way. A file it fails on
again, and that can still be read, is damaged, and answers `ffmpeg_failed`.
Making a job and extracting subtitles answer the same way where their own
probe fails.

FFprobe also exits as if all were well when a file can't be read past its
start, and an MPEG-TS file, whose length is read off its end, then seems
shorter. So a little is read of the middle of a file it has read. If that
fails, and does in two places more (a bad sector alone doesn't count), the
probe answers `unread` and isn't cached.

A Matroska or MP4 file, which says how long it is, isn't tried in its middle
while files that don't answer hold every such read of its drive. An address
([Remote inputs](#remote-inputs)) isn't tried either way.

#### Drives that don't answer

A share can hang rather than fail (NFS mounted `hard`, a server that went
away). What asks it about a file then waits for as long as that lasts, and
can't be stopped, so each drive or share has a limited part in what the
transcoder does at once, and files on the others go on:

| At once, for the files of one drive or share | At most |
|---|---|
| Looking a file up, which starts every request that names one | 4, and 4 that someone waits for |
| Reading a file's first bytes, for a probe | 4, and 4 that someone waits for |
| Trying whether a file can be read | `--probe-concurrency` (8), and 2 that someone waits for |
| Probes | half of `--probe-concurrency`, rounded up (4), and 2 that someone waits for: one on the slots kept for those, one on the others |
| Subtitle tracks read through the Cues | half of `--probe-concurrency`, rounded up (4), and as many that someone waits for |
| Pictures read at a seek | the same |
| Subtitle files and attached fonts | 4, and 4 that someone waits for |
| A file's own index of key frames | 4, and 4 that someone waits for |
| Key frame scans | 1 |
| Reading ahead | 1 |
| FFmpeg over a whole file for its subtitles | 1, and 2 that someone waits for |
| FFmpeg over a whole file for a track to burn in, once its job is given up | 1 |
| FFmpeg's quick runs (thumbnails, cover art, subtitle files) | half of `--probe-concurrency`, rounded up (4), and as many that someone waits for |
| Seek-preview sets | half of `--max-previews`, rounded up (3), and both of two; 1 on macOS |
| Fingerprints and the key frames of credits, together | 1 |

- The first three each hold a thread until the drive answers, never one that
  answers requests: 26 at most for each drive by default. A subtitle track,
  the pictures at a seek or a set of seek previews hold 17, reading ahead 5,
  and the other reads one each: about 370 in all for a drive that hangs, were
  every turn taken. An FFmpeg that hangs is stopped at its time limit, and a
  set of seek previews gives its turn back at its own, though the threads that
  read its keyframes stay until the drive answers.
- From subtitle tracks to FFmpeg's quick runs, all drives together have twice
  what one has: one drive alone loses nothing, and one that hangs leaves the
  others as much. Two that hang can hold all of a row. Subtitle files, fonts
  and a file's own index have no limit for all drives.
- Seek previews, fingerprints and the key frames of credits take the
  processor, so all drives together have `--max-previews` sets and 2 of the
  others, and one drive alone doesn't have them all. With `--max-previews`
  at 1 (macOS's default) or 2, a drive that hangs can hold every set's turn
  until their time limit.
- Two shares count apart, on one NAS too.
- An extraction that a player joins has a player's turns from then on, and so
  has a pass over the file that a player's track waits for.
- What waits for a turn holds no other: the drive's comes first, then the one
  all drives share.
- Two shares that hang at once can take every slot for probes, until FFprobe
  is stopped after two minutes.
- A file that isn't told of within a minute, the wait for a turn included, or
  that the system can't tell of now (its share dropped, no permission),
  answers `unread`: it may be fine, and isn't taken for missing. Seek
  previews answer `not_found`, and reading ahead skips it after 10 seconds
  (13 where the drive stops answering part way).
- A job, a conversion or the subtitles someone waits for answer `unread`
  within 55 seconds where the drive of a file they read doesn't answer. The
  server waits 60 (`DRIVE_WAIT` and `ANSWER_WAIT` in `transcoder-api`), so it
  hears of it, and plays another copy where there is one, rather than say that
  the transcoder is busy. Work that is only slow isn't cut short: 45 seconds
  in, the files are looked at, and have ten to answer.
- Addresses count as on one drive.
- A file is looked up by where its path says it is: the mount it is under on
  Linux, the folder in `/Volumes` on macOS, the drive's letter or the share on
  Windows. A path through a symbolic link counts where the link is. Once it
  is found, the system says which drive it is on.

#### Remote inputs

Where a request names a media file by its path, `POST /v1/probe`,
`POST /v1/jobs`, `POST /v1/conversions` and a track of `POST /v1/subtitles`
and `POST /v1/subtitles/mks` take an `http://` address instead: media the
caller relays from elsewhere. The server gives its own address for
what a library's `.strm` file names ([scanning.md](../specs/scanning.md#strm-files)), and
asks the address the file names itself, so no address with a password
reaches FFmpeg's command line.

- Plain HTTP only. FFmpeg is given the address as it is, with
  `-protocol_whitelist http,tcp` and the demuxers allowed for files; it
  asks again from where a connection was cut, and gives up after a minute
  of nothing.
- The address is its own version: caches (keyframes, subtitle tracks,
  fonts) are kept by it, so the caller changes it when its media changes.
- The readers of the transcoder's own (a Matroska file's Cues, an MP4's
  sample tables, subtitle tracks through the Cues, attached fonts) read it
  with ranged requests, one connection at a time: each asks for a bounded
  range (64 KiB after a seek, up to 8 MiB while the reading goes straight
  on) and reads it out, so the caller can keep its connection to where the
  media is. An address that takes no ranges, or sends a chunked answer,
  has no index read: a remux of it is a transcode.
- No packet scan is run for it (`POST /v1/keyframes` answers `404`): only
  what its own index gives is used. Thumbnails, covers, seek previews,
  read-ahead, fingerprints and frame statistics answer `not_found`.
- A picture track read through the Cues is given 10 minutes, and a track
  that FFmpeg has to read the whole media for two hours: the media's size
  isn't known without asking.

`POST /v1/thumbnail` returns `image/jpeg`:

| Field | Meaning |
|---|---|
| `path` | the file |
| `time_ms?` | position of the frame (default: 20 % into the file) |
| `width?` | output width in pixels (default 640) |
| `duration_ms?` | the file's duration, to compute the default position |
| `hdr` | tone map HDR sources ([Frame grabs](#frame-grabs)) |

`POST /v1/cover` takes `{path}` and returns the embedded cover art
(`image/jpeg` or `image/png`).

`POST /v1/trickplay` makes seek-bar previews:

| Field | Meaning |
|---|---|
| `path` | the file |
| `interval_ms?` | time between thumbnails (default 2 to 10 s, by the file's length) |
| `width?` | thumbnail width in pixels (default 320) |

It returns `TrickplayInfo {id, interval_ms, width, height, columns, rows,
count, sheets, cut_short, version}`. Thumbnail `k` shows the video at `k × interval_ms`;
each sheet holds `columns × rows` of them, left to right, top to bottom.
`GET /v1/trickplay/{id}/{n}.jpg` returns sheet `n` (`0` to `sheets - 1`).

- Only keyframes are decoded, and each thumbnail is the last one before the
  middle of its time and the next one's. The film's last keyframe fills the
  thumbnails after it. HDR and Dolby Vision are tone mapped with libplacebo
  when available.
- A Matroska or WebM file's keyframes are read through its Cues: only those
  shown, a few hundred reads instead of the whole file. FFmpeg gets them on
  its standard input as a Matroska stream of their own. This gives way to a
  read of the whole file, which takes as long as its disk or share takes to
  give it, where:
  - the Cues aren't in the seek head or before the clusters, are damaged,
    don't say where the blocks are in their clusters, list no keyframe for
    30 s, or list fewer than one for every two thumbnails;
  - a block they point at isn't the keyframe they say, or is over 8 MB;
  - the video is an AVI codec's (`V_MS/VFW/FOURCC`), whose blocks say when
    they are decoded, not shown;
  - it is H.264 with open GOPs, whose keyframes FFmpeg may lose when it gets
    no other picture. HEVC's are sent marked as starting a stream (CRA
    pictures as BLA ones), so that it keeps them;
  - FFmpeg fails on the keyframes alone, or a read error comes before the
    first sheet a second time.
- Over the whole file, FFmpeg can't tell the film's last keyframe from the one
  before a read error, so it fills only the next 10.5 s or so. A film whose
  keyframes are further apart can still end in black thumbnails.
- Where the VAAPI pipeline passed its start-up test for the video's codec
  (Linux, Intel's and AMD's GPUs), SDR keyframes are decoded and scaled on
  the GPU, and only the thumbnails come down to memory (`scale_vaapi`,
  `hwdownload`). HDR, turned video and other GPUs decode in software. A
  set the GPU fails to make is made again in software, once, and isn't the
  file's failure; where software makes it, or the GPU took too long, that
  codec's sets are made in software until a restart.
  The log's line for each set says which it took, and whether the set was
  made `through the cues`; the debug log says why one wasn't.
- Up to `trickplay_runs` sets are made at once (`--max-previews`), half of
  them, rounded up (both of two), for files on one drive
  ([Drives that don't answer](#drives-that-dont-answer)); further requests
  wait their turn. Like other background work, sets wait for and
  pause through playback starts, transcodes and reads of a player's
  subtitles ([Background work and playback](#background-work-and-playback)).
- A set may run for an hour, or 1 s per 10 MB of its file when that is
  longer; paused time doesn't count. Its folder is made only once it may
  start, and is marked as being written every 10 minutes while it runs or
  waits paused, so the cache's pruning doesn't take it for abandoned.
- A set whose run stopped part way (the server ended the request: a
  playback starting, the end of quiet hours, a title opened) is gone on
  with by the next request for it: its sheets are kept but the last the run
  added, which may have been cut short, and the set is read from the
  keyframe shown where that one starts, through the Cues or not (`-ss` before
  the input), numbering sheets on from it; its thumbnails are timed from there
  (`fps`'s `start_time=0`). With no whole sheet, after the GPU failed it or
  its time ran out (a share that hangs rather than failing), or when going on
  adds nothing, the set starts again. Where the file is taken for shorter than
  the sheets of any of its sets reach, a probe may have met a read error: the file is
  probed again, and the set starts again only if it's still as short. Sheets software made, after the GPU failed the set say, are gone on
  with in software, after a restart too.
- Under a CPU limit below the processors FFmpeg counts (a container's
  `--cpus`), each set's FFmpeg takes that many threads, rounded up;
  otherwise FFmpeg chooses.
- A file FFprobe or FFmpeg fails on answers `ffmpeg_failed`, unless it
  can't be read: a little of it is read then, as for `POST /v1/probe`
  ([Media](#media)). If that fails too, the answer is `unread`, or `internal`
  for a probe that timed out (a share whose disks sleep) or couldn't start: the
  file may be fine. One FFmpeg couldn't open, and that can be read after, is
  tried once more. A file that isn't there, or whose share doesn't answer within a
  minute ([Drives that don't answer](#drives-that-dont-answer)), answers
  `not_found`.
- A set whose file can't be read to its end (its share drops, a bad sector,
  a cloud mount that errors) is cut short, though FFmpeg exits as if it were
  whole, once it has a picture: its log tells (FFmpeg 6.1 and later).
  - The first two times, the answer is `unread`, and the next request
    goes on from its whole sheets, as after a run that was stopped. After a
    read of the whole file, the sheet before the last is made again too: the
    last keyframe's copies may have filled it.
  - The third time, the set is kept as far as it goes, with a warning in the
    log and `cut_short` set, so that a bad sector isn't read again at every
    pass. Its last sheet, black past the read error, is left out unless it's
    the only one. The one before may repeat a picture for its last 10 s or so. `count` stays the whole file's, more than `sheets` hold: a
    time with no sheet has no thumbnail, rather than the last one's. With no
    sheet at all, the answer stays `unread`.
  - For 10 minutes, a file that couldn't be read answers `unread` without
    being read again, however often it is asked for. It is probed again for
    the next try, as its length may be wrong too.
  - The tries are counted for each file until a set of it is kept, and
    forgotten when the transcoder restarts. One that leaves no sheet at all
    isn't counted.
  - A set of a file that ends early (a partial copy) or is damaged is kept
    the first time.
- Sheets are JPEGs at FFmpeg's quality 7. `version` says how a set was
  made: it goes up whenever sets are made otherwise (1: quality 7 rather
  than 5; 2: the last thumbnails filled, which could be black), and a server makes the previews it keeps again when they are
  older than the transcoder's `trickplay_version`.
- A set is cached per file version for a day, or until every sheet has been
  fetched: fetch them all in one go and keep them.
- `GET /v1/trickplay/progress` lists the sets being made now, by the
  `path` each was asked for, with how far it has read, `0` to `1`
  (`[{path, progress}]`, sorted by path; empty when none are). The figure
  is FFmpeg's (`-progress`, every 2 s) over the file's length; it starts
  again at `0` when a set is made again in software. A set waiting its
  turn isn't listed.

### Subtitles

`POST /v1/subtitles` returns `text/vtt`
([Subtitle extraction](#subtitle-extraction)):

| Field | Meaning |
|---|---|
| `path` | the file |
| `stream_index?` | the embedded text track. Without it, `path` is itself a subtitle file. |
| `partial?` | embedded tracks: answer within a few seconds (below) |
| `urgent?` | someone waits for it: the probe an embedded track may need takes the slots of a playback's ([Media](#media)), rather than wait in line behind a library scan's. Missing, it waits in line. An extraction started without it takes a playback's slots once a request with it joins. |

With `partial`, the answer is the whole track when it is done within a few
seconds (as a rule, when it can be read through the file's Cues). Otherwise it
is the cues read so far, with `X-Bosh-Complete: 0`, and the extraction goes on
in the background. Without it, an embedded track's answer waits for all of it:
`X-Bosh-Complete: 0` then says that a read error
[cut it short](#ffmpeg-fallback), and `1` that it is whole. Where the pass after
that one failed for another reason, the answer is that failure.

`POST /v1/subtitles/mks` takes the same fields, `from_ms?` (where the player
is, in ms of the track's time) and `media?` (the file's media information,
which spares a probe while a playback starts; as a job's, used only with a
duration and a start time), and returns `video/x-matroska`: the track (or the
subtitle file, without `stream_index`) copied as it is into a Matroska file
of its own. It is for players that show picture subtitles (PGS, VobSub with
its palette, DVB) next to an HLS stream.

A file FFmpeg fails on answers `ffmpeg_failed`, or `unread` if it can't be
read now ([Media](#media)). A track that took a pass over the whole file
answers with its failure for 30 minutes rather than start another, or for a
minute if the file couldn't be read (a picture track, with the blocks around the
player where its Cues give them: below). One that a read error
[cut short](#ffmpeg-fallback) answers with what was read of it, and with
`partial`, `X-Bosh-Complete: 1` once no more is to be had for now, or it is kept
as far as it goes.

- Times are the original's from the start of the file (its start time taken
  off, as the HLS streams do), so the track lines up with playback.
- A Matroska file whose Cues list the track's blocks is read through them.
  The blocks around where the player is come first, at once: from half a
  minute before `from_ms` to two minutes after it, written whole to a file
  of their own. The rest waits for playbacks starting, as other background
  work does, then comes a few hundred clusters at a time, each taking a
  turn among the reads through the Cues again (another track's first
  blocks and text tracks don't wait for it), and the whole track is
  written, in order of time. Whenever a playback starts, or the blocks at a
  player's seek are read, the rest steps aside before its next block until
  that is over, its turn let go meanwhile; its time limit doesn't count
  that, nor its other waits. The read keeps at most 192 MiB and may take
  as long as FFmpeg would take to read the file at 100 MB/s, a minute at
  least: a Blu-ray's track is thousands of reads, a disk seek each, and
  FFmpeg reads all of a remux. A later request whose `from_ms` is
  away from where the copy started (a seek) is answered with the blocks
  there, from 10 s before it to 40 s after it: those the copy has read,
  when it has all of them, else read through the Cues at once, beside the
  copy, whose rest waits for that read. Such a read has a budget of its own
  (32 MB, 10 s) and turns of its own, apart from the copies' reads; one
  runs at a time per track, and one that a later one replaces while it
  waits isn't run. An answer waits for it as long as such a read may take
  (12 s), or until the copy has those blocks: what the copy has meanwhile
  is around where it started, and players that replace what they have
  with each answer would lose the pictures where they are. Past that, or
  when the read gets nothing (over its budget, or left out for a later
  one), the answer is the blocks there if the copy has all of them, else
  what the copy has, and the player asks again: a read that went over its
  time (a busy disk) is tried again then.
- `rest` (with `partial`) is for a player that reads the track once
  (Kodi's `.sup`): the answer waits up to 8 s for the whole track, then is
  everything read through the Cues so far, not only the blocks around
  where the copy started (once that is being written whole, the whole
  track).
- Otherwise FFmpeg copies the track out (`-vn -an -dn`), once no playback is
  starting, reading the whole file as one of the
  [passes over whole files](#ffmpeg-fallback).
- With `partial`, it answers with
  what has been copied so far, and `X-Bosh-Complete: 0` until it is whole
  (or [cut short](#ffmpeg-fallback), with no more to be had for now):
  the blocks around the player as soon as they are written, else what
  FFmpeg has written within about 2 s, up to its last whole cluster. Every
  answer is a file players read (the track's header at least). A read
  through the Cues that fails past the blocks around the player answers
  with those while FFmpeg copies the track, until FFmpeg's copy comes past
  them; then with that copy. Where a read error cuts that copy short before
  there, players keep the blocks around them while the file is read again as
  well, and are told to ask on. Requests at seeks are still answered with the
  blocks there, read through the Cues, while FFmpeg copies and once its copy is
  cut short or fails: those gave the blocks around the player. The four latest
  such stretches are kept until the next copy comes past them, so a player that
  asks on has each read once. One that a read error stopped is read again after
  15 s. Players have the copy where the Cues can't be read, and are told to ask on
  while they may be elsewhere; those with `rest` have it too.
- Whole tracks are cached in `subtitles/`.

### Background work

- `POST /v1/keyframes` `{path}`: `200` if indexed, `202` if queued
  ([Remux](#remux)).
- `POST /v1/hold` `{ms}`: `204`. Background work pauses for `ms` (a minute at
  most) while a direct play starts
  ([Background work and playback](#background-work-and-playback)).
- `POST /v1/prefetch`: [Reading ahead](#reading-ahead).
- `POST /v1/fingerprint`: [Audio fingerprints](#audio-fingerprints); `400`
  when FFmpeg lacks Chromaprint.
- `POST /v1/frames`: [Key frames](#key-frames).

### Jobs

`POST /v1/jobs` takes a `JobRequest` and returns `201` with `JobCreated {id,
duration_ms, segment_seconds, segment_count, video, audio, warnings,
variants, segment_format}`. See
[How HLS jobs work](#how-hls-jobs-work).

`JobRequest`:

| Field | Meaning |
|---|---|
| `input` | absolute path of the file, as the transcoder sees it |
| `media?` | `MediaInfo` the caller has, to skip a probe (ignored without a duration; probed again when the duration is implausible) |
| `label?`, `owner?` | title and user, for status pages |
| `video?` | `VideoRequest`; none drops the video |
| `audio?` | `AudioRequest`; none drops the audio |
| `subtitle?` | `{stream_index?, external_path?}`: an embedded track or a subtitle file (`.srt`, `.ass`, `.sup`, …) to burn in |
| `segment_seconds?` | segment length, 1 to 10 s (default 4) |
| `start_ms?` | start transcoding here right away (playback start or resume) |
| `deferred` | made without starting: the first process starts at the first segment asked for (a later part of a copy of several parts); off by default. An fMP4 job makes every rendition's init ahead, 2 s after it's made, one after the other, each by a process that stops once it's made unless the init or a segment is asked meanwhile, so a player that asks the init first starts FFmpeg only at the segment it then asks. A converted rendition's init holds the encoder, hardware session and preset of the time it's made, which every later process keeps: one made ahead is committed to only at the player's first request of the rendition, and only if a process starting then would make its video the same way; else it's forgotten, with what its process made, and made again then. Until then, checked every 15 s, one that a process starting then wouldn't make (the load moved the automatic preset, a hardware session was taken or freed) two checks in a row is made ahead again, at most 4 times a rendition, the stale one forgotten only once a slot is taken for it, and put back when the new one isn't made (its process failed or gave its slot up; one that can't start at all isn't tried again): a seek then still starts FFmpeg once. A process making an init ahead, the first time or again, may take the last slot or hardware session: a stream or live channel starting (or a stream's process restarting for its player: a seek, a new bitrate) stops it and takes the slot rather than be refused, when that lets it start. A rendition's process starting once its player asked anything of it (a segment, an init, a seek, a new bitrate) waits up to 3 s for any slot to come free, rather than be told `busy` at once: a new stream that took the last slot just as the player's process stopped doesn't keep the player out; a new stream is told `busy` at once. The transcoder's own restarts (a new preset, the GPU's load, memory running short) take a slot free then, or leave the process to the stream's next request. Its failing doesn't fail the job, count against the segment, give the hardware encoder up or turn OpenCL or Quick Sync's decoder off; the player's own process does. A first one that couldn't be made, or was stopped, isn't tried again |
| `options` | `TranscodeOptions` |
| `variants` | lower renditions, highest first: `[{max_width?, max_height?, max_bitrate_kbps?}]` ([Renditions](#renditions)) |
| `segment_format` | `ts` (default) or `fmp4` ([fMP4 segments](#fmp4-segments)); `JobCreated.segment_format` says what the job makes |
| `container?` | conversions only: `matroska` (default) or `mp4` |

`VideoRequest`:

| Field | Meaning |
|---|---|
| `stream_index?` | default: the first video stream |
| `mode` | `transcode` (default) or `copy` (remux; falls back to transcode when it can't be done, and the plan says so) |
| `codec` | `h264` (default) or `hevc` |
| `max_width?`, `max_height?` | size limit |
| `max_bitrate_kbps?` | the bitrate (default: by the output size, [Bitrates](#bitrates)) |
| `dynamic_range` | transcodes of HDR: `sdr` (default), `hdr10` or `hlg` ([HDR kept](#hdr-kept)) |
| `dolby_vision` | remuxes: `copy` (default), `signal` or `to81` ([Dolby Vision in remuxes](#dolby-vision-in-remuxes)) |
| `strip_hdr10plus` | remuxes: leave out HDR10+ metadata |

`AudioRequest`:

| Field | Meaning |
|---|---|
| `stream_index?` | default: the default audio stream |
| `mode` | `transcode` (default) or `copy` |
| `codec` | `aac` (default), `ac3` or `eac3` |
| `channels?` | output channels (default 2), never more than the source |
| `bitrate_kbps?` | defaults in [Audio](#audio) |
| `sample_rate?` | in Hz: 8 000 to 96 000 for AAC, 32 000, 44 100 or 48 000 for AC-3 and E-AC-3; another is as none (default: the source's at 44.1 or 48 kHz, else 48 kHz). |

`TranscodeOptions`:

| Field | Default | Meaning |
|---|---|---|
| `hwaccel` | `auto` | `auto`, `none`, `nvenc`, `qsv`, `amf`, `vaapi`, `videotoolbox`, `rkmpp` or `vulkan` |
| `hardware_decoding` | on | decode on the GPU paired with the encoder |
| `tonemap` | `auto` | `auto`, `libplacebo`, `opencl`, `zscale` (the CPU, [by whichever filter](#on-the-cpu)) or `none` |
| `preset` | `veryfast` | x264 preset for software encodes, or `auto`: picked and changed by the transcoder from the speed it measures and how far ahead of the player the job is ([The automatic preset](#the-automatic-preset)) |
| `throttle` | on | hold FFmpeg to real time after a burst ([Throttling](#throttling)) |
| `in_memory` | on | keep segments in memory when possible ([Segments in memory](#segments-in-memory)) |

Playlists and segments:

- `GET /v1/jobs/{id}/{n}.ts` waits for the segment, or starts FFmpeg at it
  ([Segments on demand](#segments-on-demand)). An fMP4 job's segments are
  `{n}.m4s`, and `init.mp4` comes first ([fMP4 segments](#fmp4-segments)).
  A segment named in the other format is `404`, and so is `init.mp4` of an
  MPEG-TS job. Segments are `video/mp2t` and `video/mp4`, `init.mp4` is
  `video/mp4`.
- `GET /v1/jobs/{id}/master.m3u8` lists the job's own variant
  (`index.m3u8`), then its smaller renditions (`v1.m3u8`…), each with
  `CODECS`, `SUPPLEMENTAL-CODECS`, `RESOLUTION`, `FRAME-RATE`,
  `VIDEO-RANGE`, `CLOSED-CAPTIONS=NONE` when the probe found no captions
  in the source video's frames (`MediaStream.closed_captions` false), and its
  bandwidth.
- `GET /v1/jobs/{id}/v{k}.m3u8` and `v{k}-{n}.ts`: rendition `k`'s playlist
  and segments (`v{k}-init.mp4` and `v{k}-{n}.m4s` for fMP4).

`POST /v1/jobs/{id}/bitrate` takes `{max_bitrate_kbps}` and returns
`{bitrate_kbps}`, the bitrate the transcode goes on at:

- Kept between 1 Mbps and the job's own bitrate.
- The segment its player asked for last and the next stay. Those after are
  deleted and made again at the same size and layout, so the player plays on
  from the same playlist. A running process restarts there at once.
- `400` for a remux, and for an fMP4 job: another bitrate can make the
  encoder choose another level, which the init players have says. Players of
  fMP4 streams move between renditions instead.

## Conversions

A conversion makes a `JobRequest` into one file in a single FFmpeg run: a
download for a device that can't play the original (sound it doesn't decode,
a picture too big for it), in Matroska or MP4.

- `POST /v1/conversions` returns `ConversionStatus {id, state, progress,
  duration_ms, attempt?, available, size?, error?, unread?, video?, audio?}`. The id comes from the input
  (path, size, modification time) and the request's video, audio and
  subtitle parts. MP4 also includes the fragmented format, media description,
  options and segment duration. Asking again finds the same conversion or
  its file. A failed one starts again.
- `GET /v1/conversions/{id}`: `state` is `queued`, `running` (with
  `progress`, 0 to 1), `done` (with `size`) or `failed` (with `error`). One that
  failed because the input couldn't be read, or because a read error cut it
  short however near its end, has `unread: true`: worth asking for again
  later. One whose input is read but ends well before its length fails without
  it.
- For MP4, `attempt` names one FFmpeg run. A fallback gets a new attempt
  even with the same conversion id. `available` counts bytes flushed from
  the pipe to disk, starting at zero. Ignore these fields on failure.
  A file recovered after restart has only its final size and no attempt.
- `GET /v1/conversions/{id}/prefix/{attempt}/{start}/{end}` reads
  `[start, end)` in bytes, with `0 <= start < end <= available`. Use the
  same bearer token in managed and external mode. A successful response
  is `200`, `Cache-Control: no-store`, with exactly `end - start` bytes
  and that `Content-Length`. An empty or reversed interval gives `400`.
  An attempt or interval no longer available gives `409`. Poll status again
  and discard any old prefix if the attempt changed. Never append a new
  attempt or a whole-file response to an earlier one. Only `done` with a
  matching size confirms the end, even if progress has reached 1.
- `GET /v1/conversions/{id}/file`: `video/x-matroska` or `video/mp4`, once
  done. One range (`bytes=a-`, `bytes=a-b`) as asked; `416` past the end.

What is made:

- **Streams**: the same plan as a job's segments, at full speed from the
  start (`throttle` and `start_ms` are ignored).
- **Subtitles**: every subtitle track of the input, in order, with its
  language and name. An MP4's text tracks become SRT; teletext is left out
  (Matroska can't hold it).
- **Dolby Vision and HDR10+**: a remux whose segments would be edited (Dolby
  Vision converted, HDR10+ left out) has its video encoded instead.
- **MP4** (`container: "mp4"`), for players that open no Matroska
  (QuickTime): text subtitles as `mov_text`; picture subtitles left out; HEVC
  tagged `hvc1`. FFmpeg writes fragmented MP4 to a pipe. The first
  fragment supplies the timing for the initial `moov`, followed by
  `moof`/`mdat` pairs. A fragment ends at the first keyframe after 10 s,
  or at 20 s where keyframes are sparse. The pipe cannot seek back, so the
  only index is the `mfra` box at the end. Browsers read every fragment's
  header to open the file, and a film cut each second took them up to half
  a minute. FFmpeg holds a fragment in memory until it ends: up to 20 s of
  the media, about 200 MB at 80 Mbit/s. Finalization appends the trailer
  and renames the file to `<id>.mp4`.
- An FFmpeg run that ends without error but short of the media's end (a
  share that went away) fails.

How it runs:

- One conversion at a time, in a transcode slot (a hardware session when one
  is free, else the software encoder), at low process priority. It waits
  while every slot is in use.
- A queued conversion nobody asks for or about for an hour is not made when
  its turn comes. Asking again starts it again.
- Files go in `conversions/` ([Work folder](#work-folder)); one deleted is
  made again when asked for. After a restart the transcoder finds its files
  by name and deletes half-made ones.

### Checking progressive conversion

From the repository root, with FFmpeg, ffprobe and libx264 on the path,
run the [queue test](../crates/api/tests/it/downloads/progressive.rs).

```sh
cargo build -p transcoder
BOSH_TEST_TRANSCODER="$PWD/target/debug/bosh-transcoder" cargo test -p api --test it downloads::progressive -- --include-ignored --nocapture
```

It creates disposable media and prints times from the ask to the first
bytes, first full chunk and end of the response. It checks both local
managed and separately started HTTP processes, compares the finished
device collection, probes the streams and decodes at the start and after
a seek. For the two server readers see [Converted downloads](../specs/playback.md#converted-downloads).

## Live channels

A live channel (IPTV) is made from an MPEG-TS stream that the caller sends as
it comes, as the chunked body of `PUT /v1/live/{id}/input`. FFmpeg reads it
from its standard input: the caller holds the one connection to the channel
(which IPTV providers count), and the transcoder needn't reach the provider.
One input at a time; a second is `400`.

`LiveRequest`:

| Field | Default | Meaning |
|---|---|---|
| `label?`, `owner?` | – | channel and user, for status pages |
| `deinterlace` | on | transcode interlaced video into progressive rather than copy it |
| `force_transcode` | off | transcode the video even when it could be copied |
| `max_height?` | the channel's | the most lines a transcode makes |
| `max_bitrate_kbps?` | by size ([Bitrates](#bitrates)) | a transcode's video bitrate, at least 500 |
| `hwaccel` | `auto` | as in `TranscodeOptions` |
| `window_seconds?` | 300 | kept behind the live edge for pausing and going back (at least 30) |

- **Start.** What came in is probed (`ffprobe` on a pipe) 0.3, 0.6, 1, 1.5
  and 2.5 s after the first byte, until it gives the picture's size (a
  keyframe came); at 2.5 s, or with 1.5 MB in, whatever it gives. FFmpeg
  then starts with that and the rest after it.
- **Output.** Every player of a channel reads the same stream, so it is made
  for all of them: H.264 and AAC. The video is copied when it is 8-bit H.264
  already, no taller than `max_height` and (with `deinterlace`) progressive.
  Otherwise it is transcoded with the best H.264 encoder that takes frames
  from system memory (NVENC, Quick Sync, AMF, VideoToolbox, Rockchip MPP),
  else x264. The audio is copied when it is AAC, else made AAC stereo.
- **Interlaced** video is deinterlaced with `yadif`: each field a frame (50 or
  60 a second) on a hardware encoder, one frame of the two on x264.
- **Segments.** A live playlist of short segments, `s{n}.ts`, each starting
  with a keyframe: 1 s when transcoded, the channel's own keyframe interval
  (often 2 s) when copied. Segments older than `window_seconds` are deleted.
  The first playlist is answered once 2 s of media is made.
- A transcode takes a transcode slot (`503 busy` when none is free); a copy
  doesn't. One planned on a hardware encoder with every hardware session
  in use (`max_hw_jobs`) is encoded with x264 instead (`503 busy` when
  there's none).
- The input ending, saying nothing for 20 s, or `DELETE` ends the channel. A
  channel nobody read anything of for 90 s is stopped.
- `LiveStatus` gives `state` (`waiting`, `running`, `ended`, `failed`), the
  `plan` (what came in, and `copy` or the encoder), `bytes_in`, `segments`,
  and `lag_ms`: how far the segments fall behind real time (0 while the
  transcode keeps up). A failed one gives `error` and its `error_code`, as
  an error answer would (`busy`): the input's own answer may be lost, as
  the connection closes with its stream unread.

## How HLS jobs work

How players use these streams (the Quality menu, Automatic, when they switch)
is in
[playback.md](../specs/playback.md#quality).
This section is how the transcoder serves them.

### Shared readers

Managed and external transcoders both use protocol version 2 on the
existing `/v1` routes. The server checks `api_version` and the release
at connection time. Upgrade the two programs together.

The server sends `X-Bosh-Reader` on HLS file requests, a playback
session id in 32 hexadecimal digits. It carries no authority. Requests
still need the transcoder token. A caller omitting the header uses
the default reader. An invalid reader on a segment request returns 400.

The server owns [matching players](../specs/playback.md#shared-video-conversions).
The transcoder queues requests that need to start or restart a process.
Even while queued, a request can take its segment or initialization file
as soon as the running process makes it.

For adaptive streams the server sends `X-Bosh-Renditions` on segments
and initialization files. Its value is a JSON pair of a revision and
the selected rendition indexes, for example `[3,[0,1]]`. A smaller set
also goes on a job touch so a departing reader releases its encoder
even without another fetch. The touch waits for the encoder to stop.
A cached file can go out immediately. An older revision cannot restore
a size that was released. Each
selected size can run its own process, within the transcoder's slots.
Each additional size counts against the server's stream and video limits.
A request over capacity gets the usual unavailable response without
switching off the existing size. Without the header a job starts with
one active size. A switch or a restart can add to `processes_started`
without adding to `jobs_created`.

The job remembers the last 16 readers across all renditions. Only a reader
that received a segment near the end can play on through the empty tail.
A seek there by a different reader still fails. Readers active in the
last minute also keep their recent window during [housekeeping](#housekeeping).
The last session to leave releases the job with the usual DELETE.

To measure first-segment delivery on loopback, install FFmpeg and
FFprobe and run from the repository root:

```sh
cargo build -p transcoder
BOSH_TEST_TRANSCODER="$PWD/target/debug/bosh-transcoder" cargo test -p playback --test it synchronized_delivery -- --ignored --nocapture
```

The test generates a 32-second clip, launches a private managed transcoder
and prints elapsed milliseconds for three concurrent receivers and changes
in both counters. A separate 96-second clip exercises two interleaved
sizes at server limits of one and two, measuring starts and sampling
running processes after each pair. It measures delivery before decoding.
It cannot measure presentation times, clock error or speaker delay.

### Segment layout

A job's segment layout is fixed when it is created, so the whole VOD playlist
is known up front and players can seek anywhere.

- Segments are `segment_seconds` long (1 to 10 s, 4 s by default). Pley's
  server asked for 2 s, so playback, seeks and quality switches start
  sooner; Bosh's choice is in [playback.md](../specs/playback.md).
- **Transcodes**: keyframes are forced on that grid.
- **Remuxes** (`video.mode = copy`): segments start on the source's
  keyframes (as many as make at least the segment length), from the keyframe
  index. Keyframe times are relative to the container's start time
  (`MediaInfo.start_ms`, often far from zero in MPEG-TS).
- The layout is deterministic, so a job recreated after a transcoder restart
  lines up.
- A job has at most 200,000 segments; long files get longer segments.
- Durations beyond about 9 days are not believed. The probe then uses the
  streams' own durations (Matroska `DURATION` tags included) or the file size
  over the streams' bitrates, and refuses a file with nothing plausible.

### Where a film ends

A container says how long the longest of its tracks is, subtitles included, and
a player asks for all of that. But its picture and sound can end before, and
apart. One rule holds for all of them: **a film ends with the last of its
picture and sound, and until then every segment holds both.** A player given a
segment without a track it had before stops there, waits, or asks for it again
without end.

- **Where they end** is read by the probe from the file's last packets
  (`MediaStream.ends_ms`), or looked for in the file where a track has none
  there, for 20 s at most, or 5 s while a playback waits. What the file says of
  such a track is checked against its packets there, if there is time: for one
  that starts late, mkvmerge writes how long it lasts, not when it ends. A track that only
  pauses for long isn't taken to end there. A job whose `media`
  wasn't looked at for it (`ends_read`), from a probe before version 3, asks the
  file's own probe first. It isn't read for addresses
  ([Remote inputs](#remote-inputs)).
- **The job is laid out to there**, and `JobCreated.duration_ms` says so: it is
  how long the film is for its player, for counting it as watched, and for what
  plays next. Tracks that end within a quarter of a segment of what the file
  says leave the layout and FFmpeg's commands as they are.
- **The picture ends first**, by more than 2 s: it stays, as its last frame,
  while the sound goes on. A segment ends right where the picture does, and
  processes from there on read the sound alone. A converted picture repeats
  its last frame (`tpad`), decoded, tone mapped and encoded as those before
  it. MPEG-TS is read for that frame from between two keyframes, where a GPU's
  decoder may fail at most of what it reads, so FFmpeg doesn't give up on
  errors there (`-max_error_rate 1`). A copied one repeats its last keyframe,
  which is copied into the job's folder with the job (as a `concat` list, so
  that it is read as it is shown, and `setts`):
  - It is shown again once a second. In MPEG-TS, which doesn't say how long a
    frame is shown, it is also twice right before each segment's end.
  - It is decoded no longer before it is shown than the film's frames are out
    of order, and not before the film's last frame has been, by the times of
    the film's last packets: frames can last longer around the keyframe than
    at the end.
  - Chrome's own player stops at so few frames in MPEG-TS, so the server asks
    for fMP4 there wherever the player takes it. After a seek that player can
    show a film a few frames late, as much as the sound starts before the
    picture there. Seeking back, it clears only what starts before the
    playlist's end, and stops with a parse error if a keyframe is left. So
    fMP4 has none right before the end.
- **The sound ends first**: silence follows, of the source's rate and channels
  (`anullsrc`, and `apad` in the segment where it ends). Copied sound can't go
  on as silence. If it ends more than 10 s before the picture, all of it is
  converted: the server asks for that, in the codec and channels the device
  takes. Where its media info doesn't say yet, the job does so by itself, with
  a warning in `JobCreated.warnings`.
- **By less than that** (2 s, or 10 s of copied sound), the last segment goes
  on to the film's end with what there is. So it does where the last keyframe
  can't be kept: in files other than Matroska, MP4, MOV and MPEG-TS, and one
  over 8 MiB.
- **No gap where one process follows another.** Players take a jump of more
  than two frames for a new start. A process that hands over to one with
  silence or a picture that stays ends its tracks right where those begin: its
  picture before the next keyframe (`noise=drop`), its sound where that
  keyframe comes in the file. FFmpeg's `-t` would miss both by a frame or more.
- A download that is converted keeps each track as long as it is.

### Segments on demand

A segment that exists is served from disk or memory. Otherwise:

- **Wait** when a running FFmpeg process is about to make it: at most 12 s
  of segments ahead of the process, never behind it. A segment not ready in
  45 s is `504 timeout`.
- **Restart instead** when the wait (counted from halfway through the
  segment being made, at the process's speed over its last seconds) is
  longer than this job's last start-to-first-segment time for a waiting
  request plus stopping the old process. A restart skips the segments
  before the one asked for (a skip forward), and starts at a quick preset
  on the automatic one; for the segment being made and the one after it,
  only a process held to the read rate ([Throttling](#throttling)) is
  restarted: a player fetching two segments at once may ask for the later
  one first. Not while another request waits for a segment the old process
  is about to make.
- **Else start a new process** at that segment, with `-ss`,
  `-output_ts_offset`, `-segment_times` and `-segment_start_number`, so
  timestamps stay on the absolute timeline (`avoid_negative_ts` disabled).
  It stops right before the next segment that already exists.
- **Sound where a process going on through puts it.** The segment muxer
  cuts where the keyframe comes in decoding order, which the encoder's
  reorder delay puts before it is shown (two frames for x264 and x265, none
  for x264's own `ultrafast`; for the GPU's encoders, whose drivers decide
  on B-frames, what start-up measured, none where it couldn't
  ([Encoders](#encoders))): a segment's sound starts that much before its
  video. A transcode's process that starts past the beginning reads the
  sound from the input on its own, that much earlier (`-itsoffset`), so
  its first segment's sound starts where the segment before it, made by
  another process, ends. Started with the video, it would leave a hole of
  that much (80 ms at 25 frames a second), which players stop at (hls.js
  does past 0.1 s). Copied, its
  packets from there on (the `noise` filter's `drop`, as FFmpeg would drop
  all those under the video's first); converted, the sound from there on
  (`atrim`), the encoder's first frame over the last. A process that stops
  before a segment made earlier ends its sound that much before its end
  too: copied, by the same `noise` filter; converted, by the same `atrim`.
  Not by a length given to that reading (`-t`): FFmpeg counts one from the
  keyframe the seek landed on when the seek isn't accurate, and takes none
  under zero, which a video of a frame a second or fewer would need. Two
  kinds of input, and copied sound where FFmpeg's `noise` filter has no
  `drop` (`noise_drop`), take the sound with the video as before, hole
  included: an address ([Remote inputs](#remote-inputs)), which would be
  asked twice at once, and an MPEG-TS, MPEG-PS or Ogg file, where FFmpeg sets a jump
  in the timestamps right for each reading by itself and the sound would
  come apart from the picture.
- **Remux seeks** use `-noaccurate_seek`, so converted audio starts at the
  keyframe like the copied video. They land 140 ms past the boundary
  keyframe (at most halfway to the next) where FFmpeg moves B-frame seeks
  back by 3/23 s (all containers but MP4 and MOV), 1 ms past elsewhere. In
  MPEG-TS and MPEG-PS too, though it moves those back: they have no index,
  and FFmpeg copies from the first keyframe after where it lands.
- A process started less than 3 s ago is not replaced while another request
  waits for it.

FFmpeg's segment muxer writes a line to stdout as each segment finishes,
which marks it ready and wakes waiting requests (no polling); a remux segment
that needs editing is edited first
([Dolby Vision in remuxes](#dolby-vision-in-remuxes)). An fMP4 process
writes no segments itself: the transcoder cuts its output
([fMP4 segments](#fmp4-segments)). FFmpeg's `-progress` output gives the
live fps, speed, bitrate and position.

### fMP4 segments

A job asked for with `segment_format: fmp4` makes fragmented MP4 segments: an
initialization segment, `init.mp4`, that players fetch once, then `{n}.m4s`.
Apple's players take HEVC, HDR and Dolby Vision this way, and not in MPEG-TS.

- **What gets them.** Jobs with video. A job without video makes MPEG-TS
  whatever it asks: fragments are cut at video keyframes, and Apple's players
  take AAC, AC-3 and E-AC-3 in MPEG-TS. `JobCreated.segment_format` says what
  the job makes.
- **One file per process.** Each FFmpeg process writes one fragmented MP4 to
  stdout (`-f mp4 -movflags
  +frag_keyframe+empty_moov+default_base_moof+delay_moov+frag_discont+skip_trailer`,
  `-movie_timescale 1000`, `-write_tmcd 0`, `-flush_packets 1`): its `ftyp` and `moov`, then a
  fragment (`moof` and `mdat`) at each video keyframe, every one with its
  absolute decode time. Encoded video is made at a constant frame rate
  (`-fps_mode:v cfr`), as the segment muxer makes it for MPEG-TS: at a
  variable rate the mp4 muxer drops a frame that hardware decoding hands
  back late after a seek, and the process's segments start a frame late.
  HEVC, copied or encoded, is tagged `hvc1`, which
  Apple's players need; a copy of Dolby Vision profile 5 named as such,
  `dvh1` ([Dolby Vision in remuxes](#dolby-vision-in-remuxes)).
- **Cut by the transcoder.** Each fragment goes in the segment its first
  video sample is shown in, as the segment muxer splits MPEG-TS: a segment
  begins at the first keyframe at or after its split time. A fragment without
  video (FFmpeg's last) goes with the one before. Fragments before the
  process's first segment (a remux's seek that landed a keyframe early) and
  from the next existing segment on are left out. A segment is written to a
  part file of the process's own (`{n}.m4s.p{process}`) and named `{n}.m4s`,
  and is ready, once the next one begins; the last once the process ends
  well, else its part goes.
- **The init is kept.** The first process's `ftyp` and `moov` (for a Dolby
  Vision remux, with the configuration record the stream has once edited)
  are written to `init.mp4` in the job's folder. Players fetch it once and
  decode every segment with it, so every later process must write the same,
  byte for byte but for three things:
  - The bitrates FFmpeg notes down for copied tracks, which it guesses from
    the packets it has read. No player decodes by them.
  - How long the tracks' media headers (`mdhd`) are. FFmpeg writes a longer one
    past 2³¹ of a track's units: 3½ minutes in at 10,000,000 a second. Its
    timescale and language must be the same.
  - How long the picture is decoded before it is shown (its edit list), which
    FFmpeg takes from the first keyframe a process reads. In a copied MP4 or
    MOV file it can differ from one keyframe to the next. The fragments of a
    process that says something else than `init.mp4` are moved to go with it:
    each frame is shown when it was, and decoded as much earlier or later as
    the two differ, though never before 0.

  A process that writes another init fails, and `init.mp4` stays as it was;
  failing twice at the same segment returns the error. Processes started
  anywhere with the same encoder and settings write the same init.
  `-movie_timescale 1000` is part of that: FFmpeg 9 otherwise counts the
  film's length in a unit so fine that processes late in a film write longer
  boxes than those before.
- **An end that wasn't known.** Where a track ends is known before the job is
  made ([Where a film ends](#where-a-film-ends)), but for addresses and files
  whose packets say something else. Then a process finds out:
  - *No sound.* FFmpeg writes the `moov` once it has a packet of every track.
    A process that starts past the end of the sound writes it only at its own
    end, without the sound's edit list, so it isn't the job's init (with AC-3
    or E-AC-3 it writes no usable one). When the sound is converted, another
    process then makes the segments again with silence in its place, as far as
    the first one's progress says it had a picture, and later ones there do so
    at once. Its init is the job's, byte for byte. Copied sound can't be
    continued: a seek past its end fails.
  - *No picture.* The process's init is not compared or kept, and the job
    knows from then on that the media ends there (unless a later segment is
    made already). A player that was just given one of the last two segments
    before the end, and any since, plays on: it gets segments that hold only a
    `free` box, which AVPlayer, Chrome's own player and hls.js skip, so the
    film ends where its picture does. (An empty `moof` won't do: AVPlayer stops
    when it loads one, before the picture's end.) Any other segment asked for
    there fails at once, since a player that seeks there would wait for a
    picture without end. An init not made yet is made from the first segment,
    for a player that then seeks back. Where FFmpeg logged an error, the
    process counts as failed instead.
  - *In MPEG-TS*, a process past the end writes an empty file. It isn't given
    out, as a player would ask for it again and again: that segment fails from
    then on. Where FFmpeg logged an error, it counts as a failure instead, and
    the segment is tried again.
- **The encoder is kept.** The init holds the encoder's parameter sets and
  its B-frame delay, which MPEG-TS repeats in every segment. Once a job has
  its init, every process encodes as the one that made it:
  - At the same preset. The automatic preset no longer moves for the job.
  - On the GPU, when the init was made there. With every hardware session
    in use the answer is `503`, not the software encoder. A process that
    fails is started again on the GPU; failing twice at the same segment
    returns the error.
  - With the software encoder, when it stood in for a busy or failed
    hardware one, even once a hardware session is free.

  Before the init exists, the software encoder stands in as for MPEG-TS
  jobs ([Failure handling](#failure-handling)). Moves for the GPU's load
  ([Sharing the GPU](#sharing-the-gpu)) restart processes with the same
  encoder; the check of the init catches anything that still differs.
- **Sound from before 0** (the encoder's priming, in a process that starts at
  0) is left out of the first fragment, so the stream starts at 0: AAC at 0,
  AC-3 at its first whole frame after it.
- **Playlists** say `#EXT-X-VERSION:7` and `#EXT-X-MAP:URI="init.mp4"`
  (`v{k}-init.mp4` for rendition `k`), and name `{n}.m4s`. Segment lengths
  are the layout's, as for MPEG-TS.
- `GET /v1/jobs/{id}/init.mp4` is answered at once once made. Before, it
  starts the rendition at the segment its player asked for last, as a segment
  request would, and waits for the init (`504` after 45 s).

### Throttling

Applies when the request's `throttle` is on (`throttle_transcodes` in the
server, on by default), and FFmpeg supports `readrate`.

- **Burst, then real time**: FFmpeg reads the first 120 s of video as fast as
  it can (`-readrate_initial_burst`). Past them, it may have read as much
  video as time has gone by since it started, plus those 120 s: at that limit
  it reads at real time (`-readrate 1`).
- **Catch-up**: behind that limit (a computer that makes less, a slow disk or
  share, or a process that was paused), it reads at up to 2× until it is back
  at it, where FFmpeg can (`-readrate_catchup`, FFmpeg 8). FFmpeg counts the
  2× from when it last fell further behind than it had been, so a process
  paused again before it caught up can read faster for a while. An older
  FFmpeg reads as fast as it can there.
- **Pause far ahead**: a process 90 s ahead of the last segment the player
  asked for is suspended (`NtSuspendProcess` on Windows, `SIGSTOP` on Linux)
  until it is less than 60 s ahead, or a request waits for a segment it is to
  make.
- **Making way for a start**: while a player waits for a job to be created,
  or for a process's first 3 segments at Play or a seek (20 s at most), the
  processes of other jobs 20 s or more ahead of the last segment their
  players asked for are suspended too, so the start has the processor.
- **Speed** is measured over the process's last 4 s of progress since it last
  resumed. A job's status reports it, with the frames a second that speed
  makes, and 1× for a process held to the read rate. A paused process (far
  ahead, or making way for a start) reports neither, nor does one that just
  resumed until 2 s are measured. Where a process can't be suspended (macOS)
  it goes on, and goes on reporting.

### The automatic preset

With `preset: auto` (Bosh's server doesn't ask for it yet: its jobs run
at `veryfast`), the transcoder picks the software encoder's preset, from
`ultrafast` to `faster`, and changes it while the job plays
(`src/adaptive.rs`). A job's status names the preset its process runs at
(`process.preset`).

It stops at `faster` because that is where the picture stops getting
better for the time it takes. Encoded as the transcoder does at 2 to 8 Mbps,
a 1080p film, the same film with grain added and a 1080p60 clip each gained
0.5 to 2 dB (PSNR) a step up to `faster`. `fast` and `medium` gained
between nothing and 0.6 dB over `faster`, the most on the 1080p60 clip, for
1.3 to 1.6 times the processor's time. x265 on the film gained 0.1 dB.
Both presets can still be set by hand.

Its `ultrafast` (H.264) keeps the B-frames and 8×8 transforms x264's own
leaves out (`-x264-params bframes=3:8x8dct=1`), so every rung makes a High
profile stream with two frames between decoding and showing. A move between
rungs, such as a start's hand-over, is then no change of profile and no jump
back in decoding times, which players such as hls.js take for overlapping
segments. On a 1080p film it took a sixth more time than x264's own and was
0.1 to 1.5 dB better at 8 and 4 Mbps. `ultrafast` set by hand is x264's own.

The rule: the software encodes together take at most half the computer's
time. One encode alone uses the slowest preset that makes twice real time;
N of them use the slowest that makes 2 N times real time alone.

- **Measuring.** A process's speed is its preset's when nothing else holds
  it back: the read rate doesn't ([Throttling](#throttling)), and no other
  software encode ran in the 21 s before (one paused far ahead doesn't
  count). It is measured over up to 20 s.
  - A lower measurement replaces what was known at once. A higher one
    counts in as long as it holds, and in full after a minute: one easy
    stretch of film isn't a faster computer.
  - A process the read rate holds shows that its preset still makes that
    much, which keeps what is known from expiring.
  - Speeds are kept for each kind of job (the same codecs, sizes, frame
    rate, decoder, tone mapper and burned-in subtitles, as its process runs
    them where the GPU's load moves its decoding), for 10 minutes after a
    process last measured or showed them. A process whose video FFmpeg
    decodes on the CPU because the GPU couldn't counts as decoded on the
    CPU from when FFmpeg says so, as its decoder starts, and the job's
    later processes, which ask for the GPU's decoder again, from their
    start.
  - A preset measured under twice real time is forgotten 2 minutes after a
    process last went as fast as it could at it, and a process the read
    rate holds neither keeps nor raises it. That is most often another
    program taking the processor, which a held process can't show has
    ended: the next start or seek measures anew rather than leave the job
    on a faster preset than it needs. A job no preset makes twice real time
    for (4K HDR tone mapped on the CPU) measures its own again each time it
    catches up after a pause; held at real time all along, it forgets it
    too, and its next seek starts as before anything was measured.
  - A speed under 0.1 × tells nothing: the input stopped coming.
- **Estimating.** The other presets are estimated from the nearest one
  measured: `superfast` makes 0.65 of what `ultrafast` does, `veryfast`
  and `faster` 0.7 of the preset before, however many steps away.
  Estimated from `ultrafast`, `faster` made as little as 0.6 of that on the
  computers measured: one expected at twice real time still keeps ahead,
  and is measured as soon as a job is on it.
- **Starting.** At a start or a seek the player waits, so the process
  starts at the slowest preset expected to encode its first segment within
  0.4 s, about as long as FFmpeg takes to start: with 2 s segments at 24
  frames a second, 6.3 × real time at `ultrafast` and 8.3 × at `faster`,
  which reads 20 frames ahead. Where none is that fast, `ultrafast`.
  - It hands over to the steady preset (below) as soon as the process's
    speed is known, about 2 s in, once 10 s are ready past where the player
    can be: from where the process started, playing at up to twice real
    time. A player asking for the segment being made, or for that one and
    the next at once, counts as having all that was made before (FFmpeg's
    HLS reader, with a buffer longer than the burst, asks so for as long
    as it plays); a request further on is a skip forward, and the process
    doesn't hand over while that player waits. Before anything is
    measured, it hands over to the processors' preset. A process paused
    far ahead before it handed over (a quick preset on a big computer
    makes a minute and a half in seconds) hands over by the speed it made
    before the pause.
  - In the process's first minute, the hand-over doesn't wait for the
    number of encodes to settle: it moves this job alone.
- **Before anything is measured**, a job starts by the processors each
  software encode has: 5 for each 1080p x264 encode give `faster`, 3
  `veryfast`, 1.5 `superfast`, fewer `ultrafast`. A start or a seek takes
  `veryfast` with 12 or more, `superfast` with 8, `ultrafast` with fewer.
  4K counts as four 1080p encodes, 720p as 0.44, x265 as three, and 60
  frames a second as two at 30 or fewer.
- **Moves**, looked at every second. Each restarts FFmpeg at the next
  segment once its process's speed is measured: the hand-over after a start
  or a seek as soon as it is, the others 4 s after the job's last start or
  move at the earliest.
  - *Slower*: a job 10 s ahead of its player goes to the slowest preset
    expected to make twice real time for each encode, as many steps at once
    as that takes. A process paused far ahead moves too.
  - *Faster, about to stall*: a process going as fast as it can under
    1.15 × real time, with less than 8 s ready ahead of its player, goes to
    the slowest preset expected to make 1.5 ×, a step faster at least.
  - *Faster, a wrong estimate*: so does one that makes under 1.15 × over
    its last 20 s in its first minute at a preset, whatever is ready ahead.
  - *For the number of encodes*: when software encodes start or end, each
    job 10 s ahead moves to the preset for the new number, once that number
    has stayed the same for a minute. A job leaves its preset for a faster
    one when it leaves each encode under 1.6 × real time.
  - *Not back*: a job that left a preset for a faster one beside other
    software encodes stays off it while as many run, for 5 minutes at most.
    What encodes make together isn't measured, and the estimate that took
    the job there would take it back again.
- A job alone that keeps ahead otherwise stays where it is: it isn't
  restarted because another program takes the processor for a while, nor
  because no preset makes twice real time (4K HDR tone mapped on the CPU,
  where the tone mapping takes more than the encoder).
- Where no preset makes twice real time, what was measured picks none: a
  job keeps the preset it had across a seek, and a new job starts by its
  processors as above. Unless that preset is known not to keep ahead
  (under 1.15 ×): then the job takes the slowest expected to make 1.5 ×,
  or `ultrafast`.
- A process the player went past (a seek into segments made before) is left
  alone until it ends where they begin. Nor does a job move while a request
  waits for a segment its process won't make soon (a seek): the request
  restarts it there, at once.
- An fMP4 job keeps the preset of its first process
  ([fMP4 segments](#fmp4-segments)), which starts at the steady one rather
  than one quick for a start.

### Housekeeping

- A process idle for 60 s (a paused player) is stopped. A job idle for 20
  minutes expires.
- Segments more than 6 minutes behind the playhead are deleted, in small
  batches. In memory, more than a minute behind or 3 minutes ahead.
  Keep the same time behind each [recent reader](#shared-readers) and
  up to 3 minutes ahead of each. Protect a requested segment until opened.
- At start, segments left from an earlier run are removed, and in memory
  those of transcoders that are gone (a crash).
- FFmpeg never outlives the transcoder: on Windows it runs in a kill-on-close
  job object; on Linux every child gets a parent-death signal.
- An FFmpeg run for its output (a cover, a subtitle track) is stopped when
  its time runs out or its output grows too large, with whatever it started
  (the real FFmpeg behind a wrapper script): it leads a process group of its
  own on Unix and has a kill-on-close job object of its own on Windows. Once
  it ends by itself, the rest of its output and log is waited for 2 s at
  most; once stopped, its end is, so that on Windows the files it wrote can
  be removed.
- On shutdown (a signal, or stdin closed with `--exit-with-parent`) all jobs
  are stopped, then open requests get 5 s to finish.

### Failure handling

- FFmpeg failing twice at the same segment returns the error. The job's
  `last_error` holds FFmpeg's last log lines, or why its fMP4 output
  couldn't be used.
- A hardware encoder that fails before the first segment (a driver update, a
  GPU gone, a session refused) hands the job to the software encoder, with a
  warning. After that happens to three jobs, `capabilities.json` is deleted
  and the next start tests the encoders again. An fMP4 job whose init the
  hardware encoder made stays on it instead, and tries again there
  ([fMP4 segments](#fmp4-segments)).

### Renditions

A transcode asked for with `variants` (adaptive bitrate) also comes in
smaller renditions:

- Each is the job's request with its own `max_width`, `max_height` and
  `max_bitrate_kbps`. One is kept only when it is no bigger and has fewer
  bits than the one above; `JobCreated.variants` says how many were kept.
  Remuxes and conversions ignore `variants`.
- They are jobs inside the job, in folders `v1/`…, with segments `v1-{n}.ts`…
  laid out as the job's. Burned-in text subtitles are extracted once and
  copied to them.
- fMP4 renditions each have an init of their own (`v1/init.mp4`, served as
  `v1-init.mp4`), with its own encoder kept, and segments `v1-{n}.m4s`….
  Segment `n` of every rendition starts at the same keyframe time, so a
  player switches between them at any segment.
- `master.m3u8` lists them after the job's own, largest first. It says
  `#EXT-X-VERSION:7` for fMP4 jobs (3 for MPEG-TS), and counts 2 % on top
  of the streams' bitrates for fMP4's headers (5 % for MPEG-TS's). `CODECS`
  comes from the plan and the media, not the init, so the master playlist
  never waits for FFmpeg: H.264 is `avc1…`, HEVC `hvc1…` (FFmpeg is made to
  tag it so), and VP9 and AV1, copied into fMP4 only, `vp09.PP.LL.DD` and
  `av01.P.LLM.DD` (RFC 6381; the level from the stream, or the lowest its
  size and frame rate take; the depth from the probe, or where it gave
  none, VP9's profile's, 8 bits for 0 and 1 and 10 for 2 and 3, else 10
  bits for HDR and 8 for SDR; VP9 over 8 bits with no profile is profile
  2).
- Only [selected sizes](#shared-readers) need running processes.
  When a size stops, it keeps what it made. A cache hit needs no restart.
- They expire with the job. The job's status is the playing rendition's
  (`rendition`, `variants`), with what all of them served.

### Bitrates

A transcode's bitrate is the one asked for (`max_bitrate_kbps`, at least 300
kbps), whatever its size. Without one, it follows its size, with lines counted
as for a 16:9 picture of the same width (a 1920×800 film gets 1080p's 8 Mbps):

| Lines (16:9) | 2000+ | 1400 | 1000 | 700 | 500 | 400 | less |
|---|---|---|---|---|---|---|---|
| Mbps | 20 | 12 | 8 | 4 | 2 | 1.2 | 0.7 |

### Segments in memory

A job's segments are kept in memory instead of `jobs/<id>/` when the request's
`options.in_memory` is on (`transcode_in_memory` in the server, on by
default), the job is throttled, and the transcoder has room.

- Memory is a folder in RAM: `/dev/shm` on Linux, when it is a tmpfs. The
  transcoder keeps `bosh-transcoder-<pid>/<id>/` there (renditions in
  `v1/`…), private to its user and removed at shutdown, or at the next start
  after a crash.
- Each process runs in the folder it writes to, with a copy of the burned-in
  subtitles. Segments are served, edited and pruned there. An fMP4 job's
  `init.mp4` stays on disk: a few kilobytes that players need for as long as
  they play. Conversions and the caches stay on disk.
- Windows and macOS have no folder in RAM by default, so they keep segments
  on disk (`memory.available: false`, "works on Linux only").

Limits:

- **Per job**: segments are kept a minute behind the playhead and up to 3
  minutes ahead.
- **Budget** (`budget_bytes`): at most a quarter of the computer's memory and
  half of the folder's size. A budget under 256 MB counts as none, so
  Docker's default 64 MB `/dev/shm` is too small: give the container
  `--shm-size` (the Docker compose file gives 2 GB).
- **Reservation**: each job (each rendition) reserves 3 minutes of its
  bitrate: a transcode's plus a quarter, a remux's at the source's, 40 Mbps
  when unknown (4K at 20 Mbps: about 700 MB).
- **Admission**: a process goes to memory when its reservation fits the
  budget beside the others' (or what they take, when more), the folder keeps
  64 MB free, and the computer keeps a tenth of its memory free (512 MB at
  least, from `MemAvailable`). Otherwise it goes to disk.
- **Running short**: the job with the most in memory moves to disk, one every
  5 s. Its process restarts on disk at the segment it was making (a paused
  one at the next request). What it made stays in memory until pruned.

## Transcoding features

### Encoders

Each candidate encoder is test-encoded at start, not just listed:

| Encoder | Platforms |
|---|---|
| NVENC, QSV (Quick Sync), AMF | Windows and Linux |
| VAAPI | Linux, on the first Intel or AMD render node (`BOSH_VAAPI_DEVICE` names another) |
| Rockchip MPP | Linux on Rockchip chips (RK3588, RK3568 and the like) ([Rockchip](#rockchip)) |
| VideoToolbox | macOS |
| libx264, libx265 | everywhere (software fallback) |

- `hwaccel = auto` picks the first hardware encoder that works.
- Forced keyframes are IDR frames, so every segment decodes on its own.
- Results are cached in `capabilities.json`, keyed by the FFmpeg binary's
  size and modification time and by the GPUs present (render nodes and their
  drivers, NVIDIA's driver, Rockchip's devices and whether Bosh may open
  them), so a GPU added, or given its group, later is tested. `--redetect`
  ignores the cache.
- Quick Sync's encoders are also test-encoded in low-power mode (Intel's
  fixed-function encoder, `-low_power 1`), Main 10 too for HEVC; where that
  passes (`EncoderInfo.low_power`), jobs and Live TV encode that way. It
  leaves the GPU's shader cores to tone mapping: on an Iris Xe, 4K HDR10
  made 1080p went 13 to 25 % faster and 4K SDR 17 % faster, and a film
  scored as high on VMAF at the same bitrate. H.264 there, jobs' and Live
  TV's, goes without bitrate control per macroblock (no `-mbbrc`): with
  it, PSNR, SSIM and XPSNR found it taking 6 to 16 % more bits than Quick
  Sync's other encoder for the same picture (BD-rate, an SDR film made
  720p and an HDR10 one made 1080p, on an Iris Xe on Windows), without it
  -3 to 11 %, every metric better, as fast. Linux's Quick Sync takes the
  same options; it wasn't measured there. HEVC in low power keeps
  `-mbbrc`. Older Intel GPUs lack the mode and encode as before.
- Each hardware encoder that passes also encodes ten frames of a moving
  picture as jobs have it encode (their options, a keyframe forced
  halfway), which measures how many frames it shows a keyframe after it
  decodes it (`EncoderInfo.reorder_frames`): NVENC's and Quick Sync's
  drivers decide on their B-frames, VAAPI's encoder holds one frame back
  where the driver takes B-frames, and AMF, VideoToolbox, Rockchip and
  Vulkan hold none back with the options jobs give them. A process restarted as it
  plays starts its sound that much earlier
  ([Segments on demand](#segments-on-demand)); none is counted where the
  run fails or its times make no sense.

#### Quick Sync on Linux

Quick Sync's device is made from VAAPI's on the first Intel render node
(`BOSH_VAAPI_DEVICE` names another, unless it is an AMD or NVIDIA GPU's),
in jobs and their start-up tests alike:

```
-init_hw_device vaapi=va:<render node>,driver=iHD -init_hw_device qsv=qs@va
```

- FFmpeg's own Quick Sync device is on the first render node, which is
  another GPU's on a computer with an NVIDIA or AMD card beside Intel's
  graphics. Its decoder, filters and encoder then use `qs`, and VAAPI's
  decoder `va`.
- Quick Sync needs Intel's runtime besides the VAAPI driver: `libmfx-gen1.2`
  for 11th-generation Core (Tiger Lake) and later, `libmfx1` for older. The
  Docker image has only the first (Debian 13 dropped `libmfx1`), so older
  Intel graphics fail Quick Sync's encoder test there and transcode with
  VAAPI.

Every encoder is capped at the job's bitrate (`-maxrate`, with a two-second
buffer) and may spend less on easy content. The start-up test uses the same
options.

| Encoder | Rate control |
|---|---|
| NVENC | VBR by quality: `-rc vbr -cq 23` (26 for HEVC) |
| AMF | peak-constrained VBR: `-rc vbr_peak` |
| x264, x265 | CRF 21 and 24 |
| VAAPI | `-rc_mode VBR` (FFmpeg picks CBR when bitrate equals maxrate) |
| Quick Sync | maxrate one bit above the bitrate, so FFmpeg picks VBR; `-mbbrc 1`, but for H.264 in low power. |
| Rockchip MPP | `-rc_mode VBR` (between a sixteenth of the bitrate and `-maxrate`) |
| VideoToolbox | `-maxrate` (`DataRateLimits`, a hard limit over one second) |

AMF HEVC needs no `-header_insertion_mode`: with `-forced_idr 1` FFmpeg sends
the VPS, SPS and PPS with every forced keyframe.

#### Rockchip

Rockchip chips (RK3588, RK3568 and the like) decode and encode with MPP
and scale with RGA. They need Rockchip's kernel (`/dev/mpp_service`) and
Pley's pley-ffmpeg on arm64, which the ARM64 Docker image has
([deploy/docker](../deploy/docker/README.md#hardware-transcoding)), or
another FFmpeg with jellyfin-ffmpeg's Rockchip patch; FFmpeg's own `h264_rkmpp` fails
the start-up test.

- **Encoding.** `h264_rkmpp` and `hevc_rkmpp`, 8-bit only (kept HDR goes to
  x265), with `-flags:v +low_delay` so forced keyframes land on segment
  boundaries. Tested at start-up into MPEG-TS and fMP4, then at 3840×2160;
  where that fails, at 1920×1080 and 1080×1920, each tried again before
  it's given up (4K too, where 1080p passed). One that passes 4K is tried
  at 2160×3840 too; where that fails, its sizes are 3840×2160 and, where it
  passes, 1080×1920 (a box each, so portrait output within 3840×2160's
  box, up to 2160 lines, still fits).
  Those that pass are the encoder's `max_sizes` (RK3568's stop at 1080p).
  Larger output, a job's or a live channel's, goes to the software encoder.
- **Zero-copy.** SDR without burned-in subtitles stays on the chip:
  `-init_hw_device rkmpp=rk -hwaccel rkmpp -hwaccel_device rk
  -hwaccel_output_format drm_prime`, then
  `scale_rkrga=…:format=nv12:force_original_aspect_ratio=disable` into the
  encoder. MPP's decoders have no software fallback, so this takes only
  codecs that passed it at start-up (`gpu_pipelines[].codecs`) and the
  test into memory below too, as a software encoder standing in for MPP's
  gets its frames that way.
- **Into memory.** Frames for CPU filters, x264, or MPP's encoder where
  they failed the zero-copy test go through `scale_rkrga=…,hwdownload`:
  NV12 (`gpu_pipelines[].to_memory`), or P010 for the tone mapper where
  RGA3 (RK3588) makes it (`gpu_pipelines[].p010`). P010 is tested from
  every clip, 8-bit ones too, as some HDR is stored in 8 bits (once, and
  not logged: RGA2 refuses every clip's). MPP decodes the codecs that
  passed these tests, whatever the zero-copy test said. Otherwise 10-bit
  video is decoded on the CPU (MPP's 10-bit frames are packed NV15).
- **Start-up tests** decode 720p clips and scale them to 360p, as jobs
  ask MPP and RGA for, where other GPUs' tests take 320x240 to 160x120.
- **CPU decoding** for video past RGA's limits (8× scaling, under 68
  pixels wide), interlaced video, HDR10+ that libplacebo reads, and Dolby
  Vision whose metadata a tone mapper reads (libplacebo's, or OpenCL's and
  `tonemapx`'s where Rockchip's decoder doesn't bring it, below). MPP still encodes.
  OpenCL reads no HDR10+, only the static HDR10 metadata MPP's decoder
  brings too: MPP decodes HDR10+ for it.
- **Dolby Vision.** MPP's HEVC decoder reads Dolby Vision's metadata from
  10-bit HEVC (the RPUs after each picture) and puts it on each frame,
  matched by its timestamp. Where a start-up test sees RGA bring every
  frame of a profile 5 clip to memory with it (`rkmpp_dovi`, `showinfo`
  naming it on each; run only where OpenCL tone maps or `tonemapx` reshapes
  profile 5), MPP decodes Dolby Vision for OpenCL and profile 5 for
  `tonemapx`, which tone map it from memory by that metadata. The clip has no B-frames: a bare stream
  has no timestamps, and MPP makes them up in decoding order, so frames
  shown out of it would lose theirs. Jobs take MPP's metadata only from
  files whose packets have their own (Matroska, MP4 and MOV, MPEG-TS).
  Dolby Vision in AV1 is decoded on the CPU: MPP reads RPUs from HEVC
  alone. Pley tone maps it on the Mali GPU too (`rkmpp_opencl_dovi`), on a
  route Bosh doesn't have yet.
- **Turned pictures.** Where start-up tests pass (`rga_turns`: H.264 in
  NV12 and 10-bit HEVC in P010, by each of the three turns; P010 only
  where RGA brings 10-bit HEVC to memory in it), RGA turns a picture shown turned by a quarter or
  a half as it scales it (`vpp_rkrga=…:transpose=clock`, `cclock` or
  `reversal`, its size the frames' before they turn, then `setsar` telling
  the frames the source's pixel shape turned, at the output's size, as
  FFmpeg's own turning does),
  and the stream's display matrix is set aside
  (`-display_rotation:<index> 0`), so FFmpeg neither turns the frames
  again nor tells players to. Not where the matrix mirrors the picture as
  well (`MediaStream.mirrored`), whose mirroring only
  FFmpeg's turning follows. Elsewhere turned video is decoded on the CPU,
  which turns it ([Turned pictures](#turned-pictures)). RGA's limits apply
  to the frames as decoded, before they turn. A process whose RGA turning
  fails before it made anything (FFmpeg names `vpp_rkrga`) is taken for
  MPP's decoder failing, a guess as a crash is: the CPU decodes and turns
  for the next one.
- **Saying why.** The start-up log lists the codecs MPP's decoder passed
  for and those RGA brings to memory in 10 bits, 8-bit ones included
  (`Rockchip decodes [h264, hevc, hevc10], straight into its encoder
  [h264, hevc, hevc10], in 10 bits for tone mapping [h264, hevc, hevc10]`;
  then whether MPP brings Dolby Vision's metadata and RGA turns pictures,
  `Dolby Vision's metadata from Rockchip's decoder, turned pictures turned
  by RGA`; straight
  into its encoder only those that reached memory too, as the planner
  takes them), or that it
  decodes nothing, and why: FFmpeg lacks its decoder (`-hwaccel rkmpp`)
  or RGA's scaler (`scale_rkrga`, `Capabilities::scale_rkrga`), so no
  test ran, or no test passed, or frames went straight into its encoder
  but none came to memory. A Rockchip test that fails is tried again with no other
  test running, and where it fails again the log quotes what FFmpeg said
  (its first line and its last two, without the test folder's path); one
  that didn't finish isn't tried again, which would hold up the start. A
  test clip that can't be made is logged too. Where MPP's or RGA's device
  is there and Bosh may not open it, the log warns at every start, naming
  the device and the fix: a group to join where opening it is refused
  (`EACCES`; a test by hand as root opens it), or the device to pass to
  the container where the container's device rules refuse it (`EPERM`: a
  `/dev` shared without `--device`). A job that MPP encodes and
  the CPU decodes says why among its warnings (`decoding on the CPU: the
  video is interlaced`, or that MPP can't read the device tree); the log's
  line for a new job names the source's HDR, its decoder and the warnings.
- **Pixel shape.** MPP writes no sample aspect ratio, so `h264_metadata` or
  `hevc_metadata` writes the source's (`MediaStream.sample_aspect_ratio`).
- **Failures.** An MPP decoder failing before the first segment, FFmpeg
  saying it was decoding the video that failed (any error from the video's
  decoder, told by FFmpeg's log context, `[vist#0:0/…] [dec:…]`, from 7.0
  on, whatever it says; else its input stream's errors, `-hwaccel rkmpp`
  not setting up, MPP's `errinfo` frame)
  or crashing (`SIGSEGV`, `SIGBUS`, `SIGABRT`, `SIGILL`, `SIGFPE`, not `SIGKILL`), hands
  decoding to the CPU, not counted against the segment. Another failure (a read
  error, a share slow to answer) leaves MPP decoding, counted as on other
  GPUs. The hardware encoder failing in the next process to end by itself
  (not one stopped for a seek) undoes it, only after a crash. A conversion failing before
  its first frame retries once on the CPU.
- **The chip's name.** MPP tells which chip it runs on, and so which
  codecs it has, only from `/proc/device-tree/compatible`, which points
  into `/sys/firmware`: Docker hides it unless the container has
  `security_opt: systempaths=unconfined`, and on a host with AppArmor
  Docker's profile refuses reading it unless the container has
  `apparmor=unconfined` too
  ([deploy/docker](../deploy/docker/README.md#hardware-transcoding)).
  Without it, MPP takes the chip for one with H.264 and none of HEVC, VP9
  or AV1, whose tests then fail. Where `/dev/mpp_service` is there, the
  file can't be read and `hevc_rkmpp` failed its test, the log warns at every start and capabilities say
  `rockchip_chip_unknown` (Settings → Playback → Transcoder and
  setup's Playback step show it). The
  warning names what is missing. Where the file is missing or empty, that
  is `systempaths=unconfined`, and `apparmor=unconfined` with it for a
  host with AppArmor, whose refusal Docker's mask hides. Where the file is
  there and reading it is refused, as AppArmor's profile for Docker does,
  it is `apparmor=unconfined` alone; where the transcoder runs with an
  SELinux label (`/proc/self/attr/current`, `system_u:system_r:container_t:…`),
  SELinux refused it, and it is `label=disable`. The cause, found at every
  start, is `rockchip_chip_hidden` (`masked`, `apparmor`, `selinux`), so
  the notice names the same option as the log. Whether the file can be read is part
  of the cached capabilities' key, so they are tested again once it can.
- A transcoder with Rockchip MPP needs a server that knows it: update the
  server first. Servers from this one on read an `accel` they don't know
  (`EncoderInfo.accel`, `hwaccel`) as `unknown` rather than refuse it; a
  job asking for one encodes in software.

#### AMF on Windows

- FFmpeg uploads frames to a Direct3D 11 device on the AMD GPU (whichever
  adapter it is) rather than leaving AMF to copy them from system memory,
  which is several times slower. The decoder uses the same device. Only where
  the start-up test passed (`amf_upload`):

  ```
  -init_hw_device d3d11va=dx:,vendor_id=0x1002 -filter_hw_device dx
  -hwaccel d3d11va -hwaccel_device dx ... format=nv12,hwupload
  ```

  libplacebo makes a Vulkan device of its own. A software encoder standing in
  for AMF, and OpenCL tone mapping, take frames from memory.
- `h264_amf` writes no color primaries, so
  `-bsf:v h264_metadata=colour_primaries=…` adds them (BT.709 after tone
  mapping, else the source's own), where FFmpeg has the filter
  (`h264_metadata`). `hevc_amf` writes them itself.
- 8-bit SDR video stays on the GPU throughout (decoded into Direct3D 11,
  scaled by `scale_d3d11`) for each codec whose pipeline passed its start-up
  test (`gpu_pipelines`). FFmpeg 9.0's `scale_d3d11` fails that test on Vega
  graphics, which then use the upload above.

### Hardware decoding

- The decoder is paired with the encoder: `cuda` with NVENC, `d3d11va` with
  QSV or AMF on Windows, `vaapi` with VAAPI (and QSV on Linux),
  `videotoolbox` with VideoToolbox, `rkmpp` with Rockchip's
  ([Rockchip](#rockchip)). FFmpeg falls back to software decoding
  when the GPU doesn't decode the codec. Quick Sync's own decoders (`qsv`)
  decode for its zero-copy pipeline, and for some frames that go to memory
  (below); they have no software fallback, so they decode only what their
  pipeline's start-up test passed. Where one still fails on a video before
  its job's first segment, the job's next process decodes with FFmpeg's
  decoder paired with the encoder, which does fall back, and the job warns
  of it; the failure doesn't count against the segment.
- A job whose hardware decoder failed to start shows `cpu` as its decoder,
  with a warning.
- **Scaling on the GPU first.** Frames that go to system memory (for
  burned-in subtitles, tone mapping on the CPU or with OpenCL, or
  x264/x265) are first scaled by the GPU that decoded them, so only the
  output's pixels are copied: `scale_cuda` (10 bits for tone mapping and kept HDR),
  `scale_vaapi` (8 bits only) or `vpp_qsv` (10 bits too). Only where the
  decoder's pipeline passed its start-up test for the codec
  (`gpu_pipelines`); not for interlaced video, nor for libplacebo, which
  scales as it tone maps, except after Quick Sync's decoder. Mesa's D3D12
  VAAPI driver (WSL) crashes in `scale_vaapi`, so it fails the test.
- **Quick Sync into memory.** A Quick Sync job whose frames go to memory
  decodes with `qsv` where its pipeline passed for the codec, and
  `vpp_qsv` scales the frames on the way, libplacebo's too, which then
  tone maps at the output's size. Direct3D 11's decoder copies them whole
  (25 MB a frame of 4K HDR), and some Intel drivers give it no HEVC at
  all; VAAPI's scaler makes no 10 bits. Direct3D 11 (VAAPI on Linux) still
  decodes 8-bit video kept at its size (its copy to memory costs the CPU
  less), interlaced and turned video, Dolby Vision that libplacebo or
  OpenCL reads, and HDR10+ that libplacebo reads: Quick Sync's decoder
  reads none of that metadata, and Dolby Vision profile 5's colors are in
  it. OpenCL reads no HDR10+, only the static HDR10 metadata Quick Sync's
  decoder brings too: Quick Sync decodes HDR10+ for it. A software encoder standing in
  for Quick Sync's gets its frames through `vpp_qsv`.
- **Where that decoder fails.** Some Intel drivers give Direct3D 11 no HEVC,
  and FFmpeg then decodes on the CPU. For Dolby Vision over an HDR10 base
  layer (profiles 7 and 8.1) and for HDR10+, Quick Sync decodes and scales
  that base layer instead, from the job's next segment on and from the start
  of the jobs that follow with video of the same kind for half an hour
  after it last failed, and libplacebo tone
  maps the HDR10 picture, the metadata unread. The job's status then says
  `decoder: qsv`, without the warning. On an Iris Xe, a 4K60 profile 8.1
  clip made 1080p went from 1.2 times real time on 2.8 cores to 2.2 times
  on half a core. Profile 5, whose colors are in the metadata, stays on
  the CPU.
- **Chroma and depth.** The start-up tests decode 8- and 10-bit 4:2:0
  video, and 10-bit 4:2:2 HEVC (what cameras record). Other video (4:2:2
  H.264, 4:4:4, 12 bits) stays off the GPU pipelines and Vulkan decoding,
  decoded by `d3d11va`, `vaapi`, `cuda` or `videotoolbox`, which hand what
  the GPU can't decode to the CPU. For example, Intel's decoders fail on
  4:2:2 H.264. A video's depth is its probe's; where ffprobe couldn't
  say it (it gives no pixel format for a stream whose decoder it couldn't
  open), HEVC, whose 10-bit clip is a start-up test of its own, is 10 bits
  for `Main 10`, and for HDR with no profile either; other video is 8
  bits, as is HEVC otherwise. The server's playback decisions, the depth
  the Jellyfin-compatible API gives, HLS's name for HEVC and the probe's
  rule that untagged 10-bit BT.2020 is HDR10 all start from this depth.
  A Rockchip job whose HDR goes by a key RGA's 10-bit test doesn't run
  for (8-bit or 4:2:2 HEVC, H.264, VP9) says the test runs for `hevc10`
  and `av1` alone.
- **Vulkan decoding** (into libplacebo) counts for a codec only when the
  start-up test's frames reach the filters in Vulkan memory. GPUs whose
  driver lacks Vulkan video decoding (AMD's for Vega graphics on Windows,
  say) decode with the encoder's decoder instead.

### Tone mapping

HDR10, HLG and Dolby Vision are tone mapped to SDR BT.709 by the best
available tone mapper:

| Order | Tone mapper | Runs on | Notes |
|---|---|---|---|
| 1 | `libplacebo` | GPU (Vulkan) | Applies Dolby Vision RPU reshaping, so **profile 5** has correct colors. |
| 2 | `tonemap_opencl` | GPU (OpenCL) | |
| 3 | `tonemapx`, `tonemap_lut` or `zscale` + `tonemap` (zimg) | CPU | At the output's size. By the video and what FFmpeg has ([On the CPU](#on-the-cpu)). |

- With Vulkan on the CPU only (Mesa's llvmpipe), libplacebo comes last; only
  profile 5 picks it, at `fast` ([libplacebo quality](#libplacebo-quality)),
  where neither OpenCL nor `tonemapx` reshapes it. Thumbnails and seek
  previews go by the same rule, but for OpenCL.
- libplacebo tone maps by the stream's own metadata (`peak_detect=0`), so
  segments from different FFmpeg processes match at the seams. Thumbnails and
  seek previews do the same. Its curve is ITU-R BT.2390's EETF
  (`tonemapping=bt.2390`, libplacebo's knee): the master's luminance is
  kept below the knee, against BT.2408's 203 cd/m² reference white for
  SDR, the highlights above it are rolled off to the target's peak, and
  black stays black, so letterbox bars stay at luma 16. On a PQ gray ramp
  mastered at 1000 cd/m² and made SDR it came within 9 code values on
  average of the master's luminance up to 203 cd/m²; libplacebo's default
  curve (`tonemapping=auto`, a spline) was 21 off, darkening the
  mid-tones, and that with a brightness lift 12 off, with black raised to
  luma 19. The recommendation's own knee (`tonemapping_param=0.5`) came
  within 6 but left bright clouds without detail. libplacebo goes by the
  mastering display's peak before the content's (MaxCLL), so a film
  mastered at 4000 cd/m² that peaks lower is compressed sooner. It renders
  the master, not a film's own SDR grade, which colourists often make
  darker in bright scenes. HDR10 that carries no metadata of its
  brightness (no mastering display, no content light levels) is taken by
  libplacebo for PQ's own 10000 cd/m² peak and comes out far too dark;
  with Pley's FFmpeg (`placebo_fallback_peak`) it is tone mapped from
  1000 cd/m², what most HDR10 films are mastered to (`fallback_peak=1000`),
  in transcodes, seek previews and frame grabs.
  `tonemap_opencl` as FFmpeg releases it measures the peak frame by frame,
  which can't be turned off, so its brightness can jump between processes;
  pley-ffmpeg's goes by the stream's
  metadata, and applies Dolby Vision's reshaping. Where it lists BT.2390
  (`opencl_bt2390`, also jellyfin-ffmpeg's), OpenCL tone maps with
  `tonemap=bt2390:tonemap_mode=max`: Hable came out a fifth too dark
  there, and this mode clips the fewest highlights and comes nearest to
  libplacebo's picture, so a job that moves between them changes little.
  HDR10 that starts on OpenCL on Intel's GPU on Windows gets a curve of its
  own ([HDR on OpenCL](#sharing-the-gpu)). FFmpeg's own keeps Hable. HDR10
  and HDR10+ whose frames carry no mastering display is tone mapped from
  1000 cd/m² by either (`peak=10`, in 100 cd/m²), as libplacebo does it; a
  stream with content light levels alone is taken for 1000 cd/m² as well.
- Dolby Vision profiles 7 and 8 have an HDR10- or HLG-compatible base layer
  and work with any tone mapper. Profile 5 without libplacebo, or Pley's
  FFmpeg's OpenCL or `tonemapx`, plays with off colors, with a warning. Profile 7 with
  a full enhancement layer is tone mapped from its base layer alone
  ([Profile 7's full enhancement layer](#profile-7s-full-enhancement-layer)).
- libplacebo caches compiled shaders in `libplacebo/` (saving about 0.2 s at
  every start, seek and quality switch) with FFmpeg 8 and later, whose
  libplacebo filter lists `shader_cache` (`ffmpeg -h filter=libplacebo`,
  checked at start-up). It doesn't when the folder's path holds a character
  FFmpeg's filter syntax reads (`, ; [ ] ' :`, other than a drive's colon).

#### On the CPU

The CPU tone maps with one of three filters, each tried at start-up on
frames like a transcode's, planar and P010. The job's status and log name the
one it runs (`tonemapx`, `tonemap_lut` or `zscale`), and the
`detected` line each that is used. `tonemappers` and the `tonemap` option
say `zscale` for all three.

| Filter | FFmpeg | Used for |
|---|---|---|
| `tonemapx` | pley-ffmpeg (the Docker image's), jellyfin-ffmpeg | HDR10, HDR10+ and Dolby Vision over an HDR10 base layer; Dolby Vision profile 5 with pley-ffmpeg |
| `tonemap_lut` | pley-ffmpeg | in place of `tonemapx`, but for profile 5, and for HLG, where the Mac's GPU tone maps (`vt_tonemap`) |
| `zscale` + `tonemap` | any with zimg | the rest: HLG, frames tagged neither PQ nor HLG, and everything where FFmpeg has neither |

```
scale=1920:1080:flags=bicubic,tonemapx=tonemap=bt2390:desat=0:t=bt709:m=bt709:p=bt709:r=tv:peak=100:apply_dovi=0:format=yuv420p
```

- **tonemapx** runs BT.2390's curve on the brightest of the three colors,
  as `tonemap_cuda` and OpenCL are told to, with loops for AVX2, SSE 4.2 and
  NEON, and plain ones for any other processor, which made the same
  picture. On an M1 Max a frame of 4K HDR10 kept at its size took 65 ms of
  the CPU's time, decoding included, against zimg's 139; made 1080p, 44
  against 52, of which decoding and scaling are 33. Its grays come out near
  libplacebo's, where zimg's chain is darker (100 cd/m² at 179 of 255,
  libplacebo 176, zimg 157); saturated colors stay purer than
  libplacebo's.
- **Its peak** is told, as it reads no HDR10 metadata: the content's
  brightest pixel (MaxCLL), else the mastering display's
  (`MediaStream.hdr10_peak`), and 1000 cd/m² at least, or without either
  (`peak=100`, in tens of cd/m²). Taking over from NVIDIA's GPU, it goes on
  from the 1000 cd/m² that was told for HDR10 without a mastering display,
  whatever its MaxCLL. Told less than some 800 cd/m², it makes
  whatever is brighter than that darker, down to black.
- **Profile 5** it reshapes by the metadata on the frames, whose peak it
  takes, so FFmpeg's own decoder brings them (on the GPU where it can), or
  Rockchip's where [its test passed](#rockchip), not Quick Sync's.
  jellyfin-ffmpeg's keeps every frame's metadata in memory (some 240 MB an
  hour), so it isn't asked to: only FFmpeg whose version ends in `-pley` is.
- **tonemap_lut** reads the table `tonemap_videotoolbox` does, libplacebo's
  picture (within 2 of 255 on test colors), so a job that moves from the
  Mac's GPU to its CPU goes on looking the same. It takes about zimg's
  time, so elsewhere tonemapx does the work.
- **HLG** isn't tonemapx's: it came out far too dark (100 cd/m² at 130 of
  255, where libplacebo makes 180 and zimg's chain 157).

#### Profile 7's full enhancement layer

Dolby Vision profile 7 carries a second layer over its HDR10 base layer. A
minimal one (MEL) adds nothing to the picture; a full one (FEL) holds part
of it, and on some titles part of its brightness. FFmpeg as released
doesn't read that layer, so a transcode of a stream the probe found a full
layer in (`MediaStream.dv_el: fel`) is made from its HDR10 base layer, by
the base layer's own static metadata, the Dolby Vision metadata unread
(libplacebo's `apply_dolbyvision=0`).

- That metadata's brightness (level 1, each scene's maximum and average)
  describes the picture with the layer. On titles whose full layer carries
  part of the brightness, the base layer tone mapped by it comes out too
  dark or too bright, so it is left unread: the picture the title's HDR10
  grade gives.
- As HDR10, the stream takes HDR10's paths: Quick Sync decodes and scales
  it, and its scaler tone maps it where the GPU falls behind
  ([Sharing the GPU](#sharing-the-gpu)). Pley's FFmpeg's OpenCL is told
  not to read the metadata either (`apply_dovi=0`).
- HDR10+ in the base layer is the base layer's own: still read.
- A minimal layer, a layer not known and
  the other profiles aren't concerned: their metadata is read.
- Seek previews and frame grabs are made from the base layer alone too.

#### libplacebo quality

libplacebo runs at one of three qualities (`tonemap_quality` in the job's
video plan):

| Quality | Options beyond its defaults |
|---|---|
| `high` | none |
| `balanced` | `upscaler=bilinear:contrast_recovery=0` |
| `fast` | balanced's, plus `downscaler=bilinear:dithering=none:gamut_mode=clip`; `skip_aa=1` where the output is at least half the source's size; `force_low_bit_depth_fbos=yes` for SDR output |

- At start, each quality is timed on synthetic 4K PQ frames made 4K SDR
  (`tonemap_speed`), from `fast` to `high`, for 20 s at most, after one
  untimed run (the first libplacebo process starts slower than the rest).
  Each is 36 frames' difference between a 6-frame and a 42-frame run, tried
  twice where the time allows, the fastest of each length counting: a slow
  start only ever slows a run, and a short run paired with its own long one
  could read several times too fast. A quality not reached in that time is
  never used, and none reads slower than a dearer one: each does less than
  the one above it.
- A process takes the best quality that measured at least twice what the jobs
  tone mapping with libplacebo need together, itself included; when none
  did, the best of those within 5 % of the fastest: on an RTX 5070 `fast`
  measures no faster than `balanced`, and four 4K transcodes at once went
  as fast at `balanced`, with its dithering. Each job needs its frame rate × (0.6 × the source's
  pixels + 0.4 × the output's) relative to 4K, so a 4K film made 1080p needs
  less than one kept 4K. The source's pixels count where Quick Sync scaled
  the frames first too: its decoder and scaler work on the GPU libplacebo
  does (a 4K60 HDR10 film made 1080p went at 0.45 of what libplacebo alone
  measured at 1080p on an Iris Xe). Renditions start at their job's quality.
- Dolby Vision that OpenCL could tone map instead
  ([Sharing the GPU](#sharing-the-gpu)) needs more: its frames come to
  libplacebo whole through memory, which takes 7 ms a 4K frame at its
  fastest besides the tone mapping, whatever the quality. What is left of
  each second at 1.2 times real time is what the tone mapping has: 4K at
  24 frames a second needs 1.25 times as much, at 60 twice.
- Without a measurement, `high`; on a CPU's Vulkan (`placebo_software`),
  `fast`. There, where only Dolby Vision profile 5 goes to libplacebo,
  `high` made a 4K clip of it 1080p at 5 frames a second with x264 on 16
  cores, too slow for its first segment to be ready in time. `fast` made it
  at 27 (a 24 fps film at 1.1 times real time), 720p at 35 and 4K at 8.8,
  the picture within 3 of 255 of `high`'s on average.

#### On NVIDIA's GPU and the Mac's

NVIDIA's GPU and a Mac's have tone mappers of their own in pley-ffmpeg and jellyfin-ffmpeg:
`tonemap_cuda` and `tonemap_videotoolbox`, which runs in Metal. Where its
start-up test passed (`cuda_tonemap`, `vt_tonemap`: a 10-bit HEVC clip
tagged HDR10, from the GPU's decoder through it into its H.264 encoder;
the Mac's with pley-ffmpeg's scaling and table, which jellyfin-ffmpeg's
lacks, so there the CPU tone maps), HDR made SDR in Automatic goes from
the decoder through the scaler and the tone mapper into the encoder
without a frame leaving the GPU (status `tonemap: tonemap_cuda` or
`tonemap: tonemap_videotoolbox`, `pipeline: gpu`), in place of OpenCL,
which gets the frames through memory, and of the CPU. libplacebo, where
it tone maps, goes on doing so: it reads HDR10+ and profile 7's
enhancement layer too: in the Docker image, whose NVIDIA driver brings
Vulkan, NVIDIA's GPU tone maps with libplacebo, and `tonemap_cuda` where
Vulkan isn't there. Where:

- the encoder is the GPU's own (NVENC, VideoToolbox), hardware decoding is
  on, and the GPU decodes the codec without leaving it (`gpu_pipelines`);
- HDR isn't kept, the video isn't deinterlaced or turned, and the GPU can
  lay its subtitles on, if any are burned in
  ([Subtitle burn-in](#subtitle-burn-in));
- the frames are tagged PQ or HLG, or not at all (then tagged PQ), or the
  video is Dolby Vision profile 5: the tone mappers refuse others, such as
  profile 8.2 over an SDR base layer;
- the CPU tone maps too (`zscale` among `tonemappers`): it takes over in
  the process that follows where the GPU's decoder or encoder fails, where
  x264 stands in for the encoder, and in a conversion whose first try
  failed before its first frame, with the filter that comes nearest the
  GPU's picture ([On the CPU](#on-the-cpu)).

```
tonemap_videotoolbox=w=1920:h=1080:lut=1:apply_dovi=0:t=bt709:m=bt709:p=bt709:r=tv:format=nv12
```

On a Mac it scales and tone maps in one pass (`w`, `h`, pley-ffmpeg's):
`scale_vt` before it cost a fifth of the frame rate, the GPU waited on
twice a frame. It reads pley-ffmpeg's table of the whole conversion
(`lut=1`), so the picture is libplacebo's: on nine scenes in PQ and HLG
its luma came within 51 to 62 dB of libplacebo's (PSNR). The CPU that
takes over reads the same table (`tonemap_lut`). Dolby Vision is tone mapped from its HDR10 base
layer, its metadata unread (`apply_dovi=0`), but for profile 5, which has
no picture without its reshaping: it gets NVIDIA's curve on the Mac too,
`apply_dovi` left on, and `tonemapx` on the CPU. pley-ffmpeg's VideoToolbox decoder doesn't wait on
each frame before taking the next, bit for bit the same pictures; after a
frame that fails to decode it waits on each for a while, as FFmpeg's
does, though a damaged stream can lose a few more frames before its next
keyframe. On an M4 Pro, 4K HDR10 made 1080p decoded at 698 frames a
second, against 334 waiting on each, and tone mapped at 669 (626 with
text drawn on), encoded by `h264_videotoolbox` at 228, which is then what
holds it back. A Mac running Bosh from launchd
([deploy/launchd](../deploy/launchd/bosh.plist)) uses Homebrew's FFmpeg
unless `BOSH_FFMPEG` and `BOSH_FFPROBE` name pley-ffmpeg's macOS build
(`ghcr.io/pley-media-server/pley-ffmpeg-macos`, Apple silicon); Homebrew's
have none of these filters: `ffmpeg-full` tone maps HDR on the CPU with
`zscale`, and plain `ffmpeg`, which lacks that too, doesn't tone map it.

NVIDIA's is `scale_cuda=…:format=p010le` and
`tonemap_cuda=tonemap=bt2390:tonemap_mode=max:desat=0:apply_dovi=0`:
BT.2390 without desaturation, by the stream's metadata and the brightest
channel, OpenCL's curve for Dolby Vision. HDR10 without metadata of its
brightness is tone mapped from 1000 cd/m² (`peak=100`, in tens of
cd/m²), and so is Dolby Vision's HDR10 base layer whose frames say no
brightness at all (their MaxCLL it reads itself), rather than from PQ's
10,000, which made the picture far too dark.

#### Sharing the GPU

Several jobs tone mapping with libplacebo share the GPU (`src/share.rs`):

- **Decoding on the CPU.** A job decodes on the CPU (status `decoder: cpu`)
  when all of these hold:
  - its GPU would decode into memory for libplacebo and encode on the same
    video engine (AMF, VAAPI, Quick Sync; not NVIDIA), and wouldn't scale
    the frames first (Quick Sync does: those jobs stay on the GPU);
  - the GPU falls behind: no quality measured fast enough for the jobs, or
    they fell behind even at `fast`;
  - the CPU keeps 2 cores free after its decoders (4 cores for 4K at 24 fps,
    in proportion to pixels and frame rate) and other programs' load, within
    the transcoder's own CPU limits (a container's `--cpuset-cpus` or
    `--cpus`, systemd's `CPUQuota=`);
  - no software encode runs, and `--cpu-decode` isn't `never`.
- **Learning from what jobs make.** A process that has run 30 s falls behind
  when its speed over the last 20 s is under 1.05× real time with less than
  8 s ready past what its player asked for. Then:
  - if another job tone mapping alike makes at least twice as much, this one
    waits on something of its own (its disk), and nothing is learned;
  - if the CPU is at least 90 % busy, the jobs decode on the GPU;
  - else the GPU fell behind at its quality: a cheaper one, and at `fast` the
    CPU decodes where it has the cores, or OpenCL or Quick Sync tone maps
    (below).

  A lesson holds for 10 minutes after it was last confirmed, while the load
  stays at least 0.9 of what it was; then the start-up measurement is tried
  again. Each is logged once, at `info`. The load is what libplacebo has to
  do: a job moved to OpenCL or Quick Sync tone mapping counts only when it
  is the one asking to go back, or the one that fell behind. Nothing is
  learned in the 20 s after a job tone mapping there ends: a speed over the
  last 20 s tells of the load there was, and a job left alone by five
  others would teach that the GPU falls behind with one. A job starting
  holds nothing back: what fell behind beside fewer falls behind beside
  more.
- **Tone mapping on Quick Sync.** Where the GPU falls behind (as for decoding
  on the CPU), HDR10 made SDR that Quick Sync decodes and scales is tone
  mapped by its scaler instead (status `tonemap: vpp_qsv`), where
  that passed a start-up test (`qsv_tonemap`), libplacebo isn't asked for
  (`tonemap=libplacebo`) and the video carries HDR10's static metadata
  (`MediaStream.hdr10_metadata`, the mastering display's): Quick Sync's
  scaler tone maps by it and passes the picture through untouched without
  it, and VAAPI's refuses the frames. The start-up test's clip carries it for that reason. Dolby Vision
  over an HDR10 base layer (profiles 7 and 8.1) and HDR10+ move there too,
  as that base layer: FFmpeg's own decoder brings libplacebo their frames
  with their metadata, and where the GPU falls behind, or the CPU has no
  time to spare (it decodes them where the GPU's decoder fails), Quick Sync
  decodes, scales and tone maps the HDR10 picture under it, the metadata
  unread (a 4K60 profile 8.1 clip made 1080p went at 3.4 times real time on
  a fifth of a core on an Iris Xe). Profile 5 has no such picture. On
  Windows, Dolby Vision and HDR10+ go to OpenCL first where the GPU falls
  behind, and HDR10 from the start ([HDR on OpenCL](#sharing-the-gpu),
  below); they come here where OpenCL failed on them and the GPU falls
  behind. The route: scaled in 10 bits, then brightness 16 up and tone
  mapped to NV12 at the output's size, each in a pass of its own (Quick Sync
  does each at the size it is given), into `h264_qsv` without leaving the
  GPU (to memory for x264 standing in, or for burned-in subtitles). An fMP4
  job's frames go through memory to `h264_qsv` too where its encoder would
  code them at another size from its scaler's surfaces than from memory
  (720 lines as 736, say: the surfaces are rounded up to 32, H.264 from
  memory to 16), so that every process writes the init segment the first
  one did; 1080p and transport stream segments aren't concerned. It costs
  the GPU a fraction of libplacebo's work: a 4K60 film made 1080p went at
  about 225 frames a second rather than 99 to 127 on an Iris Xe on Windows,
  and two at once at 120 each. Its picture is further from libplacebo's
  than OpenCL's: on a film mastered at 1000 cd/m² (Netflix's Sol Levante)
  its luma came within 19 dB of libplacebo's (PSNR), a sixth darker on
  average, where OpenCL's came within 30. So it is only for when libplacebo
  can't keep up, after OpenCL where OpenCL takes the video. On Linux the curve is VAAPI's, the
  Intel driver's own, the frames mapped to VAAPI's device and back rather
  than copied, as Jellyfin does there:

  ```
  vpp_qsv=…:format=p010le,vpp_qsv=procamp=1:brightness=16,
  hwmap=derive_device=vaapi,format=vaapi,tonemap_vaapi=format=nv12:p=bt709:t=bt709:m=bt709,
  hwmap=derive_device=qsv,format=qsv
  ```
- **HDR on OpenCL.** OpenCL tone maps HDR10 in libplacebo's place from the
  start, and Dolby Vision and HDR10+ where the GPU falls behind or the CPU
  has no time to spare (status `tonemap: opencl`, `decoder: d3d11va`,
  `pipeline: gpu`), without a frame leaving the GPU: Dolby Vision by the
  same metadata, HDR10 and HDR10+ by HDR10's static metadata (OpenCL reads
  no HDR10+). It comes before decoding on the CPU and before Quick Sync's
  tone mapping, which leaves Dolby Vision's metadata unread, has nothing of
  profile 5 to tone map, takes no HDR10 without metadata of its
  brightness, and whose picture is further from libplacebo's (above).
  Where:
  - its start-up test passed (`qsv_opencl_dovi`): Windows, with pley-ffmpeg or jellyfin-ffmpeg. The
    test's clip has a Dolby Vision RPU on every frame, which the transcoder
    writes there itself, and no color tags, as profile 5 has none:
    `tonemap_opencl` refuses such frames without the metadata, so the test
    passes only where it arrives. HDR10 and HDR10+ have a test of their
    own (`qsv_opencl_hdr10`), HDR10's curve on the same clip without its
    RPU, tagged HDR10, so that one failing leaves the other;
  - the video is profile 5, or profile 7 or 8 over an HDR10 base layer, in
    10-bit HEVC, made SDR with Quick Sync's encoder, hardware decoding on
    and libplacebo not asked for (`tonemap=libplacebo`). Not profile 7 made
    from its base layer alone or from its full enhancement layer
    ([Profile 7's full enhancement layer](#profile-7s-full-enhancement-layer)):
    the first is HDR10, and Quick Sync's;
  - or the video is HDR10 or HDR10+ in 10-bit HEVC, the rest as for Dolby
    Vision. HDR10 goes there from a job's start where the tone mapper is
    left to Bosh (`tonemap=auto`); a job already running on libplacebo
    stays there. HDR10+, whose scene metadata libplacebo reads, goes there
    only where libplacebo can't keep up (a 4K60 clip of it alone keeps
    libplacebo, at 2.3 times real time). Planned for libplacebo, Quick
    Sync decodes and scales HDR10 (FFmpeg's decoder HDR10+); on OpenCL,
    FFmpeg's decoder on Direct3D 11 brings the frames. HDR10 that says
    nothing of its brightness is tone mapped from 1000 cd/m², as
    libplacebo does it (`peak=10`). Not HLG: OpenCL's picture of it came
    out darker than libplacebo's (16 dB off on a film);
  - FFmpeg's own decoder works on the GPU, which brings the frames: where
    it failed, Quick Sync takes the base layer as before.

  The route, from `-hwaccel d3d11va -hwaccel_output_format d3d11`, with
  Quick Sync's device and OpenCL's made from Direct3D 11's:

  ```
  hwmap=derive_device=qsv,vpp_qsv=…:format=p010le:passthrough=0,hwmap=derive_device=opencl:mode=read,
  tonemap_opencl=<curve>:t=bt709:m=bt709:p=bt709:r=tv:format=nv12,
  hwmap=derive_device=qsv:mode=write:reverse=1,format=qsv
  ```

  - The curve is BT.2390's. Dolby Vision's and HDR10+'s, which come there
    from libplacebo, are on the brightest of the three colors
    (`tonemap=bt2390:tonemap_mode=max:desat=0`), the nearest to libplacebo's
    picture (Dolby Vision 32 to 33 dB from it, luma PSNR, against 29 to 30
    on ICtCp's intensity), so a job that moves changes little. HDR10's,
    which starts there, is on ICtCp's intensity with its knee at 2, the
    filter's highest
    (`tonemap=bt2390:tonemap_mode=itp:param=2.0:desat=0:apply_dovi=0`), any
    Dolby Vision metadata of a file that says nothing of it left unread, as
    libplacebo leaves it. On the one HDR10 title with its own SDR grade at
    hand (Sol Levante, its 60 seconds, every sixth frame) that came within
    26.2 dB (SSIM 0.950), where the brightest color came out darker than the
    grade (21.6 dB, mean luma 104 against 112), ICtCp at the filter's own
    knee of 1.0, which Jellyfin uses, brighter, with three times the grade's
    near-white pixels (25.0 dB, 6.4 % at luma 220 or more against 2.3 %),
    each step of the knee up nearer, and libplacebo within 24.3 (0.944).
    libplacebo stays the nearer in color (U and V 1.5 to 2 dB nearer) and
    in highlights, and the brightest color is the nearer to its picture
    elsewhere: on Jellyfin's 4K60 clip, without metadata, this curve is 12 %
    brighter than libplacebo (mean luma 103 against 93). On brighter
    masters the knee falls below the signal's floor, so the whole range is
    compressed; none was measured. A job that leaves OpenCL for libplacebo
    (OpenCL failing at a later process's start) comes out 7 to 10 % darker
    from then on (mean luma, the film and the 4K60 clip).
  - On an Iris Xe, 4K HDR10 made 1080p H.264 goes at 314 frames a second on
    a film (Sol Levante, where libplacebo's route makes 108) and at 373 on
    Jellyfin's 4K60 test clip without metadata (libplacebo 157), at 0.4 CPU
    seconds a hundred frames. The same in AV1 stays with libplacebo, as its
    start-up test tries HEVC alone.

  - `tonemap_opencl` applies Dolby Vision's reshaping (`apply_dovi`, its
    default) to profiles 5 and 8, and tone maps by the brightness the
    metadata gives each scene. Profile 7's reshaping needs its enhancement
    layer: its base layer is tone mapped by that brightness, as libplacebo
    does. On the smaller Intel GPUs (under 40 execution units, UHD Graphics
    750 and 770 aside) the filter trades precision for speed of its own
    accord: it reshapes profile 5 only, and tone maps by the title's peak.
  - It reads a scene's brightness from a process's second frame on, and
    tone maps the first by the title's peak: after a seek or a restart, one
    frame can come out darker than those after it (12 % on Jellyfin's test
    clips). Every other frame comes out the same whichever process makes
    it.
  - Frames come to memory once tone mapped (`hwdownload`, status `pipeline:
    hybrid`) for burned-in subtitles and for x264 standing in.
  - A process that fails there before its first segment hands its job back
    to libplacebo, and the playback counts against OpenCL at once; where
    libplacebo's process fails before its first segment too, it no longer
    does: an encoder, a decoder or a file that fails every way isn't
    OpenCL's doing, which matters where every HDR10 job starts there.
    Each such playback counts for half an hour after it failed (its
    renditions count once); while three do, none goes there. The
    playback's renditions started after that take libplacebo from their
    start, so their pictures match; one already running on OpenCL keeps
    it.
  - On an Iris Xe, a 4K60 profile 8.1 clip made 1080p goes at 330 to 350
    frames a second (5.5 to 5.9 times real time), a fifth of a core's work
    at real time, and a profile 5 one the same, where libplacebo makes 70
    to 76 at `fast` and 52 at `high`. Two at once go at 185 each, three at
    115 to 120 each on 1.4 cores in all. Without it, of those three the
    profile 8.1 ones go to Quick Sync at 90 to 98, their metadata unread,
    and profile 5 stays on libplacebo with the CPU decoding, at 72, on 6
    cores in all.
  - The picture, against libplacebo's of the same frames (Jellyfin's test
    clips, four frames of each, as the encoder gets them): the same hues,
    profile 5's too, which comes out green without its metadata; 4 to 6 %
    brighter and a little more saturated, with brighter highlights. Close,
    not the same: libplacebo keeps what it can keep ahead of.
  - **4K at 60 frames a second starts there.** libplacebo gets Dolby
    Vision's frames whole through memory, and makes that clip 1.16 to 1.26
    times real time at `fast` with nothing else on the computer: a segment
    takes nearly its length to make, and a seek, a second video or another
    program's work on the GPU have nothing to draw on (0.75 to 1.2 times
    then). So a job counts what its whole frames take
    ([libplacebo quality](#libplacebo-quality)), which puts 4K at 60 frames
    a second past what `fast` measures on an Iris Xe, and its first process
    on OpenCL. 4K at 24 or 30 stays with libplacebo, at `high` or
    `balanced`, 2.2 times real time: a film alone keeps libplacebo's
    picture.
- **Moving running jobs.** A running job moves to the quality and decoding
  the load calls for: at once when another job starts using the GPU
  (checked every 5 s), when a lesson calls for less GPU work (a cheaper
  quality, the CPU decoding, OpenCL or Quick Sync tone mapping), or back to
  GPU decoding when the CPU has no time to spare. It moves back to more GPU
  work only after its process has run 60 s and is 30 s of video ahead of
  the player. Each move restarts FFmpeg at the next segment.

#### VAAPI encoders

Before a VAAPI encoder (Intel and AMD graphics on Linux), the tone mapper's
device is made from VAAPI's, and frames are uploaded back to it:

```
-init_hw_device vaapi=va:<render node> -init_hw_device vulkan=vk@va
-filter_hw_device vk ... hwupload=derive_device=vaapi
```

(`opencl=ocl@va` for OpenCL, which only Intel's OpenCL supports.)

- At start each GPU tone mapper is tried this way into `h264_vaapi`
  (`vaapi_tonemappers`), and Vulkan decoding per codec
  (`vaapi_vulkan_decode`).
- Jobs with a VAAPI encoder use only the tone mappers that passed, and the
  CPU's. Where none is left, or Dolby Vision profile 5 would lose its
  colors (none left reshapes it), the job encodes with x264, with a
  warning.
- HDR kept in HEVC that libplacebo would convert is tone mapped instead when
  libplacebo's frames don't reach VAAPI's encoder.

### HDR kept

With `video.codec = hevc` and `video.dynamic_range` `hdr10` or `hlg`, HDR
video is encoded in HEVC Main 10 instead of being tone mapped.

- Each HEVC encoder is also test-encoded in 10 bits and marked `main10`.
- **Same range** (HDR10, HDR10+, Dolby Vision 7 and 8.1 as their HDR10 base
  layer for `hdr10`; HLG and Dolby Vision 8.4 for `hlg`): decoded, scaled to
  P010 (on the GPU where the CUDA pipeline handles the codec; with Quick
  Sync, see below) and encoded.
- **Other range** (HLG or Dolby Vision 8.4 to HDR10, PQ to HLG, Dolby Vision
  profile 5 to either): libplacebo with a 10-bit BT.2020 target.
- **Metadata**: HDR10 mastering display and content light levels are written
  as SEI with every frame, so every segment starts with them. Dolby Vision
  RPUs and HDR10+ are not kept: Dolby Vision comes out as its base layer, or
  converted when it has none.
- **Falls back to SDR**, with a warning, when H.264 is asked for, subtitles
  are drawn onto the video, there is no `main10` encoder, or a range change
  needs libplacebo and it is missing.
- When hardware sessions run out, an HDR job's software fallback is a
  `main10` x265.
- The master playlist names the output `hvc1.2.4.LLL.B0` with
  `VIDEO-RANGE=PQ` or `HLG`. The plan's `dynamic_range_out` says `hdr10`,
  `hlg` or `sdr` for transcodes.
- Quick Sync keeps HDR on the GPU where its start-up test passed in 10 bits
  too (`gpu_pipelines[].main10`, 10-bit HEVC and AV1): decoded by Quick
  Sync, scaled into P010 by `vpp_qsv`, encoded by `hevc_qsv` in Main 10,
  the HDR10 metadata going with the frames. Where it didn't, Quick Sync
  still decodes and scales it before the copy to memory
  ([Hardware decoding](#hardware-decoding)). Hardware encoders other than
  NVENC and Quick Sync stay off the zero-copy GPU paths for HDR.

### Frame grabs

`/v1/thumbnail` with `hdr` tone maps Dolby Vision profile 5 through
libplacebo, or the CPU where it is missing, and other HDR
[on the CPU](#on-the-cpu). If tone mapping fails (a Vulkan device
that went away, say), the frame is grabbed as it is.

### Subtitle burn-in

- **Picture subtitles** (PGS, VobSub, DVB, `.sup` files) are overlaid on the
  scaled, tone-mapped frame, their canvas fitted to its width, blended on the
  CPU. Quick Sync lays them on 8-bit SDR itself (`overlay_qsv`), where its
  start-up test passed (`qsv_overlay`): over the frame at the source's size,
  then scaled, without the frames leaving the GPU. On Windows its device is
  made from Direct3D 11's (`d3d11va=dx:,vendor_id=0x8086`, `qsv=qs@dx`): on
  the one FFmpeg makes itself, uploading the subtitles fails. On Linux it is
  made from VAAPI's, as for every Quick Sync job there
  ([Quick Sync on Linux](#quick-sync-on-linux)). A 1080p film took a sixth of
  the CPU it took blended in memory on Windows, a 720p one a quarter.
  The last subtitle picture is kept to the end (`eof_action=repeat`): with
  `pass`, Quick Sync drops the video's last frame. A canvas taller than the
  frame (a 16:9 one over a film cropped to 2.40:1) is cut to the frame's
  height, its bottom kept, as the CPU's overlay clips it: Quick Sync's
  takes no position above the frame.
- NVIDIA's GPU and the Mac's lay picture subtitles on frames they decoded
  as well, where their start-up tests passed (`cuda_overlay`,
  `vt_overlay`), after scaling and tone mapping, so the jobs that tone map
  on them ([On NVIDIA's GPU and the Mac's](#on-nvidias-gpu-and-the-macs))
  stay there. NVIDIA's overlay (`overlay_cuda`) takes the canvas fitted to
  the frame and uploaded as YUVA, centered at its bottom; the Mac's
  (`overlay_videotoolbox`) takes no position, so the canvas is padded to
  the whole frame first, transparent above it. Both keep the last picture
  to the end only where the video goes on (`eof_action=pass`). Where the
  GPU fails there, the job's next process blends them on the CPU.
- **Text subtitles** (SRT, ASS) are rendered by libass from an `.ass` file
  extracted into the job folder when the job is created, which the server
  waits a minute for.
  - An embedded track of a Matroska file is read through the file's Cues, as
    [for players](#subtitle-extraction), into a small `.mks` in `subtitles/`
    that FFmpeg converts and later jobs use. A read that outlasts the job's
    request goes on, for two minutes in all, and a job that asks again joins
    it.
  - After 12 seconds of that (3 for an address), FFmpeg reads the whole file
    beside it, and the first to be done counts: each block is a seek, which a
    cloud's drive or an address may take longer over than the file. A whole
    read that an error cuts short is used only where the Cues give nothing.
  - Where the Cues can't give it ([FFmpeg fallback](#ffmpeg-fallback)),
    FFmpeg reads the whole file at once. Where that takes more than the minute
    (a big file on a slow share), the job fails, and works when it is asked for
    again later.
  - FFmpeg's read goes on when its job is given up, into an `.ass` in
    `subtitles/`. A job that asks again joins it, and later ones use the file.
    With no job waiting, it is [background work](#background-work-and-playback)
    and ends early where:
    - another already goes on so for a file on its drive, or two do on others:
      a job that asks for the track again starts it from the beginning;
    - the file changed or is gone, or a job had the track through the Cues
      meanwhile (looked at when the job is given up, then every minute).
  - With or without a job, it ends when the transcoder stops, and after 20
    minutes or the time to read the file at 10 MB/s, whichever is longer (two
    hours for an address).
  - A read that came to the end of a file that is still the same is kept.
    One a read error cut short serves the jobs that wait for it alone, until the
    third is kept as far as it goes, [as for players](#ffmpeg-fallback). Reads
    are counted no sooner after one another than players' are. When the file is
    to be read again, a job has what is kept unless the Cues give the track
    within those 12 seconds (one, where the file is being read already), and both reads
    go on as for a job that was given up.
  - A failure isn't remembered: the next job starts another.
- NVIDIA's GPU and the Mac's lay text on frames they decoded, where their
  start-up tests passed (`cuda_subtitles`, `vt_subtitles`). On NVIDIA's,
  pley-ffmpeg's `subtitles_cuda` renders with libass and uploads only the
  few small regions it drew, and only when they change, which the GPU
  blends into each frame they are on; frames without text pass through
  untouched. On a Mac, pley-ffmpeg's `subtitles_videotoolbox` renders with
  libass too and blends the regions it drew into VideoToolbox's frames
  where they lie, in the memory the CPU and the GPU share, so nothing is
  uploaded: over SDR and over HDR its GPU tone maps. A minute of 1080p
  with text took 1.6 s of the CPU, against 2.3 s with the frames brought
  to memory and drawn on there, on an M4 Pro. The frames come from
  `scale_vt` into NV12 (`format=nv12`), or from the tone mapper; its text
  is placed at the source's size (`original_size`), as on the CPU.
- Text is drawn with the fonts attached to the file, read from a Matroska
  file's attachments while the track is extracted and kept in
  `subtitles/<file key>.fonts/` (256 MB at most per file). Subtitle files
  next to the video use the video's fonts too. Without them libass uses a
  system font.
  - A read that takes over 30 seconds, or fails because the file can't be
    read now, leaves this job without them, and the next one tries again.
  - A font on a damaged part of the disk is left out, with a warning in the
    log, and the others are used. It is tried again after an hour, or when the
    file changes, without a job waiting for it. To tell damage from a share
    that dropped, the transcoder looks at the rest of the file and reads the
    fonts once more. What it could read is in
    `subtitles/<file key>.some.fonts/`.

### Audio

**Copy**: `audio.mode = copy` copies AAC, MP3, AC-3 and E-AC-3. In fMP4
segments it can also copy FLAC, Opus and ALAC, keeping all their channels.
Anything else asked to be copied is converted, with a warning.

**Conversion** uses FFmpeg's own encoders:

| `codec` | Channels | Default bitrate (kbit/s) |
|---|---|---|
| `aac` (default) | stereo unless `channels` says more, up to 7.1 | 192 stereo, 64 per channel above |
| `eac3` (Dolby Digital Plus) | at most 5.1 | 192 stereo, 640 above |
| `ac3` (Dolby Digital) | at most 5.1 | 192 stereo, 640 above |

- `channels` never goes above the source's; `bitrate_kbps` overrides the
  default, within 64 to 640.
- Audio not at 44.1 or 48 kHz is resampled to 48 kHz; `sample_rate` asks a
  rate, which audio at another is resampled to.
- The job's audio plan reports the codec as `codec_out`. Which codec the server
  asks for per player: [playback.md](../specs/playback.md).
- **Lossless sources** are decoded only as far as needed: DTS-HD Master
  Audio to 5.1 or fewer from its lossy core (`-core_only`); TrueHD to stereo
  or 5.1 from the matching substream (`-downmix`).
- **Downmix to stereo**: 5.0, 5.1 and 7.1 use its own matrix
  (`DOWNMIX_51`, `DOWNMIX_71` in `plan.rs`) instead of `-ac 2`: FFmpeg's
  default (fronts whole, surrounds at -3 dB, LFE dropped) but the center at
  0 dB for dialogue, then a limiter at -2 dBFS. TrueHD decoded to stereo by
  its own decoder, and other layouts, use `-ac 2`.
- **Copied sound beside transcoded video**: a process that starts past 0
  drops audio packets before the seek point (`-copypriorss:a 0`), so the
  sound doesn't overlap the previous segment.

### Remux

H.264 and HEVC video is copied into HLS, with segments cut exactly on the
source's keyframes. The keyframe index comes from:

- **Matroska and WebM**: the Cues element, read at once, so remuxing works on
  the first play.
- **MP4, MOV and M4V**: the video track's sample tables and edit list, or the
  fragments' sample flags in fragmented files. Times match FFmpeg's packet
  timestamps. Files whose tables can't be trusted, or take more than 2 s to
  walk, fall back to a packet scan.
- **Other containers**: a packet scan in the background, one file at a time on
  each drive and two in all, after `POST /v1/keyframes` (the server sends it when an item page opens).
  Until the index exists, jobs transcode. A scan a read error cuts short (a
  share that drops, a bad sector) keeps no index: FFmpeg reads the packets, as
  its log tells of one (6.1 and later) and FFprobe says nothing. A file whose
  scan failed, or found no times, isn't scanned again for 10 minutes, though
  `POST /v1/keyframes` still answers `202`.

Formats are recognized by content, not by file name.

### Turned pictures

Phone video is often stored landscape with a display matrix that turns it.

- The probe reads the angle (`MediaStream.rotation`: 90, -90, 180), and a
  transcode is planned at the shown size (1920×1080 turned a quarter is
  1080×1920). It reads whether the matrix mirrors the picture too
  (`MediaStream.mirrored`, from the matrix's determinant), which the angle
  doesn't say.
- FFmpeg turns only frames in system memory (`-autorotate`), so turned video
  uses the CPU's filters (no zero-copy, Vulkan or GPU scaling), except on
  Rockchip, where RGA turns it ([Rockchip](#rockchip)).
- MPEG-TS can't say a picture is turned, so a remux asked for is transcoded
  instead, with a warning.

### Frames timed as they are decoded

Some MP4s (FFmpeg muxing a raw H.264 or HEVC stream) give each frame its
decode time as its display time, so players show frames out of order, and a
remux keeps the problem. The probe of an MP4 or MOV reads the times of its
first 128 packets; when a stream with B-frames shows every packet at its
decode time, its first 48 packets are decoded, and if more than one frame
comes out earlier than the one before, the stream is marked
`decode_order_times`. The server then transcodes its video.

### Dolby Vision in remuxes

A copied HEVC stream keeps its Dolby Vision RPUs (NAL type 62) in its
segments. MPEG-TS can't signal them, so `master.m3u8` does, as
`VideoRequest.dolby_vision` asks; an fMP4 job's init says the same
([below](#dolby-vision-in-fmp4)):

| `dolby_vision` | `master.m3u8` |
|---|---|
| `copy` (default) | the base layer's codec only (`hvc1.2.4.L153.B0`) |
| `signal` | Profile 5: `dvh1.05.LL` alone. Profile 8: the HEVC codec with `SUPPLEMENTAL-CODECS="dvh1.08.LL/db1p"` (8.1, `VIDEO-RANGE=PQ`), `/db4h` (8.4, `HLG`) or `/db2g` (8.2, `SDR`). Profile 7: `dvh1.07.LL`. |
| `to81` | profile 7 made 8.1 and named so (below); other profiles as `signal` |

`to81`: FFmpeg copies the stream, and the transcoder edits each finished
segment before it is ready.

- The enhancement layer's NAL units (type 63) are left out.
- Each RPU is rewritten as `dovi_tool`'s mode 2 does: no residual data (NLQ),
  no enhancement-layer resampling, one partition, the P8.1 color
  coefficients, and no-op mapping curves. Extension blocks and the rest are
  kept; the CRC is recomputed. The code is the transcoder's own
  (`src/dovi.rs`); nothing of FFmpeg's or `dovi_tool`'s is linked or run.
- An RPU that can't be read (or has a wrong CRC) is left out with a warning,
  and that frame plays as its base layer.
- Single-track profile 7 (as MakeMKV writes it) is supported. A disc's
  dual-PID streams carry the RPU in the enhancement-layer PID, which isn't
  copied.

`strip_hdr10plus` removes the HDR10+ messages (ITU-T T.35, country 0xB5,
provider 0x003C, application 4) from each segment's prefix SEI NAL units,
keeping the others; an SEI unit left empty goes. It is for Dolby Vision
decoders that show black or freeze with both (androidx/media#1895).

Segment editing re-packetizes the video PES: the first TS packet keeps its
adaptation field (PCR, random access), continuity counters run on, and other
PIDs' packets are untouched. A 2 s 4K segment takes milliseconds. The job's
video plan reports `dolby_vision` and `hdr10plus_stripped`.

#### Dolby Vision in fMP4

An fMP4 remux is edited as it is cut ([fMP4 segments](#fmp4-segments)), with
the same decisions for each NAL unit as MPEG-TS: each video sample's units
(each after its length, as `hvcC` says) are edited, the sample's size in its
`trun` follows, and the fragment is written anew with its data offsets and
`mdat` worked out again. A fragment that can't be rewritten is kept as it
is, with the warning `a segment's Dolby Vision metadata dropped`.

The init's video sample entry gets the Dolby Vision configuration record
(`DOVIDecoderConfigurationRecord`, version 1.0, right after `hvcC`) of the
stream as it comes out, at the level `master.m3u8` names, and the file type
the `dby1` brand. FFmpeg's own record, if any, is replaced, so every process
writes the same init:

| `dolby_vision` | Init |
|---|---|
| `copy` | no record and no `dby1`, as the base layer's codec `master.m3u8` names |
| `signal`, profile 8 | `hvc1` with `dvvC`: the source's profile, level and compatibility id, RPU and base layer |
| `signal`, profile 5 | `dvh1` (FFmpeg's `-tag:v dvh1`) with `dvcC`, compatibility id 0 |
| `signal`, profile 7 | `hvc1` with `dvcC`: profile 7 with its enhancement layer, as the source |
| `to81` | `hvc1` with `dvvC`: profile 8, compatibility id 1, RPU and base layer, no enhancement layer |

The sample entries are `hvc1` and `dvh1` rather than `hev1` and `dvhe`, as
Apple's players want them.

### HDR10+, profile 7's enhancement layer and Dolby Vision in the frames

The probe of a Dolby Vision or PQ stream, and of any 10-bit HEVC stream,
decodes its first frames' side data and records:

- Dolby Vision the file doesn't name. A stream is Dolby Vision when its
  container carries a Dolby Vision configuration record (`dvcC`/`dvvC` in
  MP4, a `BlockAdditionMapping` in Matroska, a descriptor in MPEG-TS), which
  some remuxes and older muxers leave out. FFmpeg reads the RPUs in the
  frames all the same, so a 10-bit HEVC stream whose frames carry Dolby
  Vision metadata becomes `dynamic_range: dolby_vision` with
  `MediaStream.dv_unnamed`. Its profile is the one the RPUs point to, as
  FFmpeg and `dovi_tool` guess it without a record (5, 7, 8, or 4). Its
  base layer's compatibility id is 6 for profile 7, none for 5, and
  otherwise what the transfer says (1 for PQ, 4 for HLG, 2 for SDR). Its
  level is absent, so playlists and inits name the one its size and frame
  rate need. A player given the file as it is decodes its base layer; a
  remux names it like any other Dolby Vision
  ([Dolby Vision in remuxes](#dolby-vision-in-remuxes)).
- `MediaStream.hdr10plus`; a PQ stream with HDR10+ becomes
  `dynamic_range: hdr10plus`, and Dolby Vision found in the frames keeps
  its base layer's HDR10+ (Dolby Vision + HDR10+).
- For profile 7, `MediaStream.dv_el`: `mel` (minimal) when the enhancement
  layer's residual is zero in every component, else `fel` (full).
- `MediaStream.hdr10_metadata`: whether the frames carry HDR10's static
  metadata, the mastering display's (SMPTE ST 2086). Quick Sync's scaler
  and VAAPI tone map by it ([Sharing the GPU](#sharing-the-gpu)).
- `MediaStream.hdr10_peak`: the brightness that metadata gives in cd/m², the
  content's (MaxCLL) where it is said, else the mastering display's.
  `tonemapx` is told it ([On the CPU](#on-the-cpu)).

These are absent when the frames can't be read, and for other streams. The
job's video plan repeats `dv_el` and `hdr10plus`. A job whose caller sent
media info that doesn't say `hdr10_metadata` has its first frames read
when it is made, where Quick Sync's tone mapping or OpenCL's HDR10 route
passed its start-up test, or where its plan tone maps with OpenCL or on
NVIDIA's GPU (which take 1000 cd/m² for HDR10 that says nothing of its
brightness), or where `tonemapx` is told `hdr10_peak`, on the CPU from the
start or taking over from the GPU; a conversion that tone maps there has
them read too.

The probe of every video reads the same first frames' side data for closed
captions (CEA-608/708, "ATSC A53 Part 4 Closed Captions") and records
`MediaStream.closed_captions`, which master playlists turn into
`CLOSED-CAPTIONS=NONE` when it is false. An ffprobe before 7.1 says it in
the stream itself, and then the frames aren't read for it. It is absent
when the frames can't be read.

### Subtitle extraction

Text tracks (SubRip, ASS/SSA, plain text and WebVTT) become WebVTT, cached
per file version.

**Matroska, through the Cues.** The Cues list every subtitle block with its
place in its cluster (mkvmerge and FFmpeg write them so), so the track is read
block by block: one disk seek per subtitle instead of reading the whole file.

- Sixteen reads at once. A file's tracks are read side by side (half of
  `--probe-concurrency` for each drive, 4 by default:
  [Drives that don't answer](#drives-that-dont-answer)).
- A track's extraction runs on its own: requests wait for it (a `partial` one
  a few seconds at most), and it goes on to the cache when they stop waiting.
- Bounded: at most 64 MiB kept, no block over 1 MiB or inflating past 10 MB,
  at most 10,000 ASS styles, a minute in all.
- The output is byte for byte what FFmpeg's `-c:s webvtt` makes of the same
  track, but for what an ASS script draws and its notes: from a `\p1` (or a scale
  above it) to a `\p0`, the text is a shape's coordinates, and braces with no code
  (`{TL: a pun}`) hold a note. Both are left out, and so is an event that says
  nothing beside them. As in libass, what a tag has before its first
  backslash (`{=0\p1}`) is passed over, and a brace that is written out (`\{`) or
  never closed is text. And where a subtitle goes, which FFmpeg drops, is its
  cue's settings ([Where a cue goes](#where-a-cue-goes)). An ignored test checks
  it against FFmpeg on real files whose scripts draw nothing, have no notes and
  put nothing anywhere:

  ```
  BOSH_TEST_MKV=<file> cargo test -p bosh-transcoder cues_match_ffmpeg -- --ignored --nocapture
  ```

#### FFmpeg fallback

FFmpeg extracts the tracks instead when the file isn't Matroska, or its Cues
and tracks can't be read safely as above: encrypted or bzip2/LZO-compressed
tracks, laced blocks, a track's own timestamp scale, cues out of order or
pointing at the wrong block, mkvmerge's `S_TEXT/WEBVTT`, and the other cases
`src/matroska.rs` checks. What the next request for such a track does depends on
why its Cues couldn't give it:

- They can't: FFmpeg reads it straight away, until the transcoder restarts.
- The read ran out of time, on a busy disk most often: the same for 10 minutes,
  then the Cues are tried again.
- The file couldn't be read (its share dropped, a bad sector), or a picture
  track's read failed past the blocks around the player: the Cues are tried
  again once a failed pass is forgotten.

FFmpeg's passes:

- Every text track comes out in one pass over the file, with a time limit of
  20 minutes or the time to read the file at 10 MB/s, whichever is longer. A
  `partial` request gets the cues found so far.
- Two such passes that someone waits for run at once on each drive, and one
  other. Quick FFmpeg runs (thumbnails, cover art, subtitle files) never wait
  for them.
- When a pass fails, one more reads the asked track alone, unless it ran out
  of time. A track whose pass failed answers with that error for 30 minutes.
- An ASS track comes out as a script, whose tags say what is drawn, and the
  transcoder makes the WebVTT of it. A script's times are in hundredths of a
  second, and end at 10 hours: FFmpeg makes the WebVTT itself for a longer film
  (or subtitle file), or one whose length isn't known, shapes and notes included.
- Where a read error cuts a pass short, FFmpeg exits as if all were well, and only
  its log says so (FFmpeg 6.1 and later). A log that can't be read to its end counts as
  saying so. A file that ends early, or that is damaged but can be read, has other
  lines in its log: its tracks are kept as whole the first time.
  - Players are served what the pass read for want of better, and the file is read
    again for the next request a minute later. Once two passes in a row are cut short,
    as a damaged spot does each time, the next is half an hour after the last at the
    soonest, and players are told not to ask on for the rest. Players have the most
    that any of them read. The pass's other tracks count as cut short too, but one
    whose Cues weren't tried is still read through them first.
  - The third time, the track is kept as far as it goes, with a warning in the log, in
    `subtitles/` (`.cut` at the end of its name). The
    file isn't read for it again at every play, nor after a restart. The tries before
    that are forgotten when the transcoder restarts.
  - It is read for again, once, when the track is asked for a week after the last read.
    Players have what is kept meanwhile. What that read gives is kept where there is
    more of it, for another week if it was cut short too. So it is where that read ran
    out of time or failed. Where the file couldn't be read at all, it is read again half
    an hour later.
  - It is read for sooner once FFmpeg has read the file to its end for another of its
    subtitle tracks. A file that changed has nothing kept.
  - After a restart, its Cues are tried once more.
  - A text track asked for without `partial` (a download's) is never said to be whole
    (`X-Bosh-Complete: 0`), and has the file read again half an hour after the last read.

#### Where a cue goes

A cue has WebVTT settings where its subtitle says where on the picture it goes:
`line:0` at the top, `line:50%,center` in the middle, `align:left` or
`align:right` at a side, and none at the bottom's middle, where cues go by
themselves.

- **ASS and SSA**: the event's first `\an` or `\a`, else its style's
  `Alignment` (the `Default` style's for a style there isn't). Two get no settings:
  - an event put at a point (`\pos`, `\move`), which was drawn for that place in
    the script's own size: in a person's own, such signs would cover each other
    and the picture
  - one of a film that FFmpeg reads whole and that is 10 hours or longer, or of
    unknown length, as FFmpeg can't write its times in a script
- **SubRip**: `{\an8}` and its like, alone in their braces, in a subtitle file,
  and in Matroska read through the Cues. With other codes beside it
  (`{\an8\i1}`), FFmpeg's SubRip decoder leaves it out. Where FFmpeg reads the whole film instead, they are left out:
  it drops them.
- **WebVTT**: a subtitle file in UTF-8 is served as it is, its settings with it.
  A track inside a film loses them, through the Cues as by FFmpeg.

#### Subtitle files

- Charset detected from the first megabyte: UTF-8, UTF-16 with BOM, or
  Windows-1252 as a fallback.
- A SubRip file that says where a line goes is converted through an ASS script, as
  FFmpeg's WebVTT leaves that out: its cues' times are to 10 ms.
- A file over 64 MB is refused (`400`) before it is read.
- One whose read is cut short is served as far as it was read, and read again for the
  next request. The third time it is kept as far as it goes, for a week,
  [as a track is](#ffmpeg-fallback). Reads soon after one another count as one. The
  first request after that week has what is kept, and the file is read again beside it.

## Audio fingerprints

`POST /v1/fingerprint` returns `Fingerprint {start_ms, item_seconds, data}`:
raw Chromaprint values of part of the audio. The server compares
episodes' fingerprints to find shared intros and credits.

| Request field | Meaning |
|---|---|
| `path` | the file |
| `stream_index?` | audio stream (default: the first) |
| `start_ms` | where to start, from the beginning of the file |
| `duration_ms` | how much to analyze; the end of the file may stop it earlier |

- Runs FFmpeg's `chromaprint` muxer (`-f chromaprint -fp_format raw`) on the
  audio downmixed to mono 11025 Hz. Each value covers 1365 samples (0.124 s,
  `item_seconds`).
- Two requests run at a time, one for files on each drive, at below-normal
  priority, paused while a playback starts, a transcode runs or a player's
  subtitles are read ([Background work and playback](#background-work-and-playback)).
- A part that can't be read to its end (a share drops, a bad sector) answers
  `unread`, to be asked for again later, though FFmpeg exits as if what it
  has read were all of it: its log tells, as for [seek previews](#media). So
  does a file FFmpeg fails on that can't be read. A damaged one answers
  `ffmpeg_failed`.

### Key frames

`POST /v1/frames` takes `{path, start_ms, duration_ms, subtitles?}` and
returns `Frames {frames: [{ms, black, ylow, yhigh, ymax, sat}], cues?}`. The
server looks in them for credits: text on black, and whether anyone speaks
after them.

- Decodes only the key frames of the first video stream, shrunk to 320 pixels
  wide in 8 bits (HDR too).
- `black` is the percentage of pixels at most 32; `ylow` and `yhigh` the luma
  of the darkest and brightest tenth; `ymax` the brightest; `sat` the average
  saturation. Luma is 8-bit studio range (black is 16).
- `subtitles` `{stream, text}` names an embedded subtitle stream to read over
  the same part of the file. `cues` are `[{start_ms, end_ms, text}]`: a text
  track's lines, read after seeking with the file's own times (`-copyts`),
  or a picture track's display times, from its packets copied in the same
  pass as the key frames (`framecrc`): the largest packet at a time over
  200 bytes holds a picture, a smaller one clears it; no text. Each cue's
  text is cut at 200 characters. Subtitles FFmpeg fails on or
  meets a read error in, or with more than 4,000 cues there, leave `cues` out:
  a shortened list would lose the last cues.
- Shares the fingerprints' limit and priority, and answers a file that can't
  be read as they do. One whose text track alone meets a read error answers
  `unread` only if the file can't be read now.

## Reading ahead

`POST /v1/prefetch` `{path, start_ms?}` reads the parts of a file a playback
is about to read, so they come from the share's or this computer's cache when
it starts. The server asks for it when an item's page opens, or a card's Play
button has the pointer or the focus, at most every two minutes per file.

It reads, in this order, each byte once:

| `part` | What |
|---|---|
| `head` | the first 4 MB |
| `index` | the Matroska Cues or the MP4 `moov`, wherever it is, 64 MB at most |
| `start` | for `start_ms > 0`: from the keyframe at or before the 4 s segment holding `start_ms` to the first keyframe 4 s past it, 2 to 40 MB |

- Reads go in 2 MB pieces, four at a time. The keyframe index read here is
  kept for remuxing; files with none get their head only.
- One file at a time on each drive and two in all, one request per file (another
  answers `skipped`), ten seconds at most, and three more for reads under
  way to end.
- None starts within 5 s of a job creation or while a playback starts
  (`skipped`). A playback that begins meanwhile, or the request going away,
  stops it (`stopped`).

The answer is `Prefetched {ranges: [{part, start, end}], bytes, elapsed_ms,
skipped?, stopped}` (`end` exclusive).

## Background work and playback

Seek previews, fingerprints and key frames, keyframe scans and a library
scan's probes read from the same disks and shares as playbacks. While a
playback starts, none of them starts (probes wait), and FFmpeg and FFprobe
runs under way are suspended, then resumed (on Windows and Linux; elsewhere
they only wait to start). A paused run's time limit counts only the time it
ran. Seek previews read through a file's Cues wait between reads, on every
system.

A playback is starting:

- while a job is being created (probe, keyframe index, FFmpeg's start);
- while one of its FFmpeg processes (at Play, a seek, a restart) hasn't
  written its first 3 segments, 20 s at most;
- for `ms` after `POST /v1/hold`, which Pley's server sent (10 s) for a
  direct play.

While any transcode slot is in use (a job's FFmpeg, even paused far ahead, or
a conversion), the same runs also wait and pause, until 5 s after the last one
ends. So they do while subtitles a player waits for are read through a file's
Cues (a text track, or a picture track's pictures: those around where the
player is, those at a seek, or the rest of the track), until 2 s after the
last read ends, and 90 s at most from the start of each: on a share's disks
each block is a seek, and a seek preview's FFmpeg reading a remux beside them
makes every one of them wait, while the rest of a big file's track can take
minutes, which the runs needn't wait out. Probes and reading ahead wait for
playback starts only.

FFmpeg reading a whole file for a text track to burn in
([Subtitle burn-in](#subtitle-burn-in)) holds the others the same way while a
job waits for it, 90 s at most. Once no job does, it is suspended as they are
(on Windows and Linux; elsewhere it reads on), and goes on at once when a job
asks again.

Background runs and conversions start at below-normal process priority
(`nice` 10 on Linux), a job's FFmpeg at normal priority. `/v1/status` counts
the runs paused now (`background_paused`).

## Metrics

`GET /v1/status` returns the counters below, running and hardware processes
against their limits, `background_paused`, `trickplay_running` (seek-preview
sets being made, paused ones included), the work folder's disk use,
`memory_bytes` (segments in memory), `load` (below), every live channel's
`LiveStatus`, and every job's `JobStatus`: state (`starting`, `running`,
`idle`, `finished`, `failed`), video and audio plans (input → output,
encoder, decoder, tone mapper), FFmpeg progress (fps, speed, bitrate,
position, dropped and duplicated frames), restarts, bytes served,
`warnings`, `last_error`, `rendition`, `variants`, `in_memory` and
`memory_bytes`.

`load` is what the transcoder's computer has to spare, for a client to
weigh before it sends more background work. It is looked at every 5 s, and
a field it can't measure is left out:

- `cores`: the processors it may run on, or its control group's CPU limit
  (a container's `--cpus`) where that is lower.
- `busy?`: the share of those cores' time that went to any work lately
  (about 10 s), 0 to 1. Missing until it has looked twice, and on macOS.
- `foreign?`: the cores other programs' work took meanwhile, not the
  transcoder's nor its FFmpeg's. Missing with `busy`, and where it can't
  tell its own processes' time.
- `memory_available?`: the memory it can still take without swapping, in
  bytes: what the computer has available, or what its control group's
  memory limit (a container's `--memory`) leaves, the page cache it can drop
  not counted, whichever is less. Missing on macOS.

`GET /metrics` exposes the same for Prometheus, each name prefixed with
`bosh_transcoder_`:

- **Counters**: `jobs_created_total`, `jobs_failed_total`,
  `processes_started_total`, `process_failures_total`,
  `segments_produced_total`, `segments_served_total`, `bytes_served_total`,
  `probes_total`, `probe_failures_total`, `probe_milliseconds_total`,
  `thumbnails_total`, `subtitle_extractions_total`, `keyframe_scans_total`.
- **Gauges**: `uptime_seconds`, `running_processes`, `hardware_processes` (of
  those, on a hardware encoder), `max_jobs`, `jobs`, `work_dir_bytes`
  (measured at start-up and again as it is asked for, at most every 5 s;
  `/metrics` waits up to 2 s for a size it starts measuring, `/v1/status`
  answers with the one before),
  `background_paused`, `trickplay_running`, and per job `job_speed{job}`
  (real-time multiplier), `job_fps{job}` and `jobs_by_state{state}`.

The server can show these next to the processor and memory use it samples.
A managed transcoder and its FFmpeg processes count there as the server's;
an external one doesn't.

## Benchmark

`scripts/bench-transcoder.py` (Python 3.9 or later, no modules to install)
runs the transcoder as built, over its API, on local files. Per job it
reports the wait for the first (or sought) segment, speed, processor time and
use, peak memory and bytes made.

- `--make-clips DIR --source <4K HDR file>` cuts the clips it needs from a
  film: 1080p H.264 with AAC, TrueHD and DTS copies, ten-minute loops, a
  minute of PGS subtitles, an SRT.
- `--variants`: `gpu` (what the computer has), `sw` (no GPU), `sw4` and `sw2`
  (no GPU, four or two processors).
- `--bin name=path` (repeated) compares builds, in alternating order.
- `--mem-mb` sets a memory limit (Windows); `--session` sets the seconds of
  the real-time playback cases.

Cases: 4K HDR10 to 1080p SDR, 1080p to 720p, TrueHD to AAC and DTS to AC-3
(video copied), a remux, a seek, subtitles burned into 1080p and 4K HDR, and
throttled real-time playbacks (`session-*`) that check whether the player
waited.

```
python scripts/bench-transcoder.py --make-clips bench --source 4k-hdr10.mkv
python scripts/bench-transcoder.py --media bench --hdr 4k-hdr10.mkv \
    --bin before=old/bosh-transcoder.exe --bin after=target/release/bosh-transcoder.exe \
    --variants gpu,sw,sw4 --repeat 3 --out results.jsonl
```

## License

`bosh-transcoder --license` prints:

```
bosh-transcoder  Copyright (c) 2026 the Bosh authors and the Pley authors
This program comes with ABSOLUTELY NO WARRANTY. It is free software: you can
redistribute it and/or modify it under the terms of the GNU Affero General
Public License, version 3. See the LICENSE file.
Source: https://github.com/sibartlett/bosh
```

FFmpeg is run as a separate program, never linked, and has its own license
([LICENSING.md](../LICENSING.md)).
