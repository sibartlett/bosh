# Bosh browser demo

The demo mounts the production web client with a local implementation of the
Bosh API. This sample household has 15 movies, two shows and 28 Live
TV channels in four groups. The library includes every released film in Blender Studio's Open
Movies catalog and the first Caminandes short. Playback progress and My List are
stored in the browser, and Reset demo restores the sample household.

Open the bell to read sample notifications, filter unread ones or mark them all
read. No messages leave the browser. My List starts with the films they tell of.
Alex follows Caminandes from watching it.
As Riley, add it to My List to follow it. More lets either profile follow or
stop following, and Undo restores the previous choice. Coming soon on Home
reflects that choice. As Alex, edit the labels on a movie or show under About.
Reset demo restores the sample notifications, follows and labels.

Create a playlist with chosen titles, add or reorder entries, and play it in
order or shuffled. Playlists are kept for each profile in this browser. The
player's Up next queue also supports manual changes during playback.

## Browse the samples

Open *Short Takes* in TV Shows. Both seasons share the show’s
[illustrated poster](public/short-takes.webp). The four episodes reuse movie
files and keep their own progress. Play *Big Buck Bunny* at the end of
season one. *Coffee Run* starts season two. Follow either show or add it
to My List and check Coming soon on Home.

In Movies, open Box sets and play the Open Worlds Collection in release
order. Its [illustrated poster](public/open-worlds.webp) ships with the demo.
After trying a film’s poster, pick **Your choice** in the box set editor
to restore the illustration.
Compare Audience rating, Critic rating and Times watched in the
library. Scores are illustrative. Alex has watched *Big Buck Bunny* four
times and *Wing It!* twice. More → Choose the match marks the current
local title, including after Alex changes the match.

## Try the player

Play *Llama Drama*, the first episode of *Caminandes*. Skip intro jumps
to the roadside at 0:09. In Settings, open Chapters and choose The white
line. In Audio and subtitles, try the mono mix and the English scene
descriptions. The short has no dialogue.

Settings → Quality switches between the original 720p and 480p at the
current position. Automatic uses the original. Each profile’s
subtitles and quality stay chosen until the demo is reset.

