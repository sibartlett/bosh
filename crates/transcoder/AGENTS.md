# Transcoder

Follow the [repository instructions](../../AGENTS.md). Keep Pley's file layout and attribution intact.
Make changes in the existing modules. See the [README](README.md) to run the service locally.

- **Which process owns the change?** The [server](../playback/src/decide.rs) decides how to play a copy.
  The transcoder runs FFmpeg. Start with [plan.rs](src/plan.rs) for encoders, filters and command lines,
  [job.rs](src/job.rs) for HLS jobs and [http.rs](src/http.rs) for endpoints.
- **Keep the HTTP contract in sync.** Check the [wire types](../transcoder-api/src/lib.rs),
  [server client](../playback/src/transcoder.rs) and [protocol](../../docs/TRANSCODER.md) together.
  The [server and transcoder ship together](../../specs/practices.md#api-stability). Keep the protocol
  specific to that release. Consider both [managed and external mode](../../docs/TRANSCODER.md#managed-and-external-mode).
- **Test beside the change.** From the repository root, run `cargo nextest run -p transcoder` for a
  focused pass. [testing.rs](src/testing.rs) explains which tests skip missing FFmpeg capabilities
  and when to set `BOSH_TEST_FFMPEG=1`. Identify any [hardware checks](../../specs/hand-checks.md)
  the owner still needs to run.
