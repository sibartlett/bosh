# Playback

Status: **draft**. Expect changes. Built so far, in `crates/playback`:
speaking to the transcoder with its token, the managed transcoder (started
beside the server on a loopback address, restarted when it stops, stopped
with the server), and probing scanned files with it
([scanning.md](scanning.md#reading-a-file)), with the transcoder reporting
its prober's version. Playing: device profiles sent with each play
request, the decision (`direct`, `remux`, `audio`, `transcode`),
choosing a copy and its audio track, sessions with the profile's streams
and the server's conversions as limits, direct play with ranges through
the copy's source and HLS through the transcoder at keyed addresses,
reports, and progress and watched state written to the catalog; the web
client plays a work, and is a player other devices of the account control
through the remote socket ([api.md](api.md#remote-control)): a remote's
Play makes the player ask to play with its own session, so progress is
kept by its reports as for any play, never by a second path. Quality: the menu, the qualities a copy offers, the
Original converted at the server's own quality, the fixed qualities, the
choice kept per profile and device, and several sizes for a converted
stream where the player moves between them. Automatic, on the server: the
reports' measurements, stepping down, up and settling by Pley's numbers,
leaving the network to the player in several sizes but for long stalls
and dropped frames, `keep_previous` with the web client moving over on
the old stream's last picture, and the network's memory of a step's
bitrate. Stream keys are random and held with the session in memory,
rather than signed with `secret.key`: they end with it all the same; the
network's memory is kept in memory too, under a key made at start, so a
restart forgets it. Subtitles: a file's embedded tracks, and the subtitle
files beside it as tracks numbered by their paths' hash from 1000 (so a
file keeps its number when others come), chosen in a play
request or left to the profile's choice for the show or movie (kept by
the track's language, title and flags, not its index), else to the
profile's subtitle setting, else to the file's forced and default flags; text sent beside the stream as WebVTT
through the transcoder at the session's keyed address
(`subtitles.vtt`), in the file where a player shows the format itself
and plays it as it is, else drawn in; pictures drawn into the video,
which makes the session a transcode; a subtitle file is read out or drawn
in from its own path, never taken as in the file; the web player's
Subtitles menu. The administrator's settings (Settings → Playback): the
two conversion limits over the hardware's defaults, video conversion off
(a play that would convert video answers `limit_reached` with
`no_video_conversion` and nothing to stop, and no lower quality is
offered), picture subtitles left out rather than drawn in, and the
space for converted downloads ([Converted downloads](#converted-downloads)). Copies
of several parts: one timeline, each part decided alike and the copy played by the most any part converts; streamed as one
playlist joining a transcoder job per part (the later ones made deferred),
or played as it is, file after file, by players that play a list (the web
client); subtitles beside the stream joined in that timeline; progress and
the resume point in it. Episodes, played through the same paths, with
Next up and Continue Watching kept by the catalog. The [queue](#the-queue),
with autoplay and Still watching?, for the web client's players, casts
and Jellyfin's apps. History of plays, and stopping a session with a
message, for Activity ([web.md](web.md#activity)). Subtitles for
Jellyfin's apps, by their device profiles' subtitle profiles
([jellyfin.md](jellyfin.md#playing)). Seek previews, made in the
background, in the play answer and by `previews_ready`; intro and
credits markers from named chapters and from Plex, and the copy's
chapters, in the play answer, with Skip intro, and watched and Up next
at the credits ([Progress and markers](#progress-and-markers)).
[Downloads](#downloads) include original files through the Jellyfin-compatible API
and converted copies for offline playback. [Moonfin](jellyfin.md#smaller-copies-in-moonfin)
receives a copy as it converts. The web client collects verified chunks during conversion or the finished file later.
The server keeps each account's [saved device groups](#saved-device-groups)
and coordinates [synchronized playback](#synchronized-playback) for players that opt in.
Players in one session can share a [video conversion](#shared-video-conversions).

Not yet: stored device profiles and failing
decoders, the edition last chosen, a language order for subtitles,
picture subtitles fetched
beside the stream, ASS styling, subtitle timing, subtitle files in a
`Subs` folder or named by language's name (`English.srt`), added subtitles and providers,
cutting a part's start and end (a part plays whole), copies of several
parts for Jellyfin's apps that send no profile,
markers from audio fingerprints or set by the owner, chapter pictures,
seek previews for copies of several parts, the speed test (so Automatic starts at the Original on a
network it doesn't know, away or not), changing a stream's bitrate for
players that go black between streams (Automatic takes no steps on them
yet), a profile's highest quality away from home and a server that converts no video
(`original_only` is always false), Automatic's size kept to the screen by
the server (the web client's hls.js keeps it to the player), synchronized
playback in native apps, music, copies on other servers and at
addresses, the read proxy (no backend needs it yet: `local` gives the
transcoder paths), and a transcoder on another computer.
Meets PLAY-1 to PLAY-5 and PLAY-7 to PLAY-9 in the [overview](overview.md#playback-play);
PLAY-6 (music) is in [Music](#music). Starts from Pley's playback (its
`docs/QUALITY.md`, the Playback part of its API doc, and its transcoder,
which is brought over with the additions [The transcoder](#the-transcoder)
lists), keeping its numbers where they have proved right.

How the server plays a work on a device: which copy, played how, at what
quality, with which tracks, and how a session runs. The **server** decides
all of it, from what the device says it plays, so the web client, casting,
the Jellyfin-compatible API and native apps later play by the same rules,
and a client only plays what it's told.

Contents: [Terms](#terms) · [Device profiles](#device-profiles) ·
[Asking to play](#asking-to-play) · [Choosing a copy](#choosing-a-copy) ·
[How a copy plays](#how-a-copy-plays) · [Tracks](#tracks) ·
[HDR and Dolby Vision](#hdr-and-dolby-vision) · [Quality](#quality) ·
[Automatic](#automatic) · [Several sizes](#several-sizes) ·
[Sessions](#sessions) · [Streams](#streams) ·
[Reading ahead](#reading-ahead) · [The transcoder](#the-transcoder) ·
[Copies on other servers](#copies-on-other-servers) ·
[Copies at an address](#copies-at-an-address) ·
[Progress and markers](#progress-and-markers) · [The queue](#the-queue) ·
[Synchronized playback](#synchronized-playback) · [Downloads](#downloads) ·
[Music](#music) ·
[Live TV](#live-tv) · [Errors](#errors) · [Limits](#limits) ·
[Security](#security) · [Open questions](#open-questions)

## Terms

| Term | Meaning |
|---|---|
| Device profile | What a device plays: containers, codecs and their limits, HDR, audio outputs, subtitles, stream formats, its screen |
| Decision | The server's answer to a play request: the copy, the method, the tracks, the quality, the addresses, and the reasons |
| Method | `direct` (the file as it is), `remux` (video and audio copied into a stream), `audio` (video copied, audio converted), `transcode` (video converted) |
| Quality | A ceiling on bitrate and lines: Original, Automatic, or one of the fixed qualities ([Quality](#quality)) |
| Playback session | One device playing one copy for one profile, from the decision to the end; "session" alone on this page means this, not a sign-in |
| Stream | What a session sends: the file, or an HLS stream the transcoder makes |
| Grant | A source server's short-lived permission to read or stream one of its files ([federation.md](federation.md#playback)) |

## Device profiles

A device profile says what a device plays. It is the only input about the
device; the server never guesses from a user agent what it can decode.

```ts
interface DeviceProfile {
  containers: string[];                 // "mp4", "mkv", "webm", "mpegts", "mp3", "flac"…
  video: {                              // every decoder; a stream plays when one entry takes it
    codec: string;                      // ffprobe's names: "h264", "hevc", "vp9", "av1"
    profiles?: string[];                // "Main", "Main 10", "High"…
    max_width?: number; max_height?: number; max_fps?: number;
    max_bit_depth?: number; max_level?: number; max_bitrate?: number;
    hardware?: boolean;
  }[];
  hdr: ("hdr10" | "hdr10plus" | "hlg" | "dolby_vision")[]; // what the screen shows
  dolby_vision_profiles?: { profile: number; max_level?: number }[];
  audio_decode: string[];               // decoded on the device
  audio_passthrough: string[];          // sent as they are to a receiver: "ac3", "eac3", "truehd", "dts"
  audio_decode_channels: Record<string, number>; // the most it decodes of a codec, where fewer than others: { aac: 2 }
  audio_channels: number;               // the most the output takes: 2, 6, 8
  subtitles: string[];                  // shown by the player itself: "webvtt", "subrip", "ass", "hdmv_pgs_subtitle"
  picture_subtitles_beside: boolean;    // shows picture subtitles fetched beside an HLS stream
  audio_track_switching: boolean;       // switches a file's audio tracks itself
  hls: { segments: ("ts" | "fmp4")[]; variants: boolean; audio?: string[]; fmp4_audio?: string[] } | null; // null: plays no HLS; audio: the codecs its streams take, copied or converted, first choice first; empty: every one it decodes;
                                        // fmp4_audio: those its fMP4 streams take, where fewer; empty: as audio
  seamless_switch: boolean;             // moves to a new stream on the old one's last picture
  part_lists: boolean;                  // plays a list of files one after the other, as one (Streams)
  screen?: { width: number; height: number; refresh_rates?: number[] };
  form?: "phone" | "tablet" | "tv" | "desktop" | "speaker";
}
```

Where profiles come from:

| Player | Profile |
|---|---|
| The web client | Built in the browser from `MediaCapabilities.decodingInfo` and `MediaSource.isTypeSupported`, checked against a list of what each browser claims but fails to play (kept with the web client, with a test per entry) |
| A Cast or AirPlay device | Its model's row in the `cast` crate ([casting.md](casting.md#what-each-device-plays)) |
| A Jellyfin app | Its `DeviceProfile`, translated ([jellyfin.md](jellyfin.md#playing)) |
| A native app, later | Its platform's decoders, as Pley's Android and Apple apps report them |

- The web player sends its profile with each play request. Storing a profile
  once per device through `PUT /api/v1/devices/{id}/profile` for reuse by
  casting and remote control is planned.
- A profile is bounded (64 entries per list, known names only; unknown
  names are dropped, not refused) and kept as sent, so the decision can be
  explained later. `hls.audio` with unknown names alone is taken as AAC,
  and so is `hls.fmp4_audio`.
- **MP3 in fMP4**: Chrome, Firefox and Safari take MP3 in MPEG-TS, where
  H.264 is copied, but not in fMP4, where HEVC, VP9 and AV1 are. The web
  client asks by the codec name the stream's playlist gives it
  (`mp4a.40.34`), and leaves MP3 out of `hls.fmp4_audio` where the answer
  is no, so it's converted to AAC there and still copied into MPEG-TS. A
  client that sends no `fmp4_audio` gets it copied into both.
- **A decoder's size** (`max_width`, `max_height`) holds either way
  round: a video fits when its long side is within the limits' long one
  and its short side within their short one, upright or stored sideways.
  So a decoder that declares 1920×1080 takes a phone's 1080×1920 portrait
  video as it is, and a conversion for it is kept to 1080×1920. A limit
  declared alone is that side's, against the picture as it's stored. A
  decoder that declares a size but fails on it turned is left to failing
  decoders (next), which aren't built yet: until then it fails each time.
- **When a device fails** what its profile claimed (a decoder error at
  start, a stream it refuses), the player reports it and the server marks
  that codec, profile or format as failing on that device, for that
  device's sessions, until the server restarts or the profile changes.
  The next decision avoids it.
- **Until that's built, the web client avoids it itself**, for the title
  playing: a codec its browser refused, as it is, copied or converted, is
  left out of the profile it asks with again. So surround sound a browser
  refuses goes from E-AC-3 to AC-3 to AAC, and HEVC to H.264. AAC and
  H.264 are never left out. Where the browser doesn't say which track it
  refused, the audio is left out first, codec by codec, then the video,
  and the audio left out on that guess comes back. Of several parts, the
  codec is looked up in the part it was in: of files played one after the
  other, the one playing; of parts joined into one stream, the furthest
  the browser had read, then back to the one playing, as it refuses a
  part's codec while the part before still plays. What the one playing
  sends too comes last: it plays there. A stream asked for
  because a codec was left out doesn't count towards the failures it gives
  up after. There are only so many codecs, so this ends in a stream that
  plays or in "The stream keeps failing".

## Asking to play

`POST /api/v1/play`:

```ts
{
  work: Id;                       // or channel: Id (Live TV, live.md)
  copy?: Id;                      // left out: the server chooses (Choosing a copy)
  device: Id;                     // the player's device id
  sync_ticket?: Id;               // private ticket from this player's synchronized plan
  profile: DeviceProfile;         // optional once a device's profile is stored (planned)
  start_ms?: number;              // left out: the resume point, or an entry's own rule (The queue)
  quality?: "original" | "auto" | QualityId; // left out: the profile's saved choice for this device
  audio?: TrackId | null;         // left out: the server chooses (Tracks)
  subtitles?: TrackId | null;     // left out: the profile's choice; null: none
  method?: "direct" | "stream";   // a player overriding the decision: "direct" for a browser that plays
                                  // more than it reports, "stream" for a player whose direct play failed
  replaces?: Id;                  // the session this one takes over from (a step, a track change, the next episode)
  keep_previous?: boolean;        // the replaced session plays on until the player moves over
  entry?: Id;                     // the queue's entry it plays (The queue)
  from?: { kind: "show" | "playlist" | "collection"; id: Id; at?: number }; // what it was started from: the queue's source;
                                  // `at`, the title's place in a playlist or collection (from 0), so one in it twice carries on from this one;
                                  // left out, an episode is played from its show
  autoplayed?: boolean;           // played on its own, by autoplay: counted for Still watching?
  queue_from?: Id;                // the session whose queue it takes, on a move to another player
}
```

The answer is the **decision**:

```ts
{
  session: Id;
  copy: Id; parts: Part[];        // what plays, in one timeline: { url?, start_ms, duration_ms, output?, source? };
                                  // url only for a part played as it is, output for one joined (Streams), source for one of several
  method: "direct" | "remux" | "audio" | "transcode";
  url: string;                    // keyed (Streams)
  fallback_url?: string;          // the home server's relay, for a copy elsewhere or at an address
  seekable: boolean;              // false for an address without ranges (Copies at an address)
  start_ms: number;
  quality: { chosen: "original" | "auto" | QualityId; playing: QualityId | "original";
             offered: { id: QualityId; kbps: number; lines: number | null }[]; // named by the copy's lines
             server_choice: QualityId | "original" };
  audio: TrackId | null;
  subtitles: { track: TrackId; delivery: "embedded" | "beside" | "burned"; url?: string } | null;
  subtitle_tracks: { id: TrackId; codec: string; language?: string; title?: string; forced: boolean;
                     default: boolean; hearing_impaired: boolean; commentary: boolean;
                     picture: boolean; external: boolean }[];   // for a menu; external: a file beside the video
  adaptive: boolean;              // the stream comes in several sizes
  original_only: boolean;         // the server converts no video (Quality)
  markers: Marker[];              // { kind: "intro" | "credits"; start_ms; end_ms }, in the timeline of parts
  chapters: Chapter[];            // { start_ms; name }, name "" where the file names none
  previews: { width: number; height: number; interval_ms: number; columns: number; rows: number;
              count: number; sheets: string[] } | null;   // seek previews, once made
  reasons: Reason[];              // why it plays this way, as keys the client translates
  queue_kept?: number;            // it picked up the device's queue from earlier: how many are in Up next
}
```

- The decision is made in one place, `playback::decide`, a pure function of
  the copy's probe, the device profile, the quality, the person's track
  choices, the server's settings and the network's memory. It is tested on
  its own, with a table of files and devices taken from Pley's tests and
  the devices in [Apps tested](jellyfin.md#apps-tested).
- `reasons` say what changed from the file: "The device doesn't play HEVC
  10-bit", "The subtitles are pictures and are drawn into the video",
  "Lowered for your connection". The web client shows them in the player's
  details; the Quality menu never does. A client says something general for
  a key it doesn't know, never the key.

## Choosing a copy

A work with several copies plays the first of them, in this order:

1. The **copy asked for**, or the edition the person last chose for this
   work (kept by the catalog; to come).
2. **Reachable**: in a location that is online, on a source that answers.
3. **Plays without converting video** on this device, at the quality
   chosen.
4. **Nearest**: on this computer, then the local network, then a source
   server or other remote backend, by its cost class
   ([sources.md](sources.md#costs-and-limits)), then a copy at an address
   ([Copies at an address](#copies-at-an-address)).
5. **Best for the device**: the highest resolution and dynamic range the
   device shows, not more (a 4K copy for a 4K TV, the 1080p copy for a
   phone when both exist); then the bitrate that fits the network's
   memory; then the most audio channels the device takes. A copy's
   resolution is known only by both its width and its height: one alone
   may be a portrait copy's long side, so the copy ranks as one whose
   size isn't known.
6. The **newest** copy.

- A copy asked for that is offline, or out of the profile's reach
  ([accounts.md](accounts.md#limits)), isn't a failure: the server
  chooses among the copies that are reachable, and the decision's reasons
  start with `copy_unreachable`. A copy out of reach answers exactly as
  one that isn't there, so nothing tells a profile another copy exists.
  A request for the file as it is (`direct_only`, a Jellyfin app fetching
  a copy's file by its address) keeps to the copy named: another copy's
  file under that address would be another file.
- Only copies the profile reaches are candidates: every part in a library
  it sees. With none reachable, playing is refused as unavailable, with no
  path or trace of a copy elsewhere.
- A copy that fails to start (its source refuses a grant, its file is gone)
  is marked for the session and the next one is tried, once each, before
  the request fails.
- The person can always pick a copy on the work's page, which shows each
  with its edition, resolution, HDR, audio, size and where it is.
- **A copy of several parts** ranks by its first part's size, and plays
  without converting video only when none of its parts converts it.

## How a copy plays

The method is the first of these that works:

| Method | When |
|---|---|
| `direct` | The device plays the container, the video and the chosen audio track; the dynamic range shows; the subtitles are none, or ones the player shows itself; the bitrate fits the quality; and the chosen audio is the file's default or the player switches tracks |
| `remux` | The device plays the video and audio but not the container, or needs another audio track it can't switch to: both are copied into HLS |
| `audio` | The device plays the video but not the chosen audio (its codec, or its channels: below): the video is copied, the audio converted |
| `transcode` | Anything else: a codec, profile, level, size, frame rate or bit depth the device lacks; HDR it can't show; picture subtitles it can't draw; a quality below the file |

- Converted video is H.264 or HEVC, whichever the device plays and the
  transcoder encodes in real time (HEVC only with a hardware encoder);
  converted audio is E-AC-3, AC-3 or AAC, whichever carries the most
  channels, up to 5.1 and no more than the source has; of as many, the
  first the device's streams name (`hls.audio`), else E-AC-3, then AC-3,
  then AAC. E-AC-3 and AC-3 count only for more than two channels, and
  only where its streams take them (`hls.audio`, or `hls.fmp4_audio` for
  fMP4, names them, or names none): where the device passes them through
  (the receiver mixes them), or decodes them into an output of more than two channels, no more than
  it decodes of each. AAC, the last resort, goes at the output's
  channels, no more than it decodes of AAC. So a Roku that plays AAC in
  stereo only gets AC-3 or E-AC-3 5.1 for DTS 5.1 (whichever its streams
  name first, or E-AC-3 where they name neither), an Apple TV or Safari E-AC-3 5.1, and a
  device with a stereo output stereo AAC, whatever it decodes. Sound the
  player failed on, copied or made (`NoCopy`, a Jellyfin app's retry), is
  made E-AC-3 or AC-3 neither in its own codec nor in the one it was made
  into (where it doesn't play as it is), nor in one the device only
  decodes: a receiver's other one, else AAC, the last resort. A track is copied into a stream only where its streams take its
  codec too (AAC always). FLAC, Opus and ALAC keep their channels when
  copied into fMP4 segments. MPEG-TS needs all three converted, and audio
  alone always uses MPEG-TS because fMP4 segments need video keyframes. A
  track that ends more than 10 s before the picture is converted too, to go
  on as silence. A
  lossless track (FLAC, ALAC) is also converted wherever the video is: its
  megabits would take most of a low quality's bitrate.
  Live TV and offline downloads aren't decided this way: a channel's sound is
  its AAC as it comes, else stereo AAC made once for every viewer
  ([live.md](live.md#as-built-tuning)), and a converted download's is
  stereo AAC, made for any device
  ([Converted downloads](#converted-downloads)).
- **Copied H.264** goes into MPEG-TS, but into fMP4, where the device takes
  it, when its picture ends more than 2 s before its sound: its last picture
  then stays as a frame a second, which some players stop at in MPEG-TS.
- **A codec's channels**: a device may decode a codec with fewer
  channels than its others (`audio_decode_channels`: a Roku plays 5.1 AAC
  with no sound, though it decodes 5.1 AC-3). A track of that codec with
  more channels isn't played or copied into a stream as it is, unless the
  device passes the codec through: it's converted, its reason
  `audio_channels`, not `audio_codec`. A codec left out decodes whatever its channels, as it
  does for a device that says nothing of them. Live TV isn't decided
  this way: a channel's AAC is copied whatever its channels
  ([live.md](live.md#as-built-tuning)).
- A file the transcoder hasn't probed, or whose keyframes it doesn't know
  yet, plays as a transcode until they're read.
- `method: "direct"` in the request plays the file as it is whatever the
  decision would be; `"stream"` never plays it directly.
- The rules are Pley's ([its API doc's Play
  request](https://github.com/pley-media-server/pley/blob/master/docs/API.md#play-request)),
  stated in `decide` and its tests rather than spread through players.
- A video's bit depth is its probe's; HDR or `Main 10` HEVC the probe
  gave no depth for is 10-bit, as the transcoder takes it
  ([TRANSCODER.md](../docs/TRANSCODER.md#hardware-decoding)), so a device
  whose HEVC decoder stops at 8 bits gets it converted.

## Tracks

### Audio

Without a track asked for, the server chooses, as Pley does:

- **Language**: the track asked for (a choice kept for the show or
  movie, as subtitles' is, is to come); else the profile's audio language
  (Account → Profile → Languages), the first of its languages a main
  track has (a language only a commentary has is passed over); else the
  file's default track's. The setting is one of:
  - **Your language** (stored as none), a new profile's: the profile's
    own language (Account → Profile → Your language), the server's where
    it chose none.
  - **The original language** (`original`): the work's original
    language, from its details (TMDB's, for a film or a show; an episode
    or extra takes its show's or film's); then the profile's own
    language. A work whose original language isn't known goes straight to
    the profile's own.
  - **A language**: that one.

  The work's page offers the same track as the one that plays, and so do
  a download's usual audio (work by work, where none is asked for) and
  the Jellyfin-compatible API's `DefaultAudioStreamIndex` in listings;
  `PlaybackInfo`'s is the track that plays on the device, and the
  listings' sent back counts as none asked
  ([jellyfin.md](jellyfin.md#playing)). Undetermined languages are never swapped
  for one another, nor taken for a language. Languages are compared as
  subtitles' are: one code whichever the file gives (`eng`, `en`), and a
  region or script looked up a subtag at a time, the language a group's
  code means (`nob` for `no`, `nb-NO` as `no-NO`) as close as the code,
  and, for a code wanted alone or with only a script, closer than another
  of the group's ([Subtitles](#subtitles)).
- **Track**, of that language: the main sound (never commentary or audio
  description, as the file marks them or by their titles
  ([scanning.md](scanning.md#reading-a-file)), unless chosen); one not
  for the hearing impaired (clearer dialogue, by its mark or title) before
  one that is; then the one this device plays best: as it is
  rather than converted (its codec, with no more channels than the device
  decodes of it); the channels its output takes, a mix made for no
  more than that; lossless; Atmos or DTS:X when passed through; then the
  cheapest to convert; then the original (a film's own English over one
  recorded again); then the file's default.
- **The original**: the track the file marks original (Matroska's
  FlagOriginal, [scanning.md](scanning.md#reading-a-file)). Most files
  mark none: then the main sound in the work's original language (TMDB's,
  an episode its show's, as for **Original** above) is, every such track,
  so an English dub that plays by default doesn't pass for a French
  film's original. TMDB's two-letter code matches a track's either
  three-letter one (`fr` is `fre` and `fra`), and a group's means one of
  it as above (`no` is Bokmål, `nob`; `zh` is Mandarin). An undetermined track never
  is, commentary and audio description aren't unless marked, and a file
  that marks any track has only the marks; a work whose original language
  isn't known has only the marks too. One rule for the track that plays,
  a download's, the work's page (its Picture and sound and a track's
  "Original", [web.md](web.md#a-works-page)) and the Jellyfin-compatible
  API's default track.
- **The default track keeps a file playing as it is**: on a device that
  plays only a file's default track (`audio_track_switching` false), a
  file it would otherwise play as it is keeps its default track when the
  device decodes it, whatever its channels (5.1 on a stereo output): any
  other track would make it a stream, and the device mixes the channels
  down itself.
- A copy whose video is converted anyway chooses again for the stream:
  a track the stream copies beats one it would convert.

### Subtitles

- **Choice**: the profile's choice for this show or movie, else its
  setting (Account → Profile → Languages: Subtitles and Subtitle
  language), else the file's flags. A choice for the work always wins.
  With none, by the setting:
  - **Off**: none, but forced subtitles in the audio's language (the
    parts spoken in another, translated), as with no setting.
  - **When it isn't my language** (a new profile's): when the audio
    playing isn't in the profile's own language (Your language), a track
    in the Subtitle language; else, as Off, forced ones in the audio's
    language. Audio whose language isn't known, or a profile with no
    language of its own nor the server's, counts as the profile's own. So
    does audio in the language a group's code means when no other is
    named: Mandarin (`cmn`) is `zh`'s, Iranian Persian (`pes`) `fa`'s,
    Bokmål (`nob`, `nb`) Norwegian's (`no`, as TMDB and most profiles
    say it); another of the group's (Cantonese, `yue`; Nynorsk, `nno`)
    isn't. The same holds for a
    forced track in the audio's language, and a flagged one in another.
  - **Always**: a track in the Subtitle language, whatever the audio's.
  - The Subtitle language "Your language" is the profile's own, the
    server's where it chose none, as audio's is
    ([Audio](#audio)). Of that language, a full track before a forced
    one, then the closest to its tag (looked up a subtag at a time, as
    below), one not a commentary's, text
    before pictures (which may not show), one not for the hearing
    impaired (as the file marks it, or its title says SDH), the file's
    default, the first.
  - Where the copy has no track in that language, the file's flags
    choose (below), as with no setting: a film made to be shown with
    subtitles still shows its own, and a forced track still shows.
  - The track the setting finds counts as the person's choice: text may
    be burned in for it. Forced or flagged ones never are, nor a forced
    track the setting found where its language has no other.
  - A session that replaces another on its copy finds the setting's
    track again, over the audio it plays now, rather than keeping the
    one shown. A choice for the work keeps it exactly, but only the
    choice it was found for: a session records it, so one whose track
    the setting or the flags found, or another choice, before the person
    chose (on another device, mid-play) gets the track like the choice
    now.
  - The work's page (the subtitles that show), a download's usual
    subtitles (that track, work by work, where none are named) and the Jellyfin-compatible API's
    `DefaultSubtitleStreamIndex` in `PlaybackInfo` follow the same rule.
    An item's media sources in listings give only the person's (a choice,
    or the setting's track): apps send it back as the track asked for. A
    forced or flagged track `PlaybackInfo` gave and the app sends back
    counts as none asked ([jellyfin.md](jellyfin.md#playing)).
  - A choice is kept by what the track is like (its language, title,
    forced, for the hearing impaired, a commentary's, its format), so it carries to the
    next episode and other copies: the track most like it plays, of its
    language and as forced, or none.
  - "Off" is a choice too: forced subtitles don't show after it.
  - By the file's flags (no profile's setting, or no track of its
    language): forced subtitles in the audio's language; after them, a
    track the file marks default shows when it's in another language than the audio's (a film made to
    be shown with subtitles). One in the audio's own language doesn't:
    files often mark one by habit; nor does one whose language, or the
    audio's, isn't known, as Matroska marks tracks default unless told
    otherwise.
  - A choice is kept on the show for its seasons and episodes, and on the
    work for anything else (a movie, an extra).
  - Between tracks alike, text comes before pictures, which would be
    drawn in.
- **Text** subtitles (SubRip, WebVTT, ASS, mov_text, and added ones) are
  sent beside the stream as WebVTT (`delivery: "beside"`), or in it for
  players that show only what a stream's playlist names (AirPlay, and
  Jellyfin apps on AVPlayer); ASS styling is kept only by players that
  show ASS. Never burned in unless the person asks. A player that shows
  the track's format itself, playing the file as it is, shows it from the
  file (`delivery: "embedded"`), but WebVTT, which browsers show only
  beside. A player whose profile says it shows WebVTT only as a stream's
  playlist names it gets a stream for text the person chose over video
  (copied where it can be), the WebVTT beside it, as one made anyway names
  text the file's flags show; asked for the file as it is, or (a copy of
  one part) when that stream can't start (a limit, the transcoder, a
  subtitle file it can't read), it plays as it is without them, tried
  last as for subtitles burned in. A player that shows neither
  the format nor WebVTT has the text burned in when the person chose it,
  never for the file's flags. The WebVTT comes as the transcoder reads it: an answer
  with `X-Bosh-Complete: 0` has the cues read so far, and the player asks
  again.
- **Placed by the file**: a subtitle the file puts somewhere shows there, so a
  sign at the top stays at the top.
  - What says where: a WebVTT file's cue settings (`line`, `position`, `size`,
    `align`); an ASS or SSA event's `\an`, else its style's alignment; and
    `{\an8}` and its like in SubRip, alone in their braces. The server puts the last two in the
    WebVTT as settings
    ([TRANSCODER.md](../docs/TRANSCODER.md#where-a-cue-goes)).
  - The web player keeps such a cue inside the picture (not on black bars),
    a twentieth of its height and width from its edges, below the title and
    above the controls while they show, clear of the buttons in the middle
    (a phone's, and the big Play while paused) and of what shows at the bottom
    right (Skip intro, a notice, Up next) where there's room, and clear of
    the other cues it shows with, moved toward the picture's middle for any of
    these. One already showing doesn't move as others come and go, but from under
    a button. The person's
    size, color and background apply to it too, and a line too long at that
    size wraps.
  - Everything else goes at the foot of the picture, as subtitles without a
    place do: ASS events put at a point (`\pos`, `\move`), which were drawn for
    the script's own size; vertical text and WebVTT regions; a WebVTT track
    inside a film, and SubRip in one the transcoder has to read whole, or ASS
    where that one is 10 hours or longer or of unknown length. A device cast to
    places cues in its own way.
- **Cut short**: subtitles in the file whose reading a disk or share stops part
  way (a bad sector, a share that dropped) show as far as they were read. The
  file is read again a minute later, then half an hour later at the soonest,
  when they are asked for. The third time, they are kept as far as they go, as
  seek previews are ([scanning.md](scanning.md#seek-previews)), so that a bad
  sector isn't read at every play. They are read for once more after a week, or
  as soon as the file changes or could be read to its end for other subtitles,
  and those kept show meanwhile. Where the file can't be read at all then, it is
  tried again half an hour later. This holds for text, pictures, text burned in
  and subtitle files beside the copy; a download takes none that were cut short
  ([Converted downloads](#converted-downloads)).
- A session sends any of its copy's text tracks beside its stream when
  asked, not only the one that shows, so a player that
  lists them switches without a new session; a copy of several parts
  reads each part's own track like it. The transcoder reads a file's text
  tracks in one pass and keeps them, so the others cost little once one
  is read.
- **Pictures** (PGS, VobSub, DVB) are fetched beside the stream by
  players that draw them (`picture_subtitles_beside`), else burned in,
  which makes the session a transcode. Burned in, they're drawn on SDR,
  so HDR is tone mapped.
- Subtitles that can't show (no transcoder to read them out or burn them
  in, a device that takes no stream it makes, a file asked for as it is),
  or a choice the copy has no track like, are left out, and the decision
  says so (`subtitles_left_out`). A copy whose subtitles burned in would
  convert video that plays otherwise is tried again without them, last,
  when the conversion can't start (a limit, the transcoder) or its
  subtitle file can't be read; with nothing to try after, a subtitle file
  that can't be read is left out and the copy converts all the same. A
  copy of one part made a stream only to name its text in the playlist is
  tried again so too, as it is.
- A track is named by its stream index, which is its copy's: a request
  naming one names the copy too, or the track isn't kept as the choice.
  A player asking again after a stream failed names neither, so another
  copy may play. If the same copy plays, it has what the replaced
  session had: the subtitles asked for by name (a track, or Off), else
  the track it showed for the profile's choice (that choice still, as
  the session records), though another may be just like it (two
  untitled English SubRip tracks). A track the setting
  or the file's flags found is found again, over the audio playing now.
  A profile's choice of Off still wins. A session
  kept while its replacement got ready counts as that replacement.
  Another copy gets the track most like the choice kept. A track asked
  for is kept as the choice even where it's left out: the choice is the
  person's, and another player may show it.
- Languages are compared as one code, whichever the file gives
  (`fre`, `fra`, `fr`). A region or script (`pt-BR`, `zh-Hant-TW`) is
  kept with the choice and looked up as RFC 4647 does: the whole tag
  first, then with one subtag dropped from its end at a time
  (`zh-Hant-TW`, then `zh-Hant`, then `zh`), then any track of the
  language. The menu lists each language as the file names it.
- **A group's code** (`zh`, `no`, `fa`, with none of the group's after
  it) means one of its group's: Mandarin, Bokmål, Iranian Persian. Wanting
  one alone or with a script and nothing else (`zh`, `zh-Hant`), a track
  in the language it means is looked up as the group's code
  with the same region or script (`cmn-Hans` as `zh-Hans`, `nb-NO` as
  `no-NO`), and another of the group's (Cantonese, Nynorsk, Dari) comes
  after every track of the language, so the meant language beats it at
  every level of detail. Wanting `zh-Hant`: `zh-Hant` and `cmn-Hant`
  first, then `zh` and `cmn`, then `zh-Hans` and `cmn-Hans`, then
  Cantonese. Wanting one with a region (`zh-HK`, `zh-Hant-HK`, `fa-AF`,
  `no-NO`), where another of the group's may be what's spoken, is lookup
  alone, with the meant language with nothing after it (`cmn`) as close as
  the code alone (`zh`): `cmn-HK` and `yue-HK` tie, as do `pes-AF` and
  `prs-AF`. Wanting one of the group's (`yue`, `yue-HK`, `nn`, `prs`)
  puts tracks in that language ahead of an unspecified group. For
  `yue-HK`, that means `yue-HK`, then `yue`, then other Cantonese tracks,
  then `zh`. A named different language such as Mandarin lets the next
  preference take its turn. The group's code counts as the language it
  means with the same script or region (`zh-Hans` for `cmn-Hans`).
  Another of the group's is any language named after the group's code: by its own
  code (`yue`, `nno`, `prs`), after it (`zh-yue`, `no-nn`), or as an
  extended language or variant (`zh-min-nan` for `nan`, `zh-hakka` for `hak`).
- Subtitles read beside the stream reuse the copy's `Locator::Url` and
  its expiry. A source whose addresses expire (none yet) must renew it,
  or the subtitles stop mid-play.
- **Added subtitles**: profiles with the Subtitles limit may upload a subtitle file
  (SubRip, WebVTT, ASS) to a copy. It is kept as the copy's sidecar in the
  blob store, not written next to the file. Subtitle files that tools such
  as Bazarr write next to the media are sidecars the scanner finds.
- **Subtitle providers** (phase 1e): connections with the
  `SubtitleProvider` role, OpenSubtitles (its REST API at
  opensubtitles.com) first.
  - **Keys and allowance**: OpenSubtitles needs an API key, which the
    owner adds: releases carry none
    ([scanning.md](scanning.md#project-keys)). Downloads count against
    an OpenSubtitles account: the owner signs in with theirs (a free
    account allowed 20 a day in November 2026, a paid one about 1,000);
    without one, the allowance is the anonymous one, a handful a day per
    address. The allowance is the connection's budget, and the
    connection shows what's left today.
  - **Finding**: from the player's subtitle menu or a copy's page, a
    person with the Subtitles limit searches in their profile's subtitle
    languages, or one they pick. The search goes by the copy's
    fingerprint (the OpenSubtitles hash), then by the work's ids (IMDb,
    TMDB; season and episode), and lists matches by fingerprint first,
    then forced and SDH flags, language and the provider's own ranking,
    each marked "Matches this file" or "Matches this title". Searching
    costs no downloads; choosing one does.
  - **Keeping**: a fetched subtitle is checked as an uploaded one is
    (size, format, text encoding converted to UTF-8), kept as the copy's
    sidecar in the blob store, and noted with its provider and the
    provider's id, so it isn't fetched twice. It's then selectable for
    every profile that sees the copy, and changes no one's choice
    except, in the player, that of the person who fetched it.
  - **Never automatic**: no fetching ahead of time or in bulk, since
    allowances are small; tools such as Bazarr do that, and the scanner
    finds what they write.
  - Providers' answers are untrusted input, bounded and checked; the
    request carries the file's hash and the work's ids, never its path,
    the server's name or who asked.
- **Timing**: a player that can't move subtitles itself asks for them
  moved (`offset_ms`, ±10 minutes).

## HDR and Dolby Vision

- HDR10, HLG and HDR10+ play as they are where the profile's `hdr` lists
  them; elsewhere the video is tone mapped to SDR (libplacebo on the GPU
  where there is one, as Pley's transcoder does). With Pley's FFmpeg,
  NVIDIA's GPU where libplacebo doesn't tone map (it has no Vulkan) and
  a Mac's tone map HDR10 and burn in subtitles without the frames leaving
  the GPU, and Quick Sync on Windows tone maps HDR10 on
  OpenCL ([TRANSCODER.md](../docs/TRANSCODER.md#on-nvidias-gpu-and-the-macs)).
  A Mac running Bosh from launchd gets that only where `BOSH_FFMPEG` and
  `BOSH_FFPROBE` name Pley's FFmpeg for macOS; with Homebrew's
  `ffmpeg-full` the processor tone maps, and plain `ffmpeg` can't.
- **On the processor**, Pley's FFmpeg (the Docker image's) tone maps HDR10
  in 4K in about half the time the usual filters take, near the GPU's
  brightness, and gives Dolby Vision profile 5 its colors. On a Mac
  the processor taking over from the GPU makes the same picture
  ([TRANSCODER.md](../docs/TRANSCODER.md#on-the-cpu)).
- **Dolby Vision**: profile 5 only on devices that decode Dolby Vision,
  else converted; profiles 7 and 8 play as their base layer (HDR10 or HLG)
  where Dolby Vision isn't shown, and as Dolby Vision where it is and the
  stream can keep it (a remux names it in the playlist).
- HDR is never kept in a conversion to H.264; a conversion that keeps HDR
  is HEVC 10-bit.

## Quality

Pley's menu, unchanged ([QUALITY.md in
Pley](https://github.com/pley-media-server/pley/blob/master/docs/QUALITY.md#the-menu)):

| id | Label | Video at most |
|---|---|---|
| `original` | Original | The file as it is |
| `auto` | Automatic | Adjusts to conditions |
| `30m` | 30 Mbps 4K | 30 Mbps, 3840×2160 |
| `15m` | 15 Mbps 4K | 15 Mbps, 3840×2160 |
| `20m` | 20 Mbps 1080p | 20 Mbps, 1920×1080 |
| `12m` | 12 Mbps 1080p | 12 Mbps, 1920×1080 |
| `8m` | 8 Mbps 1080p | 8 Mbps, 1920×1080 |
| `4m` | 4 Mbps 720p | 4 Mbps, 1280×720 |
| `2m` | 2 Mbps 480p | 2 Mbps, 854×480 |

- **Offered** (`quality.offered`): Original and Automatic always; another
  only if it makes the copy smaller (fewer lines, or at most 80 % of its
  bitrate), named with the copy's lines when it is shorter. A copy whose
  size isn't known (its width and height both) names no lines: "8 Mbps",
  not "8 Mbps 1080p" (`lines: null`). The server makes this list, so
  every client shows the same.
- **Original** plays the file as it is, converting only what the device
  can't play (and lossless sound beside video it converts), at the
  server's own quality for the copy (`quality.server_choice`). It never
  lowers for the network: a slow network waits.
- **Automatic** is Original until it doesn't play well ([below](#automatic)).
- A quality fits the video into its box, keeping its shape, at its bitrate
  less what the sound takes, never above half again the copy's own. Sound
  is chosen as without a quality, so surround stays surround: converted,
  stereo takes 192 kbps, AAC above stereo 64 per channel and AC-3 or
  E-AC-3 above stereo 640; copied, its own bitrate (as AC-3 of its
  channels where that isn't known). The video gives up the difference, so
  the stream keeps to the quality's bitrate (never less than 500 kbps of
  video). A
  portrait video (as shown, turned upright) is named by its width, and its
  box stands on its side.
- A quality that can't be made for the device (no streams it takes, no
  transcoder running) plays the Original.
- **Limits**: a profile's highest quality away from home, and whether it
  may be converted at all ([accounts.md](accounts.md#limits)), cap the
  menu.
- **A server that converts no video** (Settings → Playback): Original
  only (`original_only`), audio still converted, and a copy whose video
  the device can't play doesn't play there, saying why.
- The chosen quality is kept per profile and device; Automatic until one
  is chosen.

## Automatic

Pley's rules
([QUALITY.md](https://github.com/pley-media-server/pley/blob/master/docs/QUALITY.md#automatic)),
with one change: they run **on the server**. Pley's players each carry them;
here a player reports what it sees, and the server decides when to step, so
every client steps alike and a new client gets Automatic by reporting.

- **Reports**: the player's progress reports ([Sessions](#sessions)) carry
  what it measures: seconds buffered, waits for data and how long,
  delivery (seconds of video per second over the last 20 s), bytes and
  time of what it downloaded, dropped frames, decoder errors. Fields a
  player can't measure are left out. A wait under way is reported every
  2 s while it lasts. Dropped frames are a play issue past 1 % of at
  least 100 in a report, as Pley's Android player counts them.
- **Starting**: on the home network, at the Original, as Pley does: a
  step down at home is usually the server or the device falling behind,
  not the bandwidth, so it isn't carried to the next title, and Automatic
  steps down there only on play issues during the title. The home
  network is the one the household's sessions are marked by
  (`home_network`, [accounts.md](accounts.md)), Activity's places call
  home ([ops.md](ops.md#places-for-addresses)) and `server.home` tells the
  web client ([api.md](api.md)), one rule for all of them
  (`places::network::at_home`): a player at a private, link-local,
  unique-local or this computer's address, or inside one of the server's
  own networks as places read them each minute (its global IPv6 prefix
  among them), or at one of the server's own addresses (its Tailscale or
  public one, reached from the server itself). A tailnet device counts as home only
  with a [direct endpoint at home](remote.md#from-home). A forwarding
  peer the owner hasn't named [counts as away](remote.md#named-proxies).
  In a container's bridge network
  the server sees only the container's interfaces, so neither its global
  IPv6 prefix nor its Tailscale address is known: every private address
  is home there, and a player reaching it over global IPv6 or Tailscale
  through a published port arrives from the bridge's gateway, which is
  private, so it looks at home; with the host's network, the host's
  interfaces count. Away from
  home, at the network's memory (below) where it knows this network and
  it's slower than the copy, saying so (`started_network` among the
  reasons, in place of `lowered_network`, until Automatic steps); on an
  unknown network it starts at Original. The planned speed test
  (`GET /api/v1/playback/speedtest`) would use at most two seconds of data
  and start at 70% of the measured speed, skipping the server's own network.
- **Stepping down**, **up** and **settling** follow Pley's numbers: play
  issues as QUALITY.md defines them (at the Original played as it is, only
  a stopped picture the network caused); down to the playing bitrate ×
  delivery × 0.75, not within 20 s of the last change, never below 2 Mbps
  480p; up one quality after 3 calm minutes when the network carries 1.6
  times it; a step up undone within 10 minutes isn't tried again during
  the title, and the calm doubles.
- **A step** is an answer to a report: `{ change: { quality, reason } }`,
  said again in each answer until the player moves. The player asks to
  play again with `replaces`, `keep_previous` and `quality: "auto"`, which
  carries the title's Automatic on to the new session, prepares the new
  stream while the old one plays, and switches on its last picture where
  the player can.
- **Players that go black between streams** (a profile with
  `seamless_switch: false`; Cast receivers, some TVs) don't change stream
  while it plays well: the server changes the bitrate of the segments not
  yet made instead, as Pley's `live_bitrate` does, with the same floors.
- **Memory**: what a network carries, per profile, device and network (a
  keyed hash of the address, never the address): the last step's bitrate
  for 24 hours (the planned speed test's, for 7 days). The next title away from home
  starts at it; at home it's not read.
- **Not offered** where the player chooses its own bitrate: Jellyfin's
  apps ([jellyfin.md](jellyfin.md#playing)).

## Several sizes

A device whose player moves between sizes by itself (`hls.variants`: hls.js,
Safari, AVPlayer, Media3) gets conversions in several sizes, as Pley makes
them:

- The chosen quality's size first, then 1080p, 720p, 540p and 360p at 8,
  4, 2 and 0.7 Mbps, never more than the size above, leaving out one with
  over two thirds of the bits of the size above.
- Every size has the same segments, each starting on a keyframe at the
  same time, so the player switches at any segment.
- The transcoder makes only the size the player fetches.
- While a session is adaptive, Automatic leaves the network to the player
  and steps only for what sizes can't fix: dropped frames and long stalls
  (a wait of 12 s, Pley's web player's stall).
- Automatic plays no size bigger than the player on screen (the profile's
  `screen`, and the web client's player size).

## Sessions

- **Start**: the decision makes the session, for the profile and device
  that asked. One session per device: a new one ends the device's previous
  session unless it `keep_previous`, and a kept one ends when the new one
  first plays or after 30 seconds. Only a session on the same device is
  kept, one at a time; a request replacing the kept one again keeps it to
  its first 30 seconds, and carries on the Automatic of the one it gave it
  to.
- **Reports**: `POST /api/v1/playback/{id}/report` every 10 seconds while
  playing, on pause, on a seek, every 30 seconds while paused, and on
  stop: position, state (playing, paused, buffering, stopped), and the
  measurements above. The answer may carry a step, or `stop` with a reason
  (stopped from a remote, a limit, the profile's sign-in ended).
- **Progress** comes from reports: the resume point and watched state are
  the catalog's ([catalog.md](catalog.md#peoples-data)), written at most
  every 10 seconds and on stop. Sessions of one viewing count it as watched
  once between them, whichever reaches the end.
- **Ends** on stop, when the device starts another, when it's stopped from
  a remote or by an administrator (with an optional message of 200
  characters at most, which the report's `stop` carries and the player
  shows; a Jellyfin app gets it as a message where it shows them;
  [web.md](web.md#activity)), with the sign-in that plays it
  ([accounts.md](accounts.md#what-ends-with-a-sign-in)), or 90 seconds
  without a report (its conversion stops; segments answer `gone`; a file
  being sent is cut off when it's stopped or signed out). Forgotten after 15
  minutes.
- **Seen by**: the profile's account's remotes
  ([api.md](api.md#remote-control), as each target reports its state) and
  administrators' activity view ([web.md](web.md#activity)): who,
  what, on which device, how it plays and why, from where (the source
  server's name for a copy elsewhere), what it sends, and whether the
  transcoder converts it with hardware or on the processor. The owner's
  and administrators' accounts' sessions are the owner's alone to see
  there, as their sign-ins are ([accounts.md](accounts.md#sessions)).
- **Limits**, checked before a session starts:
  - the profile's streams (default 3), and whether away from home
    ([accounts.md](accounts.md#limits)); a session the device replaces
    doesn't count, and the profile's devices in one [synchronized
    session](#synchronized-playback) count as one;
  - the server's conversions: all streams the transcoder makes (remux,
    audio and transcode) by `max_streams`, those converting video by
    `max_video_transcodes` within it. A direct play counts against
    neither. The defaults come from what the transcoder reports
    ([below](#the-transcoder)).

  A request past a limit answers `limit_reached`, naming the limit and
  the sessions holding it that the person may stop (their own).
- **Changing tracks or quality** mid-play is a new play request with
  `replaces`; a track the player switches itself, in a direct play, needs
  none.

## Streams

- **Direct**: the file at a keyed address with `Range`, named for its
  container, streamed by the server through its source's `read`, or the
  source's own URL where the location allows direct links
  ([sources.md](sources.md#reading-files)).
- **HLS**: a VOD playlist over the whole copy, so seeking is the player's;
  MPEG-TS or fMP4 segments of about 4 seconds (copied video's cut at the
  file's keyframes, so at least that), as the profile prefers: the first
  picture waits for the first segment or two, so shorter ones start sooner; a
  multivariant playlist naming the codecs, and the sizes where adaptive. The
  transcoder makes segments on demand, from where the player is, and
  restarts at a seek; the layout is the
  transcoder's ([TRANSCODER.md](../docs/TRANSCODER.md#how-hls-jobs-work)).
  A stream ends with the last of its picture and sound, whatever its file
  says, and is as long as that for its progress too. Where one ends first,
  its last picture stays, or there is silence
  ([TRANSCODER.md](../docs/TRANSCODER.md#where-a-film-ends)).
- **What a stream sends** (the decision's `output`, null played as it
  is): what the transcoder was asked for, as it says it made it (a copy
  it fell back to converting, the size it came to): the video copied, or
  its codec, size and bitrate (the largest size's where adaptive) and
  whether HDR was tone mapped to SDR; the audio copied, or its codec and
  channels; and the segments, MPEG-TS or fMP4. A copy of several parts
  says what the part it starts in sends, and each of its `parts` its own
  `output`: the parts are made alike, but each in its own size and bitrate, and
  one may have fallen back to converting. Each of several parts also says
  its file as it is (`source`: container, bitrate, video, and its own
  audio track that plays). Players show the one playing in How it plays
  ([web.md](web.md#the-player)), and Activity follows it by the last
  position reported: what goes in and out, and the bitrate where no
  quality sets it. Past a part of unknown length, where the next starts
  isn't known, both stay with the last known.
- **Copies of several parts** (a stack: `cd1`, `cd2`) play as one
  timeline, from the first part's start to the last one's end: positions,
  reports, progress and the resume point are in it, and the decision's
  `parts` give where each part starts and how long it is.
  - **Each part is decided alike**: as the first, at the same quality,
    its audio and subtitle tracks the ones at the same place among its
    own, or for a subtitle file beside it, the one most like the first
    part's. The copy plays by the most any part converts, and is offered
    as it is only when every part is, with every part's length known.
  - **A stream joins the parts' streams**: the transcoder makes one job
    per part; the session's playlists are the parts' playlists one after
    the other, with `#EXT-X-DISCONTINUITY` between them (a new init for
    fMP4), each part's files named `p{n}-` before their own. The part it
    starts in starts at once; the others are made `deferred`
    ([TRANSCODER.md](../docs/TRANSCODER.md#jobs)), their FFmpeg started by
    the first segment the player asks of them (an fMP4 one's inits, every
    rendition's, made ahead, made again ahead while the player hasn't come
    when a process would make them otherwise (within the limits in
    [TRANSCODER.md](../docs/TRANSCODER.md#jobs)), and kept if the
    player's first request finds them still what a process would make, so
    a seek into it starts FFmpeg once, at the segment); the part it starts in is made first. The session's reports keep the jobs
    of the parts after the one playing from expiring (a player reads
    ahead, and seeks back), and the one playing's while paused; a part's
    before the one playing ends when idle, as any job does. Its playlists
    are then the ones read before, and its job is made again (`deferred`,
    as it was made: a copy that fell back to converting converts) when the
    player asks a file of it; made otherwise than before (another segment
    layout), or converted in fMP4 (the init the player has is the
    encoder's of its time), the player plays again (`gone`). Parts
    that would stream unalike (one copied and one converted, MPEG-TS and
    fMP4, or copies of other codecs, profiles, bit depths or ranges) are
    all copied into fMP4 where that makes them alike, else
    all converted (`several_parts` in the reasons), as a player takes the
    first part's for all; converted still unalike in range (one HDR kept,
    one SDR), every part is made SDR. Parts whose sound would differ
    (copied in other codecs, channels or sample rates, or converted
    unalike) all have it converted: to the codec each would be converted
    to where they agree, else AAC, in the fewest channels any has (and no
    more than the device decodes of AAC), at 48 kHz; a part without
    sound is left out of it. A transcoder that doesn't take the rate (no
    `audio_sample_rate`) isn't asked one, and
    keeps each part's at 44.1 or 48 kHz, so sound that differs only in
    its rate isn't converted there: parts at both still play, the
    stream changing rate at the join as it did before the rate was asked
    (a player may glitch there), and the server warns that the
    transcoder lacks `audio_sample_rate`. The
    multivariant playlist is the first part's,
    with its sizes only when every part's video is the same size. One session counts as
    one stream and one conversion, whatever its jobs. This is how Plex
    plays a stack (one media item of several parts, joined by its
    transcoder); the transcoder isn't asked to join files itself, as
    joining playlists keeps its segment layouts, seeks and conversions as
    they are for one file.
  - **Played as it is**, only by players that play a list
    (`part_lists`: the web client), each part's file is at its own keyed
    address (`part1.mkv`, `part2.mkv`…), in `parts` with where it starts.
    Every other player gets the stream that joins them, the file copied
    where it can be (`several_parts` in the reasons), as Jellyfin's apps
    get it ([jellyfin.md](jellyfin.md#playing)).
  - **Text subtitles beside** come as one WebVTT in the copy's timeline,
    each part's cues moved to where it starts; a player of a list shows
    each part's own, at its times.
  - Cutting a part's start and end (a double episode in one file) isn't
    built: a part plays whole.
- **Addresses** are keyed ([api.md](api.md#media-addresses)), for the
  session only: `/api/v1/streams/{key}/…` for its playlists, segments,
  file, subtitles and seek previews. They answer CORS to any origin, take
  no cookie or token, and end with the session (`gone`).
- A conversion the transcoder loses (a restart) is made again with the same
  segment layout; when it can't be, segments answer `gone` and the player
  asks to play again from where it is.

## Reading ahead

A play's first seconds are mostly reading: a NAS's disk waking (several
seconds), the file's index, the stretch it starts in. So the server has
them read before the play is asked for.

- `POST /api/v1/play/ahead`, with what a play request would send (work,
  copy, device, profile, start, audio, quality), answers at once (`202`,
  or `204` with nothing to read) and starts no session: what the device
  plays plays on. The server chooses the copy and the start as a play
  would (the resume point unless asked), and has the transcoder read the
  start of its file (`POST /v1/prefetch`: its head, its index, the
  stretch from the keyframe before the start): the disk is awake and the
  bytes are in the cache when Play comes. A stream that copies the video
  has the file's keyframes indexed too (`POST /v1/keyframes`), for a file
  without an index of its own.
- The web client asks as a work's page opens, for what its Play plays
  (the place, or the start), and again as Play or From the start is
  pointed at or focused, for that one; never for Play sent to another
  player. The client asks the same read once every ten seconds at most;
  the server reads it once a minute at most per profile, unless the
  transcoder put it off or cut it short (a playback started). Asks count with the profile's play requests (ten
  a second), and the server has four reads under way at most (more are
  refused as too many, and may be asked again at once). A file at an
  address isn't read ahead.
- The transcoder reads ahead as background work: one file at a time on each
  drive and two in all, ten seconds at most, and never while a playback starts
  (it puts the read off).
- The copy and start are chosen as a play would choose them: a copy named
  that can't be reached leaves the choice to the server, and limits that
  allow no conversion keep to copies played as they are.
- Opening a work's page also queues its seek previews, which read the
  whole file: they're background work, paused while a playback starts and
  while a stream converts or copies, so they never compete with Play.

## The transcoder

- The server talks to the transcoder only over HTTP, with the types in
  `transcoder-api`; the transcoder runs FFmpeg as a program
  ([overview](overview.md#boundaries)).
- It reads a file by the `Locator` its source gives for the transcoder: a
  path, or the server's read proxy for anything holding a credential
  ([integrations.md](integrations.md#locators-and-the-read-proxy)).
- Hardware encoding and decoding (NVENC, Quick Sync, VAAPI, VideoToolbox,
  AMF, Rockchip MPP with RGA's scaler), tone mapping, Dolby Vision and HDR
  handling, and subtitle extraction are the transcoder's, as Pley's are.
  It tests each acceleration's paths when it starts and uses the best
  that passed (`auto`, what the server asks for); with none, the
  processor.
- **On a Rockchip board**, Dolby Vision in 10-bit HEVC (from Matroska,
  MP4 and MOV, or MPEG-TS), phone video shown turned and HDR stored in 8
  bits are decoded on the chip where its start-up tests pass
  (`rkmpp_dovi`, `rga_turns`, RGA's 10-bit frames from 8-bit clips); a
  picture mirrored as well as turned, and the rest, are decoded on the
  processor, and the job says why
  ([TRANSCODER.md](../docs/TRANSCODER.md#rockchip)).
- **Software encodes** run at x264's `veryfast`: the server asks for no
  preset. The transcoder's automatic preset (`auto`), which goes by the
  speed it measures, is there for when the server asks for it
  ([TRANSCODER.md](../docs/TRANSCODER.md#the-automatic-preset)).
- **Starts come first**: while a player waits for a start or a seek, the
  transcoder pauses other transcodes 20 s or more ahead of their players.
  A process it starts partway through (a seek, another bitrate or share of
  the GPU) takes over with no gap in the sound
  ([TRANSCODER.md](../docs/TRANSCODER.md#segments-on-demand)).
- **A copy of the video waits for the file's index**: segments are cut at
  its keyframes, which a Matroska or MP4 file lists itself. A walk of an
  index that takes over 2 seconds (thousands of MP4 fragments on slow
  storage) is finished in the background and the stream converts the
  video meanwhile; the 2 seconds count from the file's first bytes read,
  so a disk waking from sleep doesn't turn a copy into a conversion.
- It can run on another computer (planned); the server reaches it by address and
  token, and reads go through the read proxy over that address. Settings →
  Playback shows FFmpeg's version alone for the one the server runs, whose
  own version is always Bosh's, and will show both for one on another
  computer (decided by the owner, #492).
- **Fenced in**, since FFmpeg parses files from anywhere: it reads media
  only, writes only its own scratch folder, and talks on the network only
  to the server. On Linux, Landlock enforces the files (the `landlock`
  crate, MIT or Apache-2.0), as far as the kernel supports it, and the
  managed transcoder runs with no more rights than the server; Docker's
  image and the Synology package add their own fences. A transcoder that
  can't fence itself says so in Settings → Playback.
- **One per server** in version 1; the protocol allows several later
  ([overview](overview.md#boundaries)).
- **Added to Pley's**, each a new request in `transcoder-api`:
  - reading by `Locator`, through the read proxy (above), not built yet:
    no backend needs it, as `local` gives the transcoder paths;
  - whole-file conversions written to a folder, with progress, for
    [converted downloads](#converted-downloads);
  - if DLNA is taken on, one continuous MPEG-TS stream that starts at a
    position, for TVs that play no HLS
    ([casting.md](casting.md#dlna-tvs));
  - if ad breaks are taken on, a measuring pass that reports black frames,
    silences and scene changes in a range, run as background work
    ([Ad breaks](#ad-breaks)).
- **Background work** (seek previews, intro detection, subtitle
  extraction) waits while anything plays and for a minute after
  ([scanning.md](scanning.md#background-work)).
- **Default limits** come from the encoders and cores the transcoder
  reports: with a hardware video encoder, 4 video conversions; without,
  1 for every 4 cores it may use, at least 1. All streams default to twice
  the video conversions, since remuxes and audio conversions are cheap.
  The first-run setup and Settings → Playback show them; a number the
  administrator sets is kept, whatever the hardware later reports, and
  the defaults otherwise follow the transcoder (a new GPU, another
  computer).

## Copies on other servers

A copy on a source server ([federation.md](federation.md#playback)) plays by
the same decision, made by the home server from the copy's probe, fetched
from the source and kept ([federation.md](federation.md#probes)):

- **Grant**: the home server asks the source for a grant for the file and
  the method: `direct` (the file's bytes), or a stream with its settings.
  The source checks the pairing's sharing and limits and answers a
  short-lived address, or refuses (`limited`, `not_allowed`, `not_found`;
  [federation.md](federation.md#errors)), and the
  home server tries the next copy ([Choosing a copy](#choosing-a-copy)).
- **Who converts**: the source's transcoder, next to the file, where the
  pairing allows conversions; else the home server's transcoder, reading
  the file through a `direct` grant. Remuxes and direct plays need no
  conversion either side.
- **Who the device talks to**: players don't speak iroh, so by default
  the home server relays the source's stream to them
  ([pairing.md](pairing.md#players-and-sources)). Where the source has a
  player address it allows for this pairing, the decision gives `url`, a
  player grant there, and `fallback_url`, the home server's relay. The player
  tries `url` first and moves to `fallback_url` if it doesn't answer in
  3 seconds; the home server remembers which worked, per device and
  source, for 7 days, and puts it first next time. Players that take one
  address (Cast devices, Jellyfin apps) get the one that worked, or the
  relay.
- **Limits**: the session counts against the home profile's streams; a
  conversion on the source counts against the source's limits, never the
  home server's.
- **The path is shown**: the player's details and the activity view say
  where a copy comes from and how ("From Alice's server, direct", "…
  through her relay", "… relayed by this server"), and a reason says so
  when Automatic lowers the quality on a relayed path.
- The device never gets a pairing's credential, only grant addresses.

## Copies at an address

A copy from a `.strm` file ([scanning.md](scanning.md#strm-files)) is
streamed from its address, somewhere the server doesn't control. It plays
by the same decision, with these differences:

- **The first play probes it**: the transcoder probes the address (through
  the read proxy, never with the address on its command line), the probe
  is kept on the file, and the decision is made from it. A start takes a
  few seconds longer that once. An address that fails the probe answers
  `unavailable` with the reason.
- **Seeking needs ranges**: the probe also learns whether the address
  answers HTTP range requests. If it does, the copy plays like a file:
  direct, remux or converted, with seeking. If not, it plays from the
  start through the transcoder, as a live stream does, and the decision
  says it can't seek (`seekable: false`): players hide the seek bar, and
  a resume point can't be used, so the player says so and starts from the
  beginning.
- **Live addresses**: an HLS playlist without an end, or a stream with no
  duration, plays as live: no progress kept, no watched mark. It stays a
  library item, not a Live TV channel.
- **Who fetches it**: the server by default, through the read proxy for
  the transcoder and relayed to the player for direct play, so the address
  never reaches a device. Where the library lets players fetch directly
  ([catalog.md](catalog.md#libraries)), a direct play gives the address
  itself as `url`, with the relay as `fallback_url`; the web client also
  needs the remote to allow cross-site requests, and falls back when it
  doesn't. An address with headers is always fetched by the server.
- **Redirects** are followed within the outside client's rules; an
  address that expires or starts failing answers `unavailable` ("This
  link no longer works") and the next copy is tried, as for any copy that
  fails to start. The server never looks for another address on its own.
- **Bandwidth**: fetched by the server, a stream costs its bandwidth twice
  (in and out); the dashboard counts it as its own kind, and Automatic
  treats a slow remote as it treats a slow network.
- **Not downloaded**: there's no original on the server, so these copies
  aren't offered for download ([Downloads](#downloads)).
- **Through a pairing**: a source server's `.strm` copies are shared like
  any others and streamed through grants; the address never leaves the
  source server.
- **The path is shown**: the player's details say "From an address
  (example.com)", host only.

## Progress and markers

- **Resume and watched**: the catalog's rules
  ([catalog.md](catalog.md#peoples-data)): watched at 90 % or past the
  credits marker, once for each viewing; a resume point after the first
  minute, until watched, and a rewatch's after that.
  For a copy of several parts, positions are in the whole copy: stopped
  ten minutes into its second part, it resumes there, on any player.
- **Markers**: intro and credits, from chapters where they're named, from
  audio fingerprints shared by a show's episodes (the transcoder's, not
  built yet), from Plex's when moving in
  ([moving-in.md](moving-in.md#the-librarys-care)), or set by the owner
  (not built yet). For each kind a file gives the first source that has
  one in the file: the owner's, its chapters', Plex's, the
  fingerprints'. A video's chapter counts by its name alone, in any case
  and punctuation: "Intro", "Opening Credits", "Opening Titles", "Opening
  Theme", "Title Sequence", "Main Titles" or "Theme Song" is an intro;
  "Credits", "End Credits", "Ending Credits", "Closing Credits", "End
  Titles" or "Outro" is the credits. Names a scene may have ("Opening", "Ending",
  "Introduction") aren't taken, nor a book's chapters. A copy of several
  parts gives each part's moved to where the part starts in the copy (a
  part plays its file whole, so its markers are the file's); past a part
  of unknown length, none. The
  decision gives them (`markers`), with the copy's chapters
  (`chapters`, 500 at most); players offer "Skip intro" in the intro and
  "Next episode" at the credits. Skip intro shows by itself for the first
  8 seconds after the intro is entered, then only with the player's
  controls; entering it again gives a fresh 8 seconds, a seek inside it
  doesn't ([web.md](web.md#the-player)).
- **The credits** that mark the end are the last credits marker's start,
  where it's in the copy's second half: one earlier is a cold open's or
  a mistake. Watched, Up next and autoplay come from there; a copy without
  one keeps 90 % and 30 seconds before the end.
- **Ad breaks**: markers of their own on recordings, under consideration
  ([below](#ad-breaks)). Players offer "Skip ad break" at each; a profile
  can choose to skip them without asking (off by default).
- **Up next**: at the credits marker (else 30 seconds before the end, and
  never later than that, so its count has time to run) the
  report's answer names what plays next, from the queue: what was added
  by hand, else the show's next episode by its order
  ([The queue](#the-queue)); players count down 10 seconds before playing
  it, with the choice to stay, and playing it is a new request with
  `replaces`.
- **Chapters** with their pictures, and **seek previews** as sprite sheets
  (`previews`), made in the background for each file once, by fingerprint
  ([scanning.md](scanning.md#seek-previews)). The play answer's
  `previews` is `null` until they're made, then `{width, height,
  interval_ms, columns, rows, count, sheets}`: one thumbnail's pixels,
  the time between thumbnails, a sheet's columns and rows, how many
  thumbnails in all (thumbnail `k` shows `k × interval_ms`, left to right
  and top to bottom across the sheets), and the sheets' keyed addresses
  in order ([api.md](api.md#media-addresses)). A file that couldn't be read
  to its end has fewer sheets than `count` fills: a time whose sheet isn't
  there has no picture. A copy of several parts
  gets `null` for now: joining its parts' sets isn't built.
- **Previews made while it plays**: when a file's previews are made, the
  sessions playing it get `previews_ready` on the event stream with the
  session and its `previews`
  ([api.md](api.md#events)), so a title opened and played at once gains
  its pictures partway, without asking again. Nothing is announced: the
  seek bar's preview simply has a picture from then on.

### Ad breaks

Under consideration ([PLAN.md](../PLAN.md#under-consideration)); the design
is in [considered/ad-breaks.md](considered/ad-breaks.md). In short: breaks
in recordings found from the transcoder's measurements and marked as
`Commercial` markers to skip, never cut.

## The queue

What plays after this. Built with phase 1b2 (Shows), for films and
episodes, on the server and in the web client; tracks join it with
music. One queue per playback
session, held by the server, so the player, a remote, a cast and an app
all see and change the same one.

- **What it holds**: films and episodes, mixed. A film after an episode,
  or an episode of another show, is how a household actually watches,
  and both play the same way on the same players. Tracks, from the music
  phase, make a queue of their own kind: a queue is video or audio, never
  both, since a track would play over a dark screen and a speaker can't
  play a film. Adding the other kind is refused (`queue_kind`), and the
  client offers to play it now instead, which starts a new queue. Titles
  of both kinds sent to play together (Jellyfin's `PlayNow` and
  `PlayShuffle`) go each in their own kind's queue: the first one's plays
  now, and the other's waits for the next title of its kind played on that
  device, as long as a queue left does (Ends, below), and is then picked up
  without saying so. Extras, trailers, audiobooks and Live TV channels are
  never queued: extras and trailers play on their own, a book is never cut
  short (Music), and a channel doesn't end. An episode still to air can't be added.
- **Entries**: each has its own id, so the same title can be in twice,
  and moves and removals name the entry, never a place in the list, which
  two remotes could see differently. An entry keeps who added it (the
  profile and the device's name) for the queue's view.
- **Two parts**: what plays now, then the entries added by hand (**Up
  next**), then what follows from where it was started (its **source**).
  Entries added by hand always go before the source: someone who asks for
  a film next means next, not after the show runs out. Once they've played,
  the source carries on. A list played shuffled, or in another order than
  its own, has no source: its titles go in Up next, and each entry keeps
  whether a list put it there or a person did (`from_list`).
- **The source** is the show, playlist or collection the session was
  started from, or none (a film played from its page). An episode played
  with nothing named is played from its show, so its next one follows
  wherever it was started: a client that names nothing, an address opened
  again once the queue has gone, a title sent to a player from an app. Not
  while a list's titles wait in Up next (as the first of several shuffled
  plays, say), nor in a Jellyfin app's own queue, which finds the next itself. For
  a show it's
  the next episode by [Next up](catalog.md#next-up)'s rules from the last
  of its episodes played (from a special, the next special), worked out
  when it's reached, so an episode of
  that show added by hand and played moves the show on past it; an
  episode already in Up next is skipped. For a playlist or a collection,
  the item after the last of its items played, in its order; a whole show
  in it is the show's next episode for the profile (what its Play plays),
  and once that plays it carries on after the show, so each show in it
  gives one episode in turn. The queue's
  view shows the source's next three: for a show, the next by Next up's
  rules from the episode last played, then on in order, seen episodes
  passed over unless it's going through the show again (the episode
  last played seen before its play began, even in the first minute,
  before the play keeps a place), and from a special each next special, seen
  or not. Started from the show on none of its episodes, it goes on
  from the show's place. Starting the session again from
  something else (Play on another page) changes the source and keeps Up
  next, so a queue built by hand isn't lost to one Play. Only Play on a
  playlist or a collection takes out what a list shuffled before it left
  there, as another shuffle would. An extra or a
  trailer changes neither: nothing plays after it on its own, and the next
  title from the queue, or the title it interrupted played again, goes on
  with the same show or list.
- **Two episodes in [one file](catalog.md#copies)** play it once. In a
  show, a season, a playlist or a collection, the one right after the other
  is passed over, whichever comes first; the same title twice, or the two
  apart, play where they're put. In an order nobody chose (shuffled, or a
  list played sorted another way) the file plays once wherever they come.
  Before it plays, two are in one file when every copy of the first the
  profile sees holds the second, though that may have a file of its own
  too. As it plays, the copy playing says: the source then passes over what
  else is in it, and Up next loses it from where the one playing was and
  from its front, and from anywhere a list or Shuffle put it that nobody
  moved it from. It comes back if the title goes on from another of its
  files. One put in Up next while its file plays stays where it's put.
  Finishing the file marks both, the one passed over too. A Jellyfin app
  that keeps its own list is sent all of it.
- **Actions**: **Play next** puts titles at the front of Up next, in the
  order given; **Add to queue** puts them at its end. **Remove** takes out
  one entry; **Move** puts one after another entry, or first; **Clear**
  empties Up next (the source stays: turning autoplay off, or Stay, is
  how a show stops); **Shuffle** puts Up next in a random order, once (it
  isn't a mode that stays on). **Play now** on an entry plays it at once,
  and the entries before it stay. **Play shuffled** (Jellyfin's
  `PlayShuffle`, below) replaces the queue: the titles in a random order,
  the first playing now, and no source. Tracks over a queue of films, or
  the other way round, start a new queue.
- **What a title adds**: a film or an episode, itself. A show, its next
  episode (what its Play would play: its episode part way, its next, or
  its first). A season, a playlist or a collection, its items, in order,
  up to 100 at a time: aired episodes with a copy here, and only what the
  profile sees; a whole show in a playlist or a collection, its next
  episode, as a show added alone. For Play shuffled, a show is all its
  episodes here, seen ones and specials too, and of more than 100 titles
  any 100 are picked. A show or a season with nothing to play
  is refused alone, and passed over among other titles (a list played in
  another order puts its shows in Up next so).
- **Autoplay**: at the credits marker (else 30 seconds before the end),
  the report's answer names what plays next: Up next's first entry, else
  the source's next. Players count down 10 seconds, with Play now and
  Stay; playing it is a new request with `replaces` and the `entry`, so
  the place and the queue carry on. Stay plays nothing more this time;
  the queue is kept. With autoplay off, the player offers what's next and
  waits. Autoplay is the profile's, on by default (`autoplay` in the
  profile's `playing`, `PATCH /api/v1/profiles/{id}` as its appearance
  is, and refused `playing_not_yours` from any other profile), changed
  in the player's queue view, in Account → Profile and in Jellyfin's apps
  ([jellyfin.md](jellyfin.md#settings-apps-save)). After three titles
  in a row have played on their own with nothing touched (no key, tap,
  remote command or report of a pause), the fourth waits for a press:
  "Still watching?", so a queue doesn't play to an empty room all night.
- **Where an entry starts**: asked for with no `start_ms`, however the
  queue came to it (on its own, by Next or a jump, from another player's
  remote), at its resume point. An episode seen before, stopped part way
  through again before another of its show was finished, begins from its
  start, as its show's Play begins it
  ([catalog.md](catalog.md#next-up)); the title played before it counts as
  finished once it's past its end, written or not. The old place goes as
  that play is kept, as it does whenever one starts over; until then the
  episode's own row resumes it. A download played instead starts as the
  stream would ([web.md](web.md#offline-downloads)). One played already and asked for
  again (a reload) resumes, or in its first minute begins again.
- **Ends**: playing the queue's last title to its end with no source
  ends the session as now. A session that ends any other way (stopped,
  closed, 90 seconds without a report) leaves its queue with the device
  for the profile for 15 minutes, as long as the session is remembered:
  the device's next session for that profile picks it up, so a reload, a
  crash or a closed tab loses nothing, and its player says so once
  ("Your queue from earlier is still here: 3 up next.", with Show it and
  Clear it). After that it's forgotten. Queues are kept
  in memory, like sessions, so a restart forgets them; a queue is a list
  for this evening, not something to keep; that's a playlist, and Up
  next can be saved as one, in its order, leaving the queue as it is
  ([DESIGN.md](../DESIGN.md#adding-to-a-playlist)).

- **Moving**: a session's queue goes with it when the session is
  replaced (the next title, a track or quality change, a step of
  Automatic), when what plays in a browser is moved to a cast device
  ([web.md](web.md#casting-and-remote-control)), and when a player
  starts [synchronized playback](#synchronized-playback). The group uses
  that player's queue. A cast takes its queue only once it plays.
  Until then the queue stays with the session that has it. A cast that
  never plays leaves it there.
- **Who may change it**: the session's own profile, from the player
  itself, any remote of that profile ([api.md](api.md#remote-control)),
  and a Jellyfin app of that profile through `/Sessions`. Another profile
  of the account is refused `other_profile` (403), as the remote's other
  commands are until switching a player's profile is built. An administrator sees the queue
  in Activity's session and may remove entries or clear it, as they may
  stop a session, but never adds or moves: they step in, they don't
  choose what someone watches ([web.md](web.md#activity)). They reach it
  by Stop's rules: with administration confirmed recently
  ([accounts.md](accounts.md#confirming-for-administration)), or
  `confirmation_required` (403), asked before the session is looked up;
  then only a session Activity shows them, so an account holding an
  administrator (the owner's among them) is reached only by its own
  account and the owner. A session they don't see answers as not there
  (404). Removing and clearing count as using administration, which keeps
  it confirmed; reading the queue, which Activity asks for again every
  few seconds, doesn't.
- **Limits**: every title added is checked against the session's
  profile, not the sender's: a profile can't queue what it can't see,
  and a remote of another account never reaches it. A title the profile
  stops seeing once queued (a limit changed, a library removed) is left
  out of the queue's view at once and skipped when reached, never named.
  A Kids profile's queue holds only what Kids sees, whoever adds to it.
- **Jellyfin apps keep their own**: an app plays its own list and doesn't
  ask the server what's next, so its queue isn't the server's. The server
  passes `PlayNext`, `PlayLast` and `PlayShuffle` to an app that listed
  `PlayNext` ([jellyfin.md](jellyfin.md#sessions-and-remote-control)), and
  shows the queue it reports (`NowPlayingQueue` in its progress reports)
  without Remove, Move or Clear, which Jellyfin can't send it.

The API, in the shape of the other routes, for a session the caller may
change (its `queue` field in the remote's target state says which session
plays):

```
GET    /api/v1/playback/{session}/queue                  → Queue
POST   /api/v1/playback/{session}/queue                  { works: Id[], at: "next" | "last" | "then", from_list?: number[], version?: number, place?: { after?: Id | null, before?: Id | null } } → Queue   // from_list: the places in works, from 0, of those Undo puts back as a list's, taken out of the queue at `version`; place: where Undo puts back a title removed, by the entries it was between (null: it was first, or last)
POST   /api/v1/playback/{session}/queue/shuffle          → Queue
POST   /api/v1/playback/{session}/queue/{entry}/move     { after: Id | null } → Queue   // null: first
DELETE /api/v1/playback/{session}/queue/{entry}          → Queue
DELETE /api/v1/playback/{session}/queue                  → Queue   // clears Up next
```

```ts
{
  session: Id;
  version: number;                // goes up with each change
  kind: "video" | "audio";
  now: Entry | null;
  next: Entry[];                  // Up next, in order
  source: { kind: "show" | "playlist" | "collection"; id: Id; title: string;
            next: Entry[] } | null; // its next three; a built-in collection's
                                    // title in the asker's language
  held_by: "server" | "app";      // "app": a Jellyfin app's own, read only
  autoplay: boolean;              // the session's profile's
}
// Entry: { id, work, kind: "film" | "episode", title, show?, season?, episode?,
//          duration_ms, added_by?: { profile: Id; device: string },
//          from_list?: true }   // a list's, not added by hand
```

- A change sent to a session another took over from (another quality, a
  step of Automatic, a move, the next title) is made to the queue that one
  has now, and the answer's `session` says which. The titles sent to follow
  a list's first one (`then`) aren't, as another title may play there:
  they answer `not_found`, as reading the queue does.
- Undo (`from_list` with `version`) leaves out a list's titles once another
  list has been played since, as that one took their place. What was added
  by hand goes back all the same. With nothing to put back, it answers
  `conflict` with the queue as it is.
- Undo of one title removed puts it back where it was in the same change
  (`place`, with `at: "last"` only): after the entry it followed, else
  before the one that followed it, else last, where neither is in Up next
  any more. It's all done or none of it: refused for now, Undo stays.
- While the profile's limits can't be read, no change is made: each
  answers `unavailable`, as reading the queue and saving it as a playlist
  do.
- A play request takes `entry` with `replaces`: the entry leaves Up next
  and plays (`POST /api/v1/play`, [Asking to play](#asking-to-play)). It
  names its source with `from` (a session started from a collection's, a
  playlist's or a show's page; an episode with none named is played from its
  show), `autoplayed` when autoplay played it, and
  `queue_from` with the session whose queue it takes when what plays
  moves to another player (a cast: `POST /api/v1/cast` takes it too). Only
  the same profile's queue moves. Another browser or a Bosh player, told
  `queue_from` with a remote's Play, asks for its own stream with it. A
  Jellyfin app keeps its own queue, so it's sent the titles after the one that
  moves, up to 100, unless that's an extra, and what it was sent of the queue
  here is let go once the app plays the title, if it hasn't changed since. A
  remote's Play command takes `from` too, for a player or a cast device it's
  sent to (Play from a playlist while casting), and `then`, up to
  100 titles that go in Up next once it plays (a list shuffled, or in
  another order than its own, while casting): the player adds them, a cast
  device's are added by the server within the caster's limits, in the same
  step as the device takes the queue, so they go along with a title moved on
  as soon as it plays there, and a
  Jellyfin app is sent them for its own queue. A
  player that doesn't know `then` plays the title alone. Its
  decision says `queue_kept` when it picked up its device's queue from
  earlier, for the player to say so once; a play of one of that queue's
  entries knows it, and isn't told.
- **What follows a list's first title** (shuffled, or in another order than
  its own) goes last in Up next, in place of the source, also when that
  title was playing already: the list it was played from doesn't come back
  after. It also takes the place of what's left of the last list played so,
  wherever its entries were moved, so shuffling twice queues each title
  once, and so does Play on a playlist or a collection in its own order,
  which leaves nothing of a shuffled one behind. Play on a show or on a film
  alone leaves both. What was added by hand stays, in its order, before the
  new titles.
  An entry is still its list's after a reload, in a queue picked up from
  earlier, on a player it moved to, and once taken out and put back by
  Undo. What can't be queued is left out and the rest go in, and Up next
  takes as many as it has room for. The web client adds them with
  `at: "then"`, once the title plays; refused as the stream changes
  (another quality, say), it sends them again to the one that takes over. When the title is
  the one its player or its cast device plays now, for the same profile, it
  plays on where it is, paused or not, and only what follows changes. It
  starts again where a place, a copy or tracks were chosen, or where
  something else was starting on the device. A play sent to another player
  carries an empty `then` where nothing follows, so the list before goes
  there too; left out, the title isn't played from such a list.
- A report's answer names what plays next from the credits (else 30
  seconds before the end, never later): `next: { entry, from_source,
  autoplay, count_s, still_watching }`, with `autoplay` false where the
  profile's is off or Still watching? waits. A report says `touched` when
  someone pressed a key or tapped since the last one the server took; a pause counts too, and
  so does a remote's command, the server's or a Jellyfin app's. The same
  title played again (a step, a track change, a move, a reload) keeps the
  source; the run of titles autoplayed goes on only through a hand-over
  (a replace, or a session named within 30 seconds of its end), and a
  queue picked up from earlier starts it again.
- A title of a kind never queued answers `not_supported` (422), unless it
  comes inside a collection or playlist, which skips it, or with
  `at: "then"`; more than 100
  ids in one add answer `bad_request`; an add that doesn't fit answers
  `queue_full` and adds none of it; more than 10 changes a second by a
  profile answer `too_many_requests`.
- A Play next or Add to queue from a Jellyfin app to a player playing
  nothing makes a queue for the device, which its next session for that
  profile picks up without saying so. A cast device has no queue of its
  own until it plays, and no autoplay: it can't be told what's next.
- The remote socket's target state carries `queue`: the `session`, the
  `version`, how many are in Up next and the first of them, so a remote's
  bar says what's next without asking; a client asks for the whole queue
  when the `version` moves and its view is open. Each change sends the
  target's state again ([api.md](api.md#remote-control)).
- Changes are idempotent where they can be: removing an entry already
  gone answers the queue as it is, and a move after an entry that's gone
  answers `conflict` with the queue, for the client to show it again.

## Synchronized playback

The server saves and lists device groups and runs [synchronized
sessions](api.md#synchronized-sessions) for on-demand video. The
[web client](web.md#casting-and-remote-control) lets people choose
players, save groups and control a session and its queue. Each browser
player follows the server's plans. The server acts for each Apple TV
over AirPlay. A remote player must opt in to timing support. A saved
selection alone never starts individual plays. Jellyfin remotes can
control [saved group players](jellyfin.md#saved-group-players).

Several devices of one account play one title at the same moment: a
laptop and a TV in different rooms, a phone beside a screen, or two
profiles of a household on their own devices. [Jellyfin
SyncPlay](jellyfin.md#syncplay) lets an app [join a running play](#joining-a-running-play)
from its own menu, including playback on a single browser or Apple
TV. Support in the native apps follows in phase 6.

A **device group** is a saved selection of devices. A **synchronized session**
keeps the active players in sync. A [**watch party**](#watch-parties)
would let people on different accounts share a timeline by invitation.

**What can join**: the account's Bosh web players. The [Apple TV
experiment](#household-playback-on-apple-tvs-and-browsers) adds compatible
Apple TVs over AirPlay. Google Cast, DLNA and other AirPlay devices can't
join, since Bosh can't yet hold their players to a shared clock.
[Live TV groups](#live-tv-groups) also need a common HLS output.

### Live TV groups

A saved selection or a one-time selection can watch a channel on the
same profile. The server checks all selected players before sending any
plans. Each player has a [viewer and private stream](live.md#tuning).
No play queue, catalog reservation, resume point, SyncPlay offer or
independent fallback starts for a channel.

The group clock measures media time in the shared output. It starts
six seconds behind the end of the completed segments, once that
much media exists. Readiness, the scheduled release, the hold on a
stall and the 20 ms spread goal are the same as for a title.

When exactly two Apple TVs play a live channel, show **In sync** if
their reported positions stay within 20 ms of each other for three
seconds. Both must keep reporting at normal speed and stay within
100 ms of the shared clock. Compare fresh readings at a common instant.
Restart the three seconds when a reading expires, either player
changes speed, or someone pauses or seeks. This comparison never moves the shared clock.

[AirPlay](casting.md#live-tv) checks playhead motion before treating
an empty live buffer as a stall. A live browser aims to close small
gaps in half a second, still within 5% of normal speed. Leave 1 ms for rounding
by correcting outside 9 ms. At normal speed, take extra readings every
150 ms for the first two seconds after release. Report every 100 ms
during correction. The clock never estimates speaker or broadcast delay.
On a copied stream with widely spaced keyframes, the completed end
can jump by several seconds. The live label can change between updates
and a segment longer than the delay can cause a group hold.

Pause and seek hold the whole group. Back to live resumes at the common
delay. Once the oldest segment starts moving, allow three seconds at
that end for a seek and release. If a paused point expires, move all
players forward together. A late join loads its own view of the same
output and prepares at the group's position. A lost browser leaves.
Reopen Bosh there and add it again. A replacement output needs a fresh
start even if its segment numbers look familiar.

Channel changes run in order. Recheck the new channel, selection and
limits before releasing the old viewers to free a provider connection.
A channel change cannot replace a newer play, even on a retry after a
TV leaves.
A failed tune after release ends the session and tells the remaining
browsers the channel stopped. Stop and a canceled request cannot bring
back the retired viewers. Repeating Pause or Resume in the same state
leaves the schedule alone.

### Saved device groups

The [group API](api.md#saved-device-groups) saves 2 to 10 devices under
a name unique to the account, ignoring case and surrounding spaces.
The trimmed name has 1 to 40 characters and no control characters.
Each account can save up to 500 groups.
The server offers reachable Bosh browsers that accept Play and Apple
TVs in the cast menu with a usable pairing or open access. It keeps
a TV while a cast starts or plays, even after the last discovery
expires. It never contacts a device to list or save groups. A browser
on another profile is visible but unavailable while the remote can't
reach it. Losing permission to see TVs hides their names and ids. A TV
that needs pairing again stays in the group as unavailable. Availability
says nothing about timing support or whether a title will play.

In **Casting**, choose **Select multiple** and pick 2 to 10 devices.
Use them for one session or choose **Save group** and give the group a
name. Saving alone starts nothing. Each account keeps its own named
groups on the server. Under **Device groups**, choose a group to use
it or **Edit** to rename it, change its devices or delete it.

- A saved group holds device identities. A browser's tabs count once,
  including the browser that creates the group. On another computer the
  group still points to that original browser. Renaming a device keeps
  its membership. Replacing one with another of the same name doesn't.
  A device can belong to several saved groups.
- Check access whenever listing or using a group, using a one-time
  selection, adding a device to a session or letting one rejoin. Each
  browser must belong to the account. For each TV the usual [casting
  rules](casting.md#who-may-cast) apply, including pairing and the account
  being marked home. Saving a group grants no rights. Withhold the names and playback details of targets
  the caller can't see. When such a caller edits a group, keep and count
  its hidden members without naming them. List an unreachable member as
  unavailable and keep it in the saved group.
- Any profile of the account may use its groups. Only a profile with no
  [limit](accounts.md#limits) on what it sees may save, edit or delete
  one, since the household shares them. The server refuses the rest, and the client doesn't offer
  them. A limited profile can still select several devices for one session.
- Selecting a group sets where Play goes, just like selecting a device.
  If some members are unavailable, show which can play and let the person
  confirm the available selection, even if only one remains. With none
  available, keep the previous destination and offer to edit the group,
  to a profile that may.
  A skipped device coming online later never starts playing on its own.
- At Play, copy the chosen members into a session. Only this session
  owns the queue, playback position and sound choices. Editing or
  deleting a saved group has no effect on a running session. Deleting
  one clears it as a future destination. A one-time choice expires when
  the session ends or another destination is chosen.

### Playing devices

- **Membership** is visible under Now playing. Add a device at the
  current place, or remove it and stop playback there. Keep the others
  playing or paused as they were. An account's player can also join from
  its own menu. A device plays in at most one session at a time. If an
  existing play is replaced, the [usual handoff](casting.md#casting-a-title)
  applies. An idle browser can join a paused session once it has loaded
  the movie or episode. A browser replacing another title must play the
  new one before it counts as ready for a swap. A browser watching a
  local live channel declines a paused join to keep the channel playing.
  The account's own Stop ends playback for all members. None of these actions
  changes a saved group. A session can include up to 10 devices.
- **Profiles**: a group's players can be on different profiles of the
  account. Each plays as its own profile, with its own access and limits,
  as playing would: a player whose profile can't see the work answers
  `not_found` and stays out, and when the group moves to a work a profile
  can't see, that profile's players leave the group, told only that the
  next title won't play for them. A TV has no profile, so it plays as the
  one that added it, checked the same way.
- **Who sees and changes a session**: the casting rule on [what a device
  plays](casting.md#who-may-cast) covers a session and every device in it.
  A profile that can't see the title also can't skip or add devices.
  Another home account sees only a TV it shares, never the other
  devices or the group's name. Its Stop takes that TV out of the session,
  and the others play on.
- **Each player plays as usual**: its own copy, tracks, quality and
  Automatic steps, from its own device's profile. The group shares only
  the title, the place, playing or paused, and what comes next.
- **Progress is written once per profile**: the group's place is that
  profile's resume point and watched state, written as one session's
  would be, however many of its devices are in the group, so their
  reports never race.
- **Streams**: a profile's devices in one group count as one stream
  against its limit. The server counts each [shared video
  conversion](#shared-video-conversions) once, even across profiles.
- **Sound** can play in every room. Each device keeps its volume and
  mute setting. Offer mute and unmute for each player that supports
  them. If a browser blocks sound, offer to turn it on there. For a TV
  that controls its own sound, say so. Never raise the volume or
  override a local mute when a device joins.
- **Control**: any player in the group, or any remote of the account whose
  profile can see the title, can play, pause, seek and move to the next
  title. The group has one queue,
  the one its first player had ([The queue](#the-queue)). A group of one
  profile's players is changed as any queue is. In a group of several
  profiles, only the first player's profile and its remotes change it
  (the others still play, pause and seek), and a title is added only if
  every profile in the group can see it: otherwise it's refused
  (`not_found`), named to no one.
- **Changing the selection** leaves each device on its previous play
  until it confirms the new one, where the limits allow both. A failed
  attempt returns to that play. A newer choice cancels an unconfirmed
  attempt. A disconnected device gives up both plans on that connection.
  The first device brings its queue when the original players move
  together. Anyone staying or returning keeps Up next at the source.
  If the original players split among new groups, the earliest selection
  still playing with an original player keeps Up next. A later addition
  can continue the list if all the originals leave. A pending addition
  cannot claim it or prevent the original players moving together.
  A player already using a stream keeps its place at the stream
  limit until it moves or leaves. A new join cannot give up another
  play to make room for a peer. If several groups combine, each
  group's remaining players keep their own list.
  For the same title, each profile's History follows its continuing
  group as soon as one of its players confirms. An earlier selection
  playing a different title cannot take that record. A player who
  splits off and plays separately writes a separate record. Keep that
  record even if the other play ends later.
- **Keeping together**: the server holds the group's clock. Each player
  measures its offset from the server's clock (`GET /api/v1/time`, a few
  samples, the one with the shortest round trip) and is told "play from P
  at server time T", with T far enough ahead (at least 500 ms, more where a
  player's reports show more delay) for every player to be ready. On play,
  a seek or a change to the selection from Casting, the group waits
  for every player to say it's ready,
  up to 10 seconds, then plays without the late ones, which catch up when
  they're ready. A player that buffers mid-play holds the group up to 10
  seconds, then is left to catch up. When a player [joins a running play](#joining-a-running-play), only the newcomer prepares.
- **Drift**: compare each measured position with the clock at the time
  of the reading. The difference gives the player's offset at any common
  instant while it stays at normal speed. Compare the earliest and latest
  fresh offsets. Ignore players that are still preparing, changing speed
  or being replaced, and progress without a sample time.
  Aim between the other players, within 5 ms of the clock. Correct a
  large or common error toward the clock itself. For small opposing
  errors, prefer the player that loses less time changing speed. Skip
  a change that would cost more than the gap when the room is already
  within 20 ms. After three seconds of play on a pair of live TVs,
  keep skipping such a change even if a TV moves more than 20 ms from
  the clock, provided both have fresh readings at normal speed within
  100 ms of the clock. Skipping a correction alone cannot establish sync.
- A browser measures motion after play, resume, seeking and changes of
  speed. It uses three consistent readings at one speed. It keeps the
  last five delays of each kind for up to 30 minutes in the same tab,
  device and profile. A new tab starts without compensation. Use the
  median only while the delays differ by less than 40 ms. Reserve time
  for the slowest recent clock request. Skip learning on a late release
  that needs a seek. Allow up to a second for motion to settle at
  normal speed before asking for a speed change. Report stalls and
  gaps of two seconds or more immediately.
- On a settled browser reading, correct a gap over 100 ms immediately.
  After the first quarter second, correct a gap over 20 ms or two
  readings over 10 ms on the same side. Change speed by at most 5%.
  Return to normal within 5 ms of the aim or on crossing it, after a
  second if the browser ignores the rate, and always by 45 seconds.
  An expired reading ends a correction. Drop that attempt from the
  count only if reports stopped arriving for over two seconds.
  After two attempts wait for three seconds in sync, a new plan or
  another stream before changing speed again. At two seconds or more
  of drift, seek. Never move the other players' clock.
- **Ends** when its last player leaves, or after 15 minutes paused with
  no one playing. A player whose session ends leaves the group.
- **API**: Manage saved groups under `/api/v1/playback/groups`. Start a
  session with `POST /api/v1/playback/synchronized-sessions`. To join or
  leave, send the [action](api.md#synchronized-sessions) to
  `POST /api/v1/playback/synchronized-sessions/{id}`. The remote socket
  carries commands, timing and status ([api.md](api.md#remote-control)).

The server uses the longest reported startup delay plus 100 ms, with
a lead of 500 ms to 5 seconds. The first ready player in selection
order sets the duration and file for the group from its actual copy.
If that changes the resume point, the players prepare again. A late
player catches up on its own until it reports playback. The server
accepts position readings up to two seconds old and allows a clock
estimate up to 100 ms ahead. It reports the group in sync after
three seconds of fresh readings at normal speed within 10 ms of the
clock on every device. [Two Apple TVs playing a live channel](#live-tv-groups)
can also establish sync with each other. A silent player leaves after
90 seconds. Closing the socket or switching profiles
ends that membership. The [attachment](api.md#attaching-to-a-running-browser)
allows a brief socket interruption on the original browser. Rejoining
after membership ends requires an explicit choice.

### Shared video conversions

A browser, a synchronized AirPlay player and a joined Jellyfin app
can use one video conversion in the same session. Each first passes
its own profile's checks and chooses its copy, tracks and quality as
usual. Bosh compares the source files and the output requested for
every part, including the sound, subtitles drawn into the picture,
segment format and available video sizes. Text sent beside the
picture may differ. A direct play needs no conversion. A remux or
audio conversion still has its own stream. If a requested remux needs
video encoding after all, matching players share that conversion.

- A player joining later starts at the group's position. It can use a
  conversion the first player started before the group formed. Neither
  another group nor a repeat of the same queue item inherits it.
- Matching requests arriving together start one conversion. It counts
  once from startup against the server's stream and video limits, as
  one stream even for a [copy of several parts](#streams). The
  transcoder also limits running processes, including those started
  later by a seek. Keeping a different conversion running during a
  handoff still uses its slot.
- When a player tries another copy and there is no room, a peer
  may still be starting a copy the player already tried. Wait once
  for those starts in the same group and queue entry to finish,
  then check again for a matching conversion or a free slot.
- With Automatic, two players may choose different sizes from the
  same stream. Each active size needs a conversion slot. If there is
  no room for another, that size is unavailable and the current one
  keeps playing. When players converge on one size or leave, the
  unused encoder stops. A profile still counts one group stream.
- Each player gets its own key. A quality or track change can move it
  to another conversion. Ending a stream, canceling an encoding or
  losing access ends only that player's use of the conversion. After
  the last player leaves, the server deletes the jobs and segments.
- A lost job makes the player ask to play again. Bosh stops offering
  a failed conversion to new players. A retry needs room for a new
  conversion while other players are still using the old one. The
  [transcoder](../docs/TRANSCODER.md#shared-readers) keeps recent
  segments and checks the end of the picture separately for each reader.

### Joining a running play

**Phase 1e.** The server accepts joins through Jellyfin SyncPlay.
A person watching a movie on a TV can open
a compatible app on another device, choose the TV and start watching at the
same place. The TV keeps playing. Joining adds the device making the
request. Casting or remote control directs playback to another device.

Bosh's coordinator lists what a signed-in player can join, accepts the
selection and manages membership. [Jellyfin SyncPlay](syncplay.md)
uses this first. Later, [Bosh web players](api.md#joining-from-a-browser)
and native apps can use the same operations through their own APIs.
Each API authenticates the caller and translates requests, plans and
reports. The coordinator owns permissions, session identity, timing,
the queue and progress across all clients.

The shared interface lets a player list offers, join one, follow
plans, report playback, control its session and leave. A successful
join returns a membership tied to that connection. Use it for all
subsequent operations. Send plan changes to every affected player
regardless of which client issued the command. Disconnecting ends
membership except for a [brief interruption on the original browser](api.md#attaching-to-a-running-browser).
Discard late reports from the old connection even after a rejoin.

#### Finding playback

The first release offers manual joins to the profile that started
playback on the same account. Other profiles keep their existing
[controls](#playing-devices). Another home account sharing a TV
sees no offer for that play.

| Playing in Bosh | What the joining player sees |
| --- | --- |
| One browser that can [attach to its current play](api.md#attaching-to-a-running-browser) | The playing browser's name |
| One compatible Apple TV playing a Bosh AirPlay cast | The TV's name |
| A running saved group, even with one confirmed player | The group's name when the session started |
| A running one-time selection | A name based on the first visible player and the number of others |
| An idle saved group or an offline device | Nothing |
| An ordinary Jellyfin stream, another sender's cast, live TV, music or an offline download | Nothing |

- Return one offer per running play, with an opaque identifier, a
  display name and the current state. Keep the id through the first
  join. Retire it when playback ends or moves to another queue entry,
  even a repeat of the same title. Existing memberships survive a
  queue advance. Suppress individual entries for
  members of a session. Two independent plays of the same movie stay
  separate. Disambiguate duplicate names with a visible device name
  or an ordinal. Editing or deleting a saved group leaves its running
  session joinable.
- Offer only advancing on-demand video with confirmed starting players,
  a title the newcomer can play and room under the
  [ten-device limit](api.md#synchronized-sessions). Exclude a device's
  own play, unresolved handoffs, title changes and pending remote starts.
  A paused session keeps its members and controls. New offers resume
  with playback. Listing never reserves a stream, creates a session,
  contacts a receiver or changes the queue.
- Check profile access, playback limits and [TV permissions](casting.md#who-may-cast)
  on listing, join, control and each title change. Withhold the whole
  offer if its identity or access can't be verified. Recheck before
  sending updates. Hide other profiles' activity, hidden device names,
  addresses, stream keys and other players' tickets. Losing home
  access while a TV participates blocks further control as in Bosh.
  Leave remains available.

#### Joining without interrupting playback

1. **Select.** Recheck the play, current queue entry and source
   connection the caller saw. A stale selection must never join a
   replacement, even on the same device playing the same movie.
   Restarting the server restores saved groups only.
2. **Reserve.** Bind the authenticated account, profile, device and
   exact player connection to one pending member. A device id alone
   grants no control. Retrying the same join returns that membership.
   Refuse a conflicting join until the player leaves. Count pending
   joins toward capacity. Two simultaneous first joins, even through
   different APIs, create at most one session and one queue.
3. **Keep the source.** For an ordinary play, verify the live playback,
   copy, owner and device together. Get a fresh timed reading from
   the playing tab or the existing AirPlay connection. If the source
   stops, stalls, seeks or changes before transfer, sample again or
   refuse the join. Transfer the stream, ordered queue, responsibility
   for saving progress and stream accounting together. Keep the same
   browser media element or AirPlay connection and loaded item.
   Joining never pauses, seeks, reloads or restarts the source.
   An existing group keeps its clock and original members.
4. **Prepare only the newcomer.** Use its own copy, quality and tracks.
   Give it the position projected for a future start on the shared
   clock. While pending it can report readiness or leave but cannot
   control the source. Confirm on its own playing report for the
   current plan. If the group pauses during preparation, cancel the
   scheduled start and apply the [paused join rules](api.md#synchronized-sessions).
   An idle player can confirm with Ready at the paused position.
   Allow ten seconds to prepare and reach the scheduled start.
   Players with sparse progress reports have a separate, bounded
   [confirmation window](syncplay.md#keeping-time) after release.
   A failed load, disconnect or missed deadline releases only that
   reservation. If the last confirmed player leaves before
   the newcomer starts, cancel the pending join.
5. **Continue or leave.** Follow the [shared queue and progress rules](#playing-devices).
   Each profile consumes one stream allowance and writes one History
   row and resume point. Each conversion counts separately. A retry,
   track switch or late report cannot start an independent play.
   Preserve local volume and mute. Leave stops only that player's
   stream. A confirmed player can keep watching alone with the same
   queue. Joining and leaving never edit a saved group.

When only the original ordinary player remains and no join is pending,
return its current stream, queue, progress and accounting together.
Keep the offer for this occurrence. This also applies if no join succeeds.
Clear any wait for a departed player. Finish the latest accepted seek,
honor an explicit pause and otherwise keep playing. Cancel pending
commands and restore normal speed on the browser or AirPlay connection
without reloading. A session that started as a group keeps the usual
group rules even with one player left.

Keep the original pause timeout and browser reload behavior throughout
attachment. Reloading ends the tab's membership. It cannot reclaim a
stream or queue that other players still use. If the original browser
loses its socket while all newcomers are pending, cancel their joins
and immediately restore ordinary playback. With another confirmed
player, the session retains the queue and writes progress during
[reconnection](api.md#attaching-to-a-running-browser).

When a TV that was already playing resumes, distinguish a paused
frame from a seek that replaced the item. Use the receiver's measured
release delay for that case when available. With no estimate, observe
the receiver and correct it against the group clock. Allow brief startup
buffering before the first advancing frame without repeatedly pausing
the group. Bound that interval and test a genuine stall.

### Watch parties

**[Under consideration](../PLAN.md#under-consideration), after phase 1e.**
[Personal playback](#finding-playback) appears automatically for the
starting profile once it qualifies. To watch with friends, the host
starts a party from a single device or a group and invites people on
the same server. Guests can join the party. The host's personal
playback session stays private.

For example, Sam starts a movie on the Downstairs group and hosts a
party without restarting the movie. Alex accepts the invitation on a
tablet and adds a TV. Each sees two participants, Sam and Alex. Neither
sees the other's device names, saved groups or network addresses.

- **Count each profile once.** Each participant can use one device,
  a saved group or a one-time selection. Adding a screen never enrolls
  another profile in the party. Record [progress and stream usage](#playing-devices)
  once per profile. Each device keeps its own tracks, quality and volume.
- **Share the timeline.** The host decides who can pause, resume, seek
  or change the title for everyone. Apply those permissions to commands
  from every player and remote, including [SyncPlay](syncplay.md#watch-parties).
  Each person controls their own devices.
- **Check each invitation and each person's access to the title** before
  showing the party, on join and when the title changes. An invitation
  grants no library access. If access expires, stop that participant's
  streams without revealing a restricted title.
- **Leave one screen or the party.** Leaving on one screen keeps the
  others playing. Leaving the party or losing the invitation removes
  that participant's devices from the party. Only the host can end the
  party for everyone. Saved groups stay unchanged.

### Household playback on Apple TVs and browsers

Experimental, for on-demand video. A selection can include
Bosh web players and compatible Apple TVs over AirPlay, in any mix.
The server acts for each TV. No native TV app is required. Devices that
[can't join](#synchronized-playback) keep their individual playback
choices.

- The server uses the same plan and clock for an Apple TV as for a
  browser. It checks that the TV accepts a fractional rate before
  loading the title, then waits for a stable position while paused.
  It checks the actual rate and advancing positions during playback.
  A refusal or missing timing support ends that attempt. The remote
  gets a problem on the affected TV. Single-device casting stays
  available. A device that drops out needs an explicit join.
- **Joining an ordinary cast** skips the
  preflight rate and pause commands. Verify normal, advancing playback
  from fresh readings on the existing connection. If that fails, refuse
  the join and leave the cast alone. If the TV later refuses a temporary
  rate, keep playing at normal speed, stop requesting fractional rates
  and report the timing problem. Never claim sync without measurements.
- The server schedules each release on its monotonic clock, accounting
  for the position where the TV paused. It estimates the delay from
  release to movement from three consistent readings. It keeps separate
  estimates for startup, resume and seeking. A first seek can use
  the startup estimate and a first resume can use the delay returning
  to normal speed. Without evidence, release at the scheduled time.
  Account for slow recent polls in the lead. Do not learn from a retry.
  Keep up to five measurements of each kind per account, profile and
  stable TV identity, in memory for up to six hours across plays. Use
  the median while the delays differ by less than 40 ms. Keep at most
  64 such sets. Forget them on removal, unpairing, pairing again or
  disabling casting. Keep no titles or playback positions in this cache.
  A late TV loads at the group's projected place. If it misses the
  release by over half a second, the server projects ahead by the time
  the seek took, trying at most twice. A TV with no usable readings
  for 30 seconds while preparing or 15 seconds after release leaves
  with a problem. Until it confirms movement, buffering affects only
  that TV. Once it plays, the usual mid-play hold applies.
  A TV that reaches the end of a shorter copy can
  wait for the shared queue to move on.
- Each TV's position counts at the midpoint of its request. Discard
  round trips of 40 ms or more. Require two intervals of movement at
  the requested speed before reporting playback. For a gap over 10 ms
  and up to 100 ms, wait for five readings on the same side. Correct
  with a temporary speed. Measure the interruption on entering that
  speed and on returning to normal by projecting motion on both sides
  of each command. If only one direction has a measurement, use it for
  both. Allow for both interruptions when choosing the speed and for
  the second when deciding when to return to normal. A gap of at least two seconds calls
  for a new position on the same timeline.
- Aim for **20 ms** between the earliest and latest reported positions
  at the same instant. Show **In sync** only after three seconds of
  fresh readings at normal speed. Each player must stay within 10 ms
  of the shared clock unless [two live TVs](#live-tv-groups) qualify
  by their relative positions. Show **Catching up** while correcting and
  **Waiting** when a member stops reporting. A missing reading can't
  establish sync. A lost player can rejoin at the current place.
  This measures player positions. Sound processing in a TV, receiver or
  speaker can still cause an audible delay.
- Check starts, repeated pauses, seeks in both directions, a sleeping TV
  and a delayed member rejoining. Record how much measured playback is
  within 20 ms and how long each recovery takes. Check sound separately
  where rooms overlap, including a browser alongside a TV.

## An account's devices

Each account keeps one record of each device it uses (`account_devices`):
every signed-in browser, recorded as it first connects to the remote
socket ([web.md](web.md#casting-and-remote-control)), and each Jellyfin
app, as it's heard from ([jellyfin.md](jellyfin.md#downloads)). A device
has one name, kept in its record, and every list of the account's devices
reads it. Decided by the owner (#482, 2026-12-19).

- **What it holds**: the device's own name, as it says it ("iPhone · Bosh
  app", from a browser that keeps downloads, `PUT /api/v1/devices/{id}`),
  else its browser and system as the server words them ("Chrome on Mac");
  the name the person gave it, if any; when it was last used; whether it
  keeps downloads (`keeps`), what HEVC it then plays (`decodes`, in no
  answer), and whether it removes them once watched
  ([Converted downloads](#converted-downloads)); for an app's, the app's
  name and its `DeviceId`.
- **Its name**: the one the person gave it (1 to 40 characters, spaces
  run together; `null`, empty or its own name goes back to its own),
  which the device's own word never replaces. It's shown in the cast
  menu, on the Downloads page, in Activity (what plays on it now, by the
  name it has now, and the download queue) and to Jellyfin apps as the
  session's `DeviceName`. In Activity the name given an app's device is
  for its own account; other administrators see it as the app names it.
  A browser's is also the name of History's plays
  from then on and the queue's "Added on" (the web client names its
  browser with `X-Bosh-Device` on each request, [api.md](api.md#headers)).
  A browser not named is shown by its browser and system, worded for each
  reader; an app's device, as the app names it.
- **The latest name stands**: each naming, and each removal, takes the
  next number of one count for the server (`account_device_names`), and
  the device's record keeps its latest (`version`; the count as it's
  recorded). A connected device is
  listed by the name with the highest, whichever is read or told first.
- **Last used**: a tab of the browser focused, shown or playing (kept at
  most once a minute), its downloads' check-in, or its saying what it is.
  The cast menu's "Used …" reads it.
- **Who names them**: any profile names the browser it's using, one with
  a tab connected to the remote socket as that profile now
  (`PATCH /api/v1/devices/{id}` with `{ "name" }`, refused otherwise
  with 403 `not_manager`): Account → Apps and devices → This browser and
  the Downloads page's Rename on This device edit the same name. Renaming
  another device, removing one, and "remove downloads once watched" are
  for a profile that manages the account's downloads
  ([Converted downloads](#converted-downloads), Who changes them), as is
  renaming an app's device.
  `GET /api/v1/devices/{id}` reads one of the account's devices, for any
  of its profiles.
- **How many**: 64 browsers an account, and as many Jellyfin apps'
  devices. Past the most browsers, those longest unseen that only
  connected (never keeping downloads, so in no profile's chosen devices),
  hold none, weren't named, don't remove downloads once watched and have
  no tab open make way; with too few, a browser
  connecting isn't recorded (it plays and is listed as a player all the
  same, by its browser and system, with no "Used …" line), and one asking
  to keep downloads is refused. Past the most apps', the longest unseen
  not named and not connected makes way; with every one named or
  connected, a new one isn't recorded.
- **Forgetting**: a device unseen for a year with nothing waiting for it
  on the server is forgotten, with what it held (its profiles told), and
  one unseen for 30 days with no downloads at all sooner, unless the
  person named it or chose for it to remove downloads once watched; an
  app's only after a year. A browser with a tab open isn't, nor an app
  connected, however long it's idle; a browser connecting just as its
  record goes is recorded again, as is an app whose device made way, as it connects or signs in
  ([jellyfin.md](jellyfin.md#downloads)). Clearing up does this daily, and a browser
  recorded makes room first.
- **Removing** an app's device ends its sign-ins in the same change as its
  record: both go or, where the database can't take it, neither.
- **Backups** keep the records, names and all; the downloads they held,
  their files and push subscriptions are made again
  ([ops.md](ops.md#backups)).

## Downloads

Downloads are for apps that keep files offline: Jellyfin's apps from
version 1, as originals or converted for Moonfin; the web client, as converted downloads
([Converted downloads](#converted-downloads)), kept inside the app
([web.md](web.md#offline-downloads)); and the
server's native apps from phase 6.

- **Version 1**: a profile whose limits allow downloads on the app's
  device (any device, or a chosen list that includes it;
  [accounts.md](accounts.md#limits), [jellyfin.md](jellyfin.md#downloads))
  can download a copy's file as it is through `/Items/{id}/Download` in the
  Jellyfin-compatible API, which Swiftfin and Findroid use to keep files
  offline. The address is keyed
  ([api.md](api.md#media-addresses)), lasts 24 hours, takes `Range` so a
  download can resume, and names the file for the work. A copy of several
  parts downloads as its parts; a copy on a source server, through a
  `direct` grant, relayed.
- A copy at an address isn't offered for download
  ([Copies at an address](#copies-at-an-address)).
- Nor would a copy on another media server (Jellyfin, Emby, Pley, Plex),
  if that's taken on: it streams only
  ([considered/media-server-sources.md](considered/media-server-sources.md#the-direction)).
- Downloads count against neither stream limit, and are listed in the
  administrators' activity while they run.

### Converted downloads

Downloading smaller makes a copy small enough to keep on a phone or
tablet, for a flight or a weak connection, where the profile's limits
allow both downloads and conversion ([accounts.md](accounts.md#limits)).
A download is asked for on one device, for itself or for another of the
account's where the profile may start downloads from another device, and collected by the one
it's for, which keeps and manages it until it's removed, with progress made
offline sent back. The server and [web client](web.md#offline-downloads)
support converted downloads. Native Bosh apps are planned.
[Moonfin](jellyfin.md#smaller-copies-in-moonfin) uses the same conversion
queue and cache but takes the bytes on its own request, without collection.

- **What it makes**: an MP4 of H.264 and stereo AAC, which every device
  plays (an [original](#converted-downloads) can be HEVC), at a size from the ladder in [Several sizes](#several-sizes)
  (1080p, 720p, 540p, 360p; never bigger than the copy), with HDR tone
  mapped to SDR. The audio track and subtitles are the person's choice,
  by language (its commentary where that's all the language has; else
  the profile's audio language, as
  [Audio](#audio) chooses, else the copy's default audio): a text subtitle comes
  as WebVTT beside the file, made from the copy's embedded track as
  streaming makes it; a picture subtitle is burned in, one at most.
  Not named, they're the usual: the track that shows
  as it plays ([Subtitles](#subtitles)), if it's the file's (one beside
  it, none). Asked for by a language with a region or script, they're
  that one's track where the file has it, else the language's; of
  several, text before pictures, a full track before a forced one. A show's
  season or a playlist can be asked for at once, as one download per
  episode, and sent to another device so: the audio and subtitles the
  person picked apply to every one, and those not picked follow the
  profile episode by episode (the Download menu sends only what's
  picked, and the usual for the rest, not the first episode's tracks for
  all). Offered are copies of one part, probed, with video, on
  this server; a copy at an address, of several parts or on another
  server isn't (yet). A work takes a copy that can be read now, else one
  to wait for; of those, for a size of the ladder, the smallest that
  makes it (a download is never larger than its copy), else the largest;
  for the original, the largest up to 1080p (what it's made at where it
  can't be copied), of those one whose video is copied as it is, then
  the smallest. Then the newest. Where that copy hasn't the audio
  language asked for, one that has it comes first (decided by the owner,
  #492), in the same order, though it's too small to make the size asked
  for; but not one to wait for, where that copy can be read now. Only
  commentary in the language isn't having it, and any region's counts.
  With no copy that has it, it's the usual copy and the usual audio. So
  each episode of a season comes in the audio picked where one of its
  copies has it. Among those, one with the subtitles asked for comes
  first (decided by the owner, #492), in the same order and also where
  it's too small for the size, one of their very region or script before
  another. They never change the audio: with none asked for, only copies
  that sound as the usual one does are taken for them. With no copy that
  has them, the download comes without any. Pictures count as text does. The profile's
  own languages, with nothing asked for, change no copy. A work says all
  of this before it's asked for: `downloads` lists the sizes it can be
  made at, each with the copy it takes and its bitrate, picture and sound
  (stereo AAC's 192 kbit/s) together, with no languages asked for;
  `downloads_for` lists them for each audio language and subtitles that
  take other copies or sizes (what isn't listed is as for that audio
  alone, else as `downloads`); and each copy lists the languages a download of it
  can have subtitles in, with whether they'd be burned in
  (`download_subtitles`), and the subtitles it has when none are asked
  for (`download_usual`): their language, null where the file names
  none, whether they're forced ones and whether they'd be burned in, over the usual audio (`audio`
  null) and over each language of audio that can be asked for, those
  with none left out. For several works asked for at once, `GET
  /conversions/usual` (`works`, `size`, `audio`) gives the usual
  subtitles of the first whose download has any, or null where none
  has, so "Off" is said only where every one would come without. Clients
  show these and don't work them out.
- **The original** (`size: "original"`, decided by the owner, #490): the
  copy's video as it is, only the audio converted to stereo AAC, in the
  same MP4, ready in a minute or two where a conversion of the video
  takes most of the film's length. Offered only where the video can be
  copied and the device it's for plays it: one part, H.264 in 8 bits, or
  HEVC where that device says so (below), SDR,
  neither interlaced nor turned, and
  no picture subtitle to burn in for this download (a text one comes
  beside it as WebVTT, as ever). A work's copy says so
  (`original_kbps`, the video's bitrate: the stream's, else the file's
  less the other streams', else the file's size over its length), and
  `downloads` gives its size's bitrate, as the ladder's; it may be
  much larger than 1080p, and is suggested only where it's no larger than
  the size that would be ([web.md](web.md)). Asked for where it
  can't be (a season's HDR episode, one in HEVC for a device that doesn't
  play it, a picture subtitle), the
  download is the ladder's largest within the copy instead. So is one
  whose copy can no longer be copied when its turn comes (its file
  replaced since): its file and downloads are recorded at that size, and
  where a file of that kind is there already, its downloads take that
  one, as a download asked for then would.
- **An original in HEVC** is only for a device that plays it, as not every
  browser does (Chrome on Windows and Firefox don't all). A device says
  what it plays with what it is (`decodes` in `PUT /api/v1/devices/{id}`:
  `hevc` for 8 bits, `hevc10` for 10, two names at most and no others),
  each time it does; one that has said nothing plays none. Bosh copies
  Main and Main 10 in 4:2:0, SDR, up to level 5.1, 3840 × 2160 and 60
  frames a second, tagged `hvc1`, which Apple's players need.
  - **Offered**: a work's `downloads` is what any device plays, so it never
    has one. `GET /conversions/sizes` (`work`, `device`, `from`) gives the
    sizes for one device, refused as asking for a download there would be.
    `GET /conversions/usual` takes `device` and `from` for the same reason.
  - **Enforced**: as the download is asked for or tried again, by what its device
    last said, and once more as its turn to convert comes. Where the
    device no longer plays it, its download is made at a size of the
    ladder, and another device's waiting for the same file keeps the
    original. Files are shared, so each records what its video needs
    (`download_files.video`), and a device is never given one it can't play.
  - **Kept**: a device that stops saying so keeps the downloads it has.
  - **Private**: what a device plays is in no answer, not even its own
    account's. The sizes offered follow from it, and so does the size of a
    download made at Original, where downloads are listed already.
- **Its log lines**: as a conversion starts, the transcoder says what it
  makes and with what, as a job's line does ("conversion started: video
  copy h264→h264 1920x1080→1920x1080, audio truehd→aac 2ch", or, made
  anew, `via h264_videotoolbox, on hardware (videotoolbox)` or `via
  libx264, on the processor, preset fast`), and as it ends, how fast it
  was, as a multiple of real time ("conversion done at 41.3× real
  time").
- **A download** is a record per profile: the device it's for (one of
  the account's that keeps downloads), what it is (copy, size, audio, subtitles), what it was
  asked with (Asked again, below), the file it
  shares, and its state: `queued` until its conversion starts,
  `converting` (with progress), `ready` once the file is in
  `conversions/`, `collecting` from the device's first chunk,
  `on_device` once the device says it has the whole file and checked it,
  `waiting` for its device after
  its file went before it was collected (made again when the device
  next checks in), or `failed` with why (`conversion`; `gave_up`, its
  conversion tried again for about 3 days, the transcoder away or the copy's
  file unreadable, say;
  `no_room`, a file the data folder's disk can't hold; `copy_gone`;
  `not_allowed`; `device`, its device couldn't collect it or lost it).
  It records when it was asked, ready,
  collected, last seen on the device, and when its device last asked
  for a chunk and how far it has got, which tell a collection that
  stalled. There's no `expired`: those a version before had are `failed`
  (`device`), kept 30 days from when they ended, then removed.
- **Asked again**: a `failed` download is asked for anew, for its
  device, with what it was first asked with
  (`POST /conversions/{id}/again`, with `from`): the size, the languages
  of the audio and subtitles, and the copy, where one was named. Where
  none were named it's the usual again, which the server keeps apart from
  none. So Try again keeps a language picked and a subtitle burned in,
  and an original that was made at a size of the ladder is tried as the
  original again. It's checked and made as a new ask is: the profile's
  limits and access, its device rules, the 20 at once, and a language the
  copy no longer has. A copy named that the work no longer has, or that
  was gone and can't be read yet, is left for the server to choose. Only
  the profile's own can be asked for again, a manager's view of the
  others' included. The failed one goes as
  the new one is made, and stays when that's refused; a device drops what
  it has of a download its check-in no longer names. The same work asked
  for on that device as any new download (`POST /conversions`), as the rest of
  a season is, takes the place of the profile's failed ones there the same way. One asked for before
  the server kept this is asked for as it was made: its copy, its size and
  the usual audio and subtitles.
- **Devices** are the account's ([An account's devices](#an-accounts-devices)):
  those that say they keep downloads are the targets, and the only
  browsers the Downloads page lists. Each check-in records when it was
  last seen.
  A Jellyfin app's device is one of them too, marked as an app's
  (`kind: "app"`, with the app's name in `app`): it keeps its own files
  and is never a target, never checks in or collects a
  Bosh device download and isn't pushed to; it's recorded as the app is
  heard from, can be chosen for a profile's downloads, renamed and
  removed like the rest (removing it signs the app out there), and
  forgotten only after a year unseen
  ([jellyfin.md](jellyfin.md#downloads)).
  - **Removing one**: the person forgets one of their
    devices (`DELETE /api/v1/devices/{id}`). Its downloads end, those
    under way canceled and those on it told to go: a forgotten device
    that checks in again is told to remove what it has, and is added
    again as a new device (its own name, nothing removed once watched).
    Those still to be told are kept as long as an unseen device is.
  - **Remove downloads once watched**: a choice per
    device, off unless set (`PATCH /api/v1/devices/{id}` with
    `{ "remove_watched": true }`), given at each check-in with where
    each download counts as watched (`watched_from`: its credits, or 90 %
    of its length). The device
    removes a download played to there, and
    reports it removed; one it played offline past there, as it sends
    what it played, is also asked to be removed at its next check-in.
  - **A name the person chose**: the device's one name
    ([An account's devices](#an-accounts-devices)). The server keeps it
    apart from the name the device sends (`PUT /api/v1/devices/{id}`),
    which goes on updating the device's own but never replaces the
    chosen one. Lists of devices give both and when each was last seen,
    so two with the same name are told apart by when each last opened
    Bosh until one is renamed ([DESIGN.md](../DESIGN.md#downloads)).
  - **Who changes them**: renaming (but for the browser a profile is
    using, which any profile names), removing and "remove downloads once
    watched" are for a profile that may manage everyone's downloads, one
    of its three download permissions
    ([accounts.md](accounts.md#limits)): the account's main profile
    unless downloads are off for the whole account, another when its
    limits say, never one with any limit on what it sees (an age limit,
    library limits or label limits).
    The server refuses them to the rest with 403 (`not_manager`), and
    `GET /api/v1/devices` says whether this profile manages
    (`may_manage`), whether it starts downloads from another device
    (`may_send`), whether it downloads on any device rather than only
    chosen ones (`any_device`, which a device not listed yet goes by),
    and, for each device, whether it downloads there
    (`may_download`), so the client offers only what it may. Each
    device's `downloads` count what's on it or coming to it by profile
    (the profile's id, name, count and bytes, no titles): every
    profile's for a manager, so removing one can say what ends, the
    profile's own for the rest. A device's own `PUT`, saying what it is,
    is any profile's. Decided by the owner (#567).
- **One file per kind**: a file is known by the copy, the size (the
  original one of them), the
  audio track and any subtitle burned in. A second download of the same,
  for any profile or device, takes the existing file, or waits on the
  conversion already queued for it, raised to the higher class of the
  two. Once no download needs it (each `on_device` or ended: collected,
  canceled, removed with its device; never one a device reported it
  couldn't collect, which may be what's wrong), it's kept, so the same for another
  device (one sent to the wrong device, then to the right one) is `ready`
  at once, with no second conversion; it's kept within the budget, at
  most 30 days, and goes first when room is needed (Clearing up, below;
  decided by the owner, #492). Access isn't shared: a file is
  only ever reached through a download the asker's profile may see.
- **How it's converted**: each file is a job holding the transcoder's
  download slot. The first a person asks for, of what they asked for at
  once, is in the Waiting class
  ([overview.md](overview.md#work-and-the-scheduler)); the rest are
  Upkeep, so a season doesn't crowd out what people sit waiting for.
  Conversions take turns across people, one each in turn, oldest asked
  first. One download conversion runs at a time, as the transcoder
  converts one file at a time. A person's next goes on as the last ends, also
  where that one's copy changed and it takes a file made already.
  Playback comes first: while sessions are
  at the stream or conversion limit, a conversion gives way and starts
  again after them (the transcoder can't yet go on from a checkpoint).
  The [transcoder](../docs/TRANSCODER.md#conversions) writes a fragmented
  MP4 through a pipe, so it can only append. Its fragments last at least
  10 s, so that a film kept on a device opens in seconds. The server
  takes the new bytes over HTTP as they arrive, in managed and external
  mode alike.
  It keeps one growing file in `conversions/` in the
  [data folder](ops.md#the-data-folder), checking disk space and the
  budget as it grows. A transfer in progress also gives way to playback.
- **Reading during conversion** (internal, [reader interfaces](../crates/playback/src/downloads/progressive.rs)).
  The server publishes the flushed byte count and a SHA-256 for each
  complete 8 MiB chunk. It commits the last short chunk, final size,
  subtitle list and attempt id together after success. A late reader sees
  the same bytes and hashes. The device check-in offers complete chunks
  while the download waits for that commit. Moonfin receives the early bytes directly.
  - For one response, call `Downloads::progressive` with the authorized
    work, exact copy and absolute audio stream index (absent only for a
    silent copy). Ask for a ladder size or a width ceiling and video
    and audio rates in decimal kbit/s. A budget allows even widths from
    2 through 1920, video from 300 through 8000 and audio from 64 through
    192. It preserves aspect ratio without enlarging the picture, makes
    SDR H.264 and AAC with at most two channels, and burns no subtitles.
    Reject incompatible requests before calling. The three numbers form a
    separate file key. Activity groups widths by the smallest ladder size
    that covers them. A reader also checks the source file's catalog id,
    size and modification time, including for cached files.
  - The connection counts as a request in the same queue, with the same
    limits and turns, visible to administrators. It has no collection
    destination, check-in, notification or browser controls. Keep the
    reader in the response body. `next()` waits through queuing and
    returns up to 256 KiB at a time, without waiting for a full chunk.
    Only `Ok(None)` means success. Propagate errors through the body,
    even after headers. Set the request timeout in the adapter. Keep
    `observer()` with that session alone for progress while the body
    waits. Omit unknown estimates and remove the observer when done.
  - For a Bosh download call `device_reader` with its download id. Fetch
    `manifest()`, then use `read_at(attempt, offset, limit)` in pieces of
    at most 256 KiB. Collect only ranges covered by hashes, checking
    each chunk before keeping it. Wait for the final size and verify
    the whole collection before reporting it on the device. An older
    complete file uses its file id as its attempt.
  - Each adapter supplies `ReaderAccess` with the current account,
    profile, device, limits service and a live credential check. Bind
    it to that sign-in and request, including key scope and expiration
    where applicable. Check for reuse of a session id in the adapter.
    The server rechecks the credential, permissions, device, work and
    copy on reads. A stalled connection is checked every second.
    Dropping one reader releases only its own request. A device request
    outlives its readers. Readers retain no open file or queue of bytes.
  - A retry, fallback, preemption or restart can replace the attempt.
    A response that already sent bytes fails. Start again at byte zero
    and discard any chunks from the old attempt. On startup the server
    drops disconnected requests and partial files and resumes device
    work. A finished file at the transcoder can be taken again from zero.
- **A copy that can't be read to its end** (its drive gone, its share
  dropped, a bad sector): nothing cut short is kept or offered. The text
  subtitles for device collection are read out before conversion, so one whose
  subtitles a read error cuts short isn't converted for nothing. The
  download is `queued` again, and tried again as any job that fails is, up to
  `gave_up`; the person's next goes on meanwhile, though not past a second such
  download, so that a share that is gone doesn't put all of theirs in line at
  once. A file that is read but ends
  early, or that the transcoder can't convert, fails at once (`conversion`). A
  subtitle track that can't be made for another reason is left out, unless
  the transcoder was away: that is tried again too.
- **Collecting**: a device checks in
  (`GET /api/v1/devices/{id}/downloads`) and is told, for each of its
  downloads, to collect it, wait, keep it (until when), remove it, or
  nothing. While waiting it can fetch [hash-covered ranges](api.md#media-addresses)
  at a key bound to the attempt and prefix length. Reading them leaves
  the conversion and its progress alone. Each piece checks the live key,
  sign-in, device, profile, work and copy again. A device unable to take
  early chunks follows the same finished-file path as a late arrival.
  To collect, it gets the file's size, its chunk size, each
  chunk's SHA-256, and its subtitles, at keyed addresses
  ([api.md](api.md#media-addresses)): a random key, stored only as its
  hash, a new one at each check-in, each lasting 24 hours, the last 32
  good at once (so a fetch under way goes on), taking `Range`, and named for the work and
  its size ("Heat (1995) - 720p.mp4"). They end with the sign-in that
  checked in ([accounts.md](accounts.md#what-ends-with-a-sign-in)). It
  fetches in ranges, checks each chunk against its hash, and reports the download `on_device`; then the
  key opens nothing. A download on a device stays there until it's
  removed: by the person, with its device, by a change in access, or
  once watched where its device says so, each carried out at the
  device's next check-in. One the browser lost on its own is reported
  `failed` (`device`), so the person sees it and can ask again.
- **A device collects for every profile of its account** (decided by the
  owner, #567): a check-in by any of the account's profiles also covers
  the others' downloads meant for that device (`others`), each with its
  profile's id, its work, its size, what to do, its file to collect,
  `watched_from` and its own profile's `play_until` and `offline_days`,
  and no title: the
  device keeps each for its profile and shows it only to it. Each is
  judged by its own profile's limits, whoever checks in. From another
  profile's session the device reports one only `on_device` (and its
  progress); `failed` and `removed` are for its own profile's session,
  or a manager's (403 `not_yours` otherwise), so a check-in by another
  profile never ends it. Every profile collects so, one with an age
  limit included: the per-profile view is the control, and files in a
  browser's storage aren't hidden from someone with its developer
  tools, as they never were where profiles share a browser. The
  check-in also gives the bytes the other profiles' downloads take
  there, or will once collected, those on it waiting to be removed
  included (`others_bytes`, one total), for the device's count of its
  space.
- **Where a profile downloads** (decided by the owner, #567): its limits
  say whether it downloads to a device (on any of the account's, a
  device added later included; only on chosen ones; or none), and
  whether it may start downloads from another device, one ask for
  another of the account's devices ([accounts.md](accounts.md#limits)). An ask names the device it's for
  (`device`) and the one it comes from (`from`, the client's word: a
  guide for the household, as the rest of the per-profile view is, not
  a lock).
  For the device it comes from, the profile must download there; for
  another, it must start downloads from another device and download
  there too. Otherwise the
  server answers 403: `not_there` (it doesn't download to that device)
  or `not_sent` (it may not start downloads from another device); a profile that
  doesn't download at all gets `not_found`. Downloads asked before a
  change stay, judged at each check-in by the profile's limits as
  ever. There's no "any device" download: each is for one device.
- **The offline limit**: a profile with an age limit or
  a PIN may have one in its limits (`offline_days`: 1, 3, 7, 14 or 30;
  none unless set, [accounts.md](accounts.md#limits); its main profile or an
  administrator removing the PIN of a profile without an age limit
  clears it; the profile removing its own doesn't). Each check-in then
  gives the device, for that profile's downloads, until when they play
  (`play_until`, that many days from the check-in, with the days,
  `offline_days`, to say once it's past); past it, they stay
  but don't play until the device checks in again. Without one
  (`play_until` null), they play for as long as they're kept.
- **Played offline**: the device sends what was played
  (`POST /api/v1/devices/{id}/played`, up to 500 at once), each with
  when; it's kept where it's newer than what the server has (the newer
  by watch time wins), and past the end it's watched, with a play in
  History.
- **Ready, failed and stalled downloads** tell their device by web push,
  from the times recorded above
  ([notifications.md](notifications.md#downloads-by-web-push), web push
  brought forward for these kinds alone): once what it waits for is
  made, again if it's still not collected or a collection stalls (at
  most once every 3 hours), and nothing once it checks in. Whoever is subscribed on the device is
  told, of every profile's downloads for it (counts, no titles), and a
  check-in there by any of the account's profiles stops it.
- **Limits**: each profile up to 20 not yet on a device or ended at
  once; past it, a new one answers `limit_reached`. `on_device` ones
  don't count, so a season can live on a phone.
- **Who may download where** (decided in #492; built, DL4b and DL4d):
  a profile's three permissions ([accounts.md](accounts.md#downloads))
  say which of the account's devices it may download to and whether it
  may ask on one for another; a download for a device not allowed, or
  for another with sending off, is refused. "Any device" goes: a
  download is always for one device, and those already for any device
  stay with whichever takes them. A device collects every profile's
  downloads for it at its check-in, whichever profile is in use there.
  Off is off for downloads of any kind: a Jellyfin app's download of a
  file as it is is refused too. A Jellyfin app the account signs in to
  is one of the devices a profile may be allowed (known from its
  sign-in, "Swiftfin · iPad"), for its own downloads. A list of only
  Jellyfin apps is off for Bosh device downloads
  (decided by the owner, #567): the server refuses an ask as from a
  profile that doesn't download (`not_found`), its check-ins collect
  nothing for it (its downloads end `not_allowed`), their files aren't
  served, it neither sends nor manages, and `/me` says it doesn't
  download. The web client treats it as off. An explicitly allowed app
  can download for itself. Moonfin may request a conversion
  even on an apps-only list when conversion is allowed too (owner
  decision 389 in #492). An app cannot receive a download sent by Bosh.
- **Access** is checked when it's asked for, at each check-in and when
  each chunk or subtitle is fetched: a profile that can no longer see
  the work or the copy's library, or whose limits no longer allow
  downloads and conversion,
  gets `not_found`, the download fails with `not_allowed`, and its
  device is told to remove it. Cleared before the device has, it's no
  longer a failure but a copy to be removed (`on_device`, `removing`), as
  one removed from that device is: listed, and counted in the device's
  space, until the device has removed it.
- **API**: `POST /api/v1/conversions` (works or a copy, its size,
  audio, subtitles, `device`, `from`; no `subtitles`, the profile's
  usual ones; an empty list, none), `POST
  /api/v1/conversions/{id}/again` a failed one anew (Asked again,
  above), `GET /api/v1/conversions/usual` the
  usual subtitles of several works, `GET` the profile's own with
  their state and progress, and for a manager every other profile's of
  the account too (`others`, each with its title and its profile's
  name), and while converting how long each has left at the rate it has
  gone since it first reported progress (`left_ms`, once it has come
  1% more), `DELETE` one (or, once on a device, ask the device to remove
  it), the profile's own or, for a manager, any of the account's; `/devices/…` for devices, check-ins, reports and what was
  played offline, a check-in giving, for each of the profile's own to
  collect, what the device keeps to show it offline (`about`: its show,
  length, where the profile got to, its picture and its show's poster);
  `/downloads/{key}/…` for the keyed files; `conversion_changed` on the
  event stream, to the profile and to those that manage its account's
  downloads, also at each percent converted or fetched by its device,
  marked `progress`, so lists, a manager's included, follow without
  asking again on a timer.
- **Not in backups**, being made again on request.
- **Clearing up**, by a `playback.downloads_clear_up` job every hour
  (ops.md#clean-up). A file is being fetched while its device asked for
  a chunk in the last 24 hours (as long as a key lasts); none of the
  first four lets such a file go.
  - **The grace period**: a `ready` file nobody has collected goes 7 days
    after it's ready, and its downloads become `waiting`, made again only
    when their device next checks in. So a phone left in a drawer doesn't
    hold a file for ever, and still gets it once it's back. A file's age
    is its newest ready download's: one that joined it later has its own
    7 days. A `collecting` one
    whose device has fetched nothing for 7 days is the same: its file
    goes (unless another download holds it) and it becomes `waiting`,
    made again when the device next checks in, so a file never waits on
    a device that may not come back.
  - **Kept files**: a file kept once no download needs it (One file per
    kind, above) goes 30 days after it was last needed, or at the next
    clear-up once its copy is gone (its work gone, or its file gone
    missing for a day, [scanning.md](scanning.md#finding-changes)) or
    its copy's file has changed since its conversion began (another size or time:
    replaced, or written again), which a download asked meanwhile doesn't
    take, having it made again. A
    download that takes it needs it again, and it's no longer kept;
    removing a download from a device, or the device, never lets it go
    sooner.
  - **The budget** for `conversions/` (Settings → Playback: 1 GB to
    100 TB, 50 GB unless set or set back with null). Before a conversion starts, it's measured
    at its size's bitrate and stereo AAC's 192 kbit/s for the copy's
    length; past the budget, kept files go first, the oldest kept first,
    then the oldest `ready` file no device is fetching (by its newest
    ready download) is evicted, its downloads `waiting` as above, until
    it fits. None is evicted unless
    that makes room enough: one that can't fit even then waits, and looks
    again every 10 minutes; one bigger than the whole budget goes once nothing else is
    kept. A `waiting` download is made again only when its device checks
    in, so two devices don't evict each other's files in turn. The hourly
    job keeps to the budget too, so lowering it frees space within the
    hour.
  - **Disk space**: where the data folder's disk is low, as set
    (5 GB or 5% unless changed), kept files go, the oldest kept first, until it's above it again, at
    each clear-up and before a conversion starts, none unless letting
    them all go would be enough; only then do new conversions wait. Below 1 GB (or 5% of the disk, where that's
    less), which isn't a setting, kept files go the same, then one under way stops, back to
    `queued`, and its people are told
    by `conversion_changed` ([ops.md](ops.md#disk-space)). A file a
    device has still to collect is never let go for the disk. A conversion
    starts only if its file (guessed as above, never more than the copy's
    own size) would leave the disk above that, and a finished one is taken
    only if it does. Its run keeps what it waits for (`disk_space`, or
    `space_for_downloads` for the budget), which Activity → Tasks says in
    Past runs for one stopped under way; one that hadn't started counts as a
    check ([overview.md](overview.md#work-and-the-scheduler)). It keeps
    its class while it waits: a download someone sits waiting for stays in Waiting. It
    takes the transcoder in its turn, but no running conversion is asked
    to stop for it, as that wouldn't make room; nor does its class age
    while it waits. A file the
    disk can't hold even with every other converted file gone would wait
    for good, holding its person's turn: once that has lasted a day, it
    fails (`no_room`), and the person's next goes ahead.
  - **Ended records**: a download `failed` is listed for 30 days after it
    ended, then removed, whether or not its device still has it to
    remove. One the person removed from a device waits for that device's
    next check-in, and goes with the device if it's forgotten; one
    canceled before it got there goes at once. An `on_device` download stays as long as
    its device is known; there's no time limit on it. Its profile is told
    by `conversion_changed`.
  - Files in `conversions/` that no file row names (a crash's) are
    removed too.
- **Activity** lists the queue for administrators
  (`GET /api/v1/activity/downloads`, [web.md](web.md#activity)): every
  download still on the server (`queued`, `converting`, `ready`,
  `collecting`, `waiting`), the oldest asked first, with who asked, what,
  which device (its name, chosen or its own, and when it was last seen,
  to tell two of one name apart), its work's picture, its state and how
  far it got, with the space downloads take and their budget, for the
  profiles Activity shows the viewer, who are told of each change by
  `activity_downloads` on the event stream, as for sessions
  ([api.md](api.md#events)); its tab's count is read alone
  (`GET /api/v1/activity/downloads/count`). The web client shows it as Activity → Downloads
  ([web.md](web.md#activity)), and the budget's field in Settings →
  Playback ([web.md](web.md#administration)). Tasks names the jobs
  "Converting downloads" (`playback.downloads`) and "Clearing up
  downloads" (`playback.downloads_clear_up`).

## Music

With the music phase ([PLAN.md](../PLAN.md#phases)):

- Tracks play directly where the device decodes them, else converted to
  AAC or Opus, never resampled when played as they are.
- **Gapless**: the server gives each track's encoder delay and padding
  from its probe, and the web client joins them with Media Source
  Extensions; converted tracks are converted gaplessly.
- **The queue** is the session's, as for video
  ([The queue](#the-queue)), of its own kind: tracks never mix with films
  and episodes. Music adds repeat (one, all) to it.
- Speakers and speaker groups: [casting.md](casting.md#targets).

**Audiobooks** follow in the same phase, on the same audio playback:

- A book plays as one timeline across its parts (one file, or one per
  chapter), with its chapters; progress is the position in the whole
  book ([catalog.md](catalog.md#peoples-data)), reported as for any
  session, so it resumes on another device.
- **Playback speed** (0.5× to 3×, kept per book), changed by the player
  without a new stream where it can, else by a new stream at that speed;
  a **sleep timer** (minutes, or the end of the chapter); **bookmarks**
  with a note, per profile.
- Books are never cut short by Up Next or autoplay; finishing one marks it
  finished and moves to the next in its series only when the person asks.

## Live TV

Playing a channel is a play request with `channel`. Live TV decides the
feed and the connection ([live.md](live.md#tuning)); this page decides the
stream for the device, as for a copy, with these differences: no Original
quality when the feed must be converted; Automatic steps only down from
the feed's own quality; the pause buffer is Live TV's
([live.md](live.md#pausing-and-rewinding)).

## Errors

In the API's shape ([api.md](api.md#errors)):

| Code | Status | When |
|---|---|---|
| `not_found` | 404 | A work, copy or channel the profile can't see |
| `not_playable` | 422 | No copy plays on this device, with the reasons (the server converts no video, conversion isn't allowed for the profile) |
| `unavailable` | 503 | Every copy's location or source is offline, a copy's address no longer works, or a conversion is needed and no transcoder answers (`details` says which) |
| `limit_reached` | 429 | A stream or conversion limit (Sessions) |
| `gone` | 410 | A session that ended, at its report or stream addresses |
| `queue_kind` | 409 | A track added to a queue of films and episodes, or the other way round |
| `queue_full` | 409 | The queue is at its limit |
| `conflict` | 409 | A queue entry moved after one that's gone; the answer carries the queue |

## Limits

- Profiles: 64 entries per list, 32 KiB in all.
- Reports: one a second per session at most; more are answered with the
  last answer.
- Speed test: 50 MB at most per test, one per device a minute.
- Play requests: 10 a second per profile (the device is the client's
  word, so it isn't what's counted).
- The queue: 500 entries; 100 titles in one add (a season or playlist
  past that adds its first 100); 10 changes a second per profile.

## Security

- Every play request checks the profile may see the work and the copy
  (the catalog's access), and its limits; a copy elsewhere also checks the
  pairing's sharing, on the source.
- Stream addresses are keyed per session, expire with it, and open only
  that session's media; logs leave the key out.
- No credential reaches a device or an FFmpeg command line: sources' links
  and `.strm` addresses go through the read proxy, grants are short-lived
  and for one file.
- The network memory stores a keyed hash of the address, never the
  address, and is deleted after 7 days unused.
- Profiles and reports are bounded and checked; a profile can't make the
  server convert above the quality caps or past its limits.
- A queue is changed only by its session's profile (and cleared by an
  administrator); every title added is checked against that profile's
  access when it's added and again when it plays, and one it can no
  longer see is never named to it. A shared queue in a synchronized
  session takes only titles every participating profile can see. Titles
  queued before a profile joined are never named to it either if it can't
  see them, including over SyncPlay.

## Open questions

None open. Answered on synchronized playback, as recommended (2026-12-29):

- **Who may change an account's device groups**: only profiles with no
  limits on what they see, so a child's profile can't change the
  household's. Any profile may use them.
- **Another home account's Stop on a shared TV** takes only that TV out,
  since the other devices aren't that account's.

Answered on the queue ([The queue](#the-queue)), each built
as recommended with phase 1b2 (2026-11-27):

- **When it's built**: with phase 1b2, for the web client's players and
  casts, with Jellyfin's `PlayNext`, `PlayLast` and `PlayShuffle`, since
  Up next is built there and Home Assistant's queue commands were refused
  until then.
- **Play keeps Up next**: a new Play changes what plays and the source,
  and keeps what was added by hand (as Spotify does), but not what a list
  shuffled before left there when it plays another list, rather than
  replacing the whole queue (as Plex does): one Play
  shouldn't lose a queue built by hand; Clear is one tap.
- **Still watching?** after three titles in a row played on their own.
  Three is about an evening of episodes.
- **Kept 15 minutes, in memory**: a queue outlives its session only as
  long as the session is remembered, and a restart forgets it.
  Keeping queues in the database for days would make them
  playlists by another name.
- **Administrators clear, but don't add**: as for stopping a session.