The media script prepares three extra MP4s for the two sizes and two
mixes. Upload them with the
[other demo media](../site/DEPLOYMENT.md#cloudflare) before deploying.
The demo never transcodes during playback.

## Run locally

Install Bun, curl, FFmpeg (including ffprobe) and WebP's `cwebp`. From the repository root:

```sh
cd web
bun install --frozen-lockfile
bun run generate
cd ../demo
bun run media
bun run dev
```

Open the `/demo/` address printed by Vite. To preview the demo alongside the
public website, follow the [site deployment guide](../site/DEPLOYMENT.md).
To build the demo for static hosting, run `bun run build` in this directory. The build downloads and packages the media
if needed, checks the code against the generated API schema and writes `dist/`.
Serve that directory at `/demo/`. Configure the host to serve
`/demo/index.html` for demo client routes, retaining normal file serving for
`assets/`, `avatars/`, `channel-logos/`, `media/`, `live-worker.js`, `theme.js` and
the posters `open-worlds.webp` and `short-takes.webp`.

## Cloudflare preview

The [site deployment guide](../site/DEPLOYMENT.md) covers the public website,
the demo at `/demo/`, and the R2 media bucket.

## Media and Live TV

[media.json](media.json) and [artwork.json](artwork.json) record source files,
authors and rights. The demo uses Blender Studio’s original project logos to identify
the films and series. The logos have their own rights notice in the credits.
Spring’s logo is dark, so the client shows its title as text over artwork.
The media script prepares portrait posters and widescreen
stills, with WebP copies of each at the widths the client asks for
([pictures.ts](../web/src/pictures.ts)) narrower than the picture, creates seekable 720p MP4s with seek previews (thumbnail sheets made as the server makes them) and packages the shorts the live channels play as 720p
HLS segments. When a video changes, the next run makes its previews and segments again.
It goes by the files' dates, so keep them when copying the folder (`cp -Rp`). Widescreen films keep their original framing in the 1280 × 720
video. *Agent 327: Operation Barbershop* uses Blender's published 720p video and
artwork as supplied, with on-demand playback only. These generated files stay
out of Git. Each encode and its derived images carry the source license, including
ShareAlike for *Gran Dillama*, *Cosmos Laundromat: First Cycle*, and the *Singularity*
stream sourced from Blender's PeerTube channel.

[metadata.ts](metadata.ts) records principal cast and crew, known release dates,
and illustrative demo age ratings. The demo uses those credits on title pages
and for person search and filmographies. Each movie has five hand-picked
recommendations. The demo filters these by profile before applying the requested
limit.

The guide and the service worker use the same UTC schedule
([schedule.ts](schedule.ts)). Every channel plays the same eight shorts, so
adding channels adds no media: each cycles through its own 30- to 120-minute
blocks, each looping a reel of some of those shorts, and most are shifted by
15-minute steps so programs don't all start together. The next block starts on
time, even when the previous reel is mid-clip. A channel's segment list is laid
out the first time it's tuned. The
worker serves a rolling HLS playlist and the host serves the video files.
Browser Live TV playback needs HTTPS or localhost and an enabled service worker.
Its playhead can differ from the program clock by a few seconds due to HLS
buffering.

As Alex, choose Record series in the guide. Coming up keeps the next
three airings per series, including skips. Every third cycle of the guide
counts as new. Schedule overlapping programs on different channels to
try a conflict over the single connection. Skip one airing or change a
rule’s priority. Recorded has three playable samples. When a recording
ends it joins them, and plays the first short in its program. One that
lost the connection is listed as missed. Recording a program doesn’t
create a video, and the schedule and new recordings last until the page
reloads. A rule set to keep recordings until watched keeps them all.

The demo opens as Alex, the server owner. The profile picker can switch to
Riley or Maya, each with its own browser-local watch progress, My List,
look (theme, text size and fonts) and autoplay.
The demo starts dark, as the homepage's screenshots show it, once per browser: Light, Dark or System chosen in Appearance holds, through Reset demo too.
On the first visit, the demo saves a birthday that makes Maya eight in the
browser's local calendar. The birthday advances the age limit on
the first of that month each year. Maya's library and playback follow the age
limit, and Live TV is off while the lineup is above it.
Alex can edit Maya's age limit under Settings → Users → Maya → What Maya sees.
Switch to Maya to see how the change affects her library and Live TV. Reset
demo restores her original birthday-based limit.

Downloads opens on Other devices, where Alex's iPhone and iPad show titles in
several download states. You can queue a title for a sample device and rename or
remove devices during the visit. Watch a new download move through conversion
and collection in about 26 seconds. Activity shows pending downloads and plays
from this visit. Nothing is sent to another device.

Open The Daily Dweebs and choose Request. Follow it in Requests alongside
Spring. After 20 seconds the movie plays for everyone allowed to see it.
The demo uses a local sample file and contacts no request service.
The bell tells the profile that asked when a movie or download is ready.
Riley can request it too. Maya can once Alex turns on requests in her
limits. Switch to Riley and follow Caminandes to simulate an episode
notification for Llamigos. Alex already follows it.

In Account → Profile, change the name, language and subtitle preferences.
Each profile keeps its choices in this browser. An explicit subtitle choice
for Llama Drama takes precedence over the profile default.

Each browser tab seeds sample history, logs and account dates from its start
time and keeps those timestamps through reloads. Live TV follows the current
clock. Reset demo creates a new start time and birthday along with fresh watch
progress and My List.

Den TV (Google Cast) and Living Room Apple TV (AirPlay) simulate on-demand
Play, Pause, Resume, and Stop for on-demand media. They also simulate tuning
Live TV, following program changes, moving playback between devices, and
stopping. Each device keeps its own queue, which carries a whole playlist or
a shuffled one and can be changed from the cast menu. A title cast there never
ends on its own. Choose This browser or Watch here to play the actual media. Admin
actions that would change a server, contact a service, or manage accounts
return a demo-only message.

## Navigation regression tests

With the root and web dependencies installed, run these commands from the repository root.
The suite loads the built demo and the offline web client directly in Chromium and WebKit.
It uses local media fixtures, a simulated controller and a fixed clock. No server or
film downloads are needed.

```sh
(cd web && bun run build)
(cd demo && bun run build:app)
(cd site && bun install --frozen-lockfile)
node site/node_modules/playwright-core/cli.js install chromium webkit
node site/capture/navigation.mjs
```

On Linux, add `--with-deps` after `install` if browser system packages are missing.
The Web workflow runs the same journeys. On failure, the test prints the journey name
and the element that held focus.

## Try library management

As Alex, open Movies → Collections → New collection. Name it, select Home
or Movies home and choose Make the collection. On a movie, choose More →
Add to a collection. A row appears when it has a title the viewer can see.
Arrange rows on each page and reorder libraries under Settings → Libraries.

More also offers Edit details, Choose artwork and Choose the match. Match
search uses the sample catalog. Choosing another entry changes the details
for this copy and leaves the video in place. Pick the original title again
to restore its match. The demo supports collections chosen by hand.

In Settings → Users → Maya → What Maya sees, choose libraries and labels.
Hide Family night, then switch to Maya. Spring and Caminandes disappear.
Switch back to Alex and remove that label from Spring to let Maya watch it
again. Library changes stay in this browser until Reset demo.
