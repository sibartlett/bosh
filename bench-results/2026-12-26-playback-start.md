# Playback startup, seeking and live channel changes

PERF5 compares the web player at `2464bd4f7` with the same player after
this change. All three runs of each version gave the same counts. These
measure work in React with synthetic API answers and media events in
jsdom. They don't measure elapsed time, decoding or time to first picture.

| Work counted | Before | After |
|---|---:|---:|
| Audio and subtitle labels formatted from opening a movie through the playing event | 12 | 2 |
| Additional labels formatted during a seek | 8 | 0 |
| Live player renders with the first session through opening its reader | 2 | 1 |
| Live player renders with the next session through opening its reader after Channel up | 2 | 1 |

The movie has one audio track and one subtitle track. The player asks to
play once and reports the seek at 600,001 ms in both versions. The menu
still follows changes to the words and the work's audio tracks. Channel up
stops the first session on purpose and opens the second stream once. A raw
stream can still fall back to HLS and start raw again on Try again.

## Repeating the comparison

Use Node 22.23.1 and Bun 1.4.4. In a scratch copy of each revision use
this change's tests in `web/src/player/watching.test.tsx` and
`web/src/live/watching.test.tsx`. Run `bun install --frozen-lockfile` at
the root and again in `web/`, then `bun run generate` in `web/`.

- In the movie test replace both `expect(counts()).toEqual([1, 1]);`
  lines with `console.log(counts());` on both revisions. Sum the first
  pair for startup and subtract it from the second pair for the seek.
- In `web/src/live/player/LivePlayer.tsx`, after assigning `session` from
  `watching`, add `if (session) console.log("render", session);`. Just before
  `let opened: Stream;` add `console.log("open", watching.session);`.
  In the Channel up test count each session's renders up to its first
  open. Ignore renders after that, such as guide refreshes.

Run three times from `web/` and check that all three tests pass.

```sh
bun x vitest run src/player/watching.test.tsx src/live/watching.test.tsx \
  -t 'reuse track labels|channel up opens|raw channel that falls' \
  --maxWorkers=2 --reporter=verbose --silent=false
```
