# Collecting downloads during conversion, December 29, 2026

- JF25c local build on `ad608517c6f74732ecc71a57177f2f8392bab7ed`, with the
  changes for #1145. Debug server and transcoder, production web build.
- macOS 27.2.1 on Apple silicon, local disk. Headless Chrome 159.0.8154.113
  with a service worker and a fresh browser context for each run.
- Separate disposable server, account, library and conversion cache per run.
  Only loopback traffic was allowed. Builds were running on the same host.

## Time from choosing Download

| Order | Collection | First verified chunk | Ready offline |
| --- | --- | ---: | ---: |
| 1 | During conversion | 6.86 s | 22.90 s |
| 2 | Finished file | 13.94 s | 29.39 s |
| 3 | Finished file | 19.66 s | 35.19 s |
| 4 | During conversion | 6.70 s | 22.35 s |

Starting during conversion saved 6.49 s in the first pair and 12.84 s in
the reverse pair. These are individual observations. Conversion time varied
under load. Short files and clients connecting after conversion may see no gain.

### How to repeat it

1. Make a synthetic movie, let the file settle and scan it into a new movie library.

   ```sh
   ffmpeg -f lavfi -i testsrc2=duration=126:size=1280x720:rate=24 \
     -f lavfi -i sine=duration=126 -c:v libx264 -preset ultrafast \
     -ac 2 -c:a aac 'Sample (2025).mp4'
   ```

2. In Playwright, remove `ServiceWorkerRegistration.prototype.backgroundFetch`
   in an init script. Headless Chrome accepts the job but never fetches it.
   For the finished-file control only, also remove `Navigator.prototype.locks`
   so the same web build waits for the completed file.
3. Open Downloads, wait for the worker to be ready and reload. Open the movie
   and choose 720p, leaving Original off. Before submitting, set the page's
   network conditions to 2,500,000 bytes/s down, 1,000,000 bytes/s up and 20 ms latency.
4. Start a monotonic timer before clicking Download. Poll the `downloads` store
   in `bosh-downloads` about every 100 ms. Record the first positive `have`
   and the first `on_device`. Each run fetched six successive ranges exactly
   once, five of 8 MiB and a final short one, 46,304,470 bytes in all.
5. Stop the server, close the page, take the context offline and open Downloads
   in a new page. In every run the movie played from a local blob, reported
   126.02 s duration and played past 111 s after a seek to 110 s.

## Interruption and recovery

In another run the first chunk was kept at 6.77 s. Closing the page, going
offline and reopening Downloads left the record collecting with no playable
movie. After reconnecting, the first range started at byte 8,388,608. The
six ranges covered the file once. It was ready at 26.25 s and passed the
same playback and seek check with the server stopped.

## A second Bosh device

After one browser collected the movie, we closed it, registered a second
device on the account and sent it the same 720p download from the first.
The server returned `ready` immediately. Check-in for the second device
returned `collect` with the first conversion's attempt id. A fresh Chrome
context using the second device id fetched the six ranges once each. With
the server stopped it passed the same offline playback and seek check.

The separate `downloads::progressive::real_progressive_mp4` test passed
with both a managed transcoder and an external one. Each produced
18,518,258 bytes, with a full chunk available before the end of conversion.

## Moonfin and the cache

Ran the [Moonfin request check](../tools/jellyfin/moonbase_similar_progress.py)
(`converted` with a second session and a 600 s synthetic movie) against
a separate fresh Bosh server. The Moonfin 3.2.0 mobile 360p request returned
its first byte at 0.53 s and ended at 43.61 s. Progress isolation and
disconnecting a second reader passed. FFmpeg decoded the fragmented MP4
(H.264 at 640 × 480, stereo AAC). A new play session got identical bytes
with no new conversion.

## Still to check on hardware

[CLI-22, CLI-23 and CLI-35](../specs/hand-checks.md#clients) remain open.
These runs cover desktop browser storage and the Moonfin request format.
They leave iPhone eviction, Android Background Fetch with the app closed
and progress in the native Moonfin app to the device checks.
