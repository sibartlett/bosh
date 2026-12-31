# Practices

Status: **draft**. Expect changes. In use: the repository, Rust, the
database, testing, CI and review. The release workflow is built, and
[RELEASING.md](../docs/RELEASING.md) says how to use it; the first release
and security reports come with phase 1d.

How the server is built, tested, versioned and released. It takes Pley's
practices ([AGENTS.md in
Pley](https://github.com/pley-media-server/pley/blob/master/AGENTS.md),
[RELEASING.md](https://github.com/pley-media-server/pley/blob/master/docs/RELEASING.md))
as a starting point. [AGENTS.md](../AGENTS.md) covers how work moves. At the public release
this page also gives `CONTRIBUTING.md` and `SECURITY.md`.

Contents: [From Pley](#from-pley) · [The repository](#the-repository) ·
[Rust](#rust) · [The database](#the-database) · [API
stability](#api-stability) · [Testing](#testing) · [Devices](#devices) ·
[CI](#ci) · [Versions](#versions) · [Releases](#releases) · [Security
reports](#security-reports) · [Docs](#docs) · [Review](#review) · [Open
questions](#open-questions)

## From Pley

For branch names, commits, pull request titles and labels, follow the
[batch instructions](../AGENTS.md#a-batch-end-to-end). See [Screenshots](../AGENTS.md#screenshots)
for what to capture and [What needs approval](../AGENTS.md#what-needs-approval) for what waits.

- **Writing**: American English is the default language for everything:
  code (names of types, functions, fields, routes, settings, files),
  comments, docs, commit messages and the interface's English words
  (color, favorite, center, license, canceled, catalog, -ize). Only a name
  from outside keeps its own spelling (XMLTV's `<programme>`, an outside
  API's field). See [Docs](#docs) for writing guidance.
  A spelling check runs in CI.
- **Languages**: every word people read goes in the English catalogs,
  never the code, from the first commit (the server's in
  `crates/i18n/locales`, by a key of what it says, such as
  `connections.didntOpen`; the web client's in `web/src/locales`, by
  area, with a lint and tests that fail on words in the code and on keys
  missing or unused: [web.md](web.md#languages)); dates and numbers go
  through the language shown. Other languages are added for the version 1 release
  (GEN-4); from then, each change puts its words in every language as its
  last step, and the checks fail when a language misses a key.
- **Notes to the maintainer** (open questions, to-dos, test logs, a
  person's devices or addresses) only in ignored files
  (`docs/QUESTIONS.md`, `docs/*.local.md`, `notes/`), never in tracked ones
  (hand checks' results aside: [Devices](#devices)).
- **Screenshots and recordings** other than a pull request's own are shown
  to the owner before they're published.
- **Licensing checks**: `cargo deny` and Pley's license script for Rust, and
  the same for the web app's packages ([the overview's
  rule](overview.md#rules-for-every-part)).
- **Changelogs**: a line under `## [Unreleased]` in
  [CHANGELOG.md](../CHANGELOG.md) saying what changed as a user sees it.
  Until 0.1 is released, that section is an outline of what 0.1 has, and
  changes need no line.
- Line endings LF, except `.ps1`, `.cmd` and `.bat`.

## The repository

One repository, under the project's own GitHub organization once it has a
name:

| Path | What |
|---|---|
| `crates/` | The server's crates ([the overview's parts](overview.md#parts)), the transcoder and `transcoder-api`; each crate's tests, fixtures, fakes and recorded answers with it |
| `web/` | The web client |
| `demo/` | The browser demo: the web client over a local stand-in for the API |
| `site/` | The public website, user guides and demo |
| `mockups/` | The design mockups ([DESIGN.md](../DESIGN.md)) and the brand |
| `deploy/` | Docker, Synology, systemd, launchd |
| `scripts/` | Building, packaging and the repository's own checks |
| `tools/` | Measuring on real machines: first-impression timings, iroh's bench |
| `bench-results/` | Results of runs on real machines, hand checks among them |
| `specs/` | These specs |
| `docs/` | [Code map](../docs/code-map.md), [transcoder protocol](../docs/TRANSCODER.md) and [releasing](../docs/RELEASING.md) |

Not there yet: native apps (from phase 6, each with its own version),
and packaging for Windows and Unraid.

**Formatting**, Bosh's own rather than Pley's "no Prettier": Prettier for
the web client, the mockups, the scripts and the YAML, at a width of 120
as `cargo fmt` (`bun run format` at the root; CI runs
`bun run format:check`). Markdown stays as written.

**File sizes**: a Rust, TypeScript, JavaScript or CSS file has at most 2,000
lines, or 3,000 for a test (under `tests/`, or `*.test.*`), so that it can be
read whole and two branches seldom change the same one. Every line counts, a
Rust file's own tests included. The files already longer are in
[`scripts/long-files.txt`](../scripts/long-files.txt), and can't grow past the
number there. A shorter one passes, with a reminder to lower its number. When
a change takes a file over, first consider moving out a part that does one
job. If the file truly has to be longer, raise its number in that list, or add
it, and give the reason in the pull request. `crates/transcoder`, which
mirrors Pley's layout, and the mockups are exempt.
[`check-file-sizes.mjs`](../scripts/check-file-sizes.mjs) says what's covered.

## Rust

- **Edition 2024**, built with the stable Rust pinned in
  `rust-toolchain.toml`, moved forward on purpose; the minimum version
  is that one, since only the project builds the server. The Docker image
  is built in that version's own image: `bun scripts/pin-images.mjs` moves
  it after a change, and a test fails until it does.
- **Lints**: `cargo clippy --workspace --all-targets` with warnings as
  errors in CI, then `cargo clippy -p bosh`, which finds code that only
  tests still use; `cargo fmt` at a width of 120.
- **No `unsafe`**: `unsafe_code = "forbid"` for the workspace, allowed
  only in a crate that names why (a platform call with no safe wrapper),
  each block with a comment saying why it's sound.
- **No panics on input**: nothing from outside (requests, files, providers,
  paired servers) reaches an `unwrap`, `expect` or an index that can fail.
  Errors are types in libraries (`thiserror`) and carry context at the
  edges.
- **API handlers** are registered with the `api` crate's own `routes!`,
  never `utoipa_axum`'s, which makes the crate take far longer to compile
  ([why](../crates/api/src/erased.rs)). The `jellyfin` crate's are
  registered with its own `get`, `post` and `delete`, not axum's, and those
  chained after them with `erased` ([how](../crates/jellyfin/src/erased.rs)).
- **Queries** checked against the schema at build time (`sqlx`, with its
  offline data committed, so builds need no database).
- **SQLite's build flags**, and why it has them, are in
  `.cargo/config.toml`: build from the repository, so that Cargo reads it.
- **Logging** with `tracing`, never a secret, token, address with a key in
  it, or a person's viewing at levels above `debug`
  ([ops.md](ops.md#logs)).
- **Time is given, not read**: every part takes a clock (and a source of
  random numbers) from what starts it, never the system's directly, so
  tests run the queue, the scheduler, recordings, quiet hours, birthdays
  and expiry at any time they like, in milliseconds. A lint forbids
  `SystemTime::now`, `Instant::now` and `chrono`'s equivalents outside the
  `context` crate.
- **Nothing blocks the async threads**: hashing, picture resizing, parsing
  large files and anything else that holds a processor runs on one bounded
  pool of threads, sized to the processors the server may use, apart from
  the async runtime's, in the `jobs` crate; the queue's processor resource
  is a share of that pool
  ([overview.md](overview.md#work-and-the-scheduler)). Three kinds of
  short work take turns of their own on the runtime's blocking threads
  instead, so they never wait behind a scan's pictures: hashing a
  picture and compressing a large answer ([api.md](api.md#caching)), two
  of each at once, and searching, ordering a library, reading a picture's
  size and making the [API's document](api.md#the-openapi-document)
  (`CpuPool::run_soon`), as many at once as the pool has threads. Work
  whose caller goes away while it waits never runs. One
  kind of long work runs there too, one at a time and apart from those
  turns, so it holds none of them: building search's [index of
  slips](catalog.md#search). Blocking file and
  database calls go through their async wrappers. Reviews check it, and a
  test runtime warns when a task holds its thread too long.
- **Request ids**: each request gets an id where it enters (the API, the
  Jellyfin- and Plex-compatible APIs, federation, a queued job), carried
  in a header to the transcoder, the read proxy and paired servers, and
  on every log line it causes ([ops.md](ops.md#logs)); the `context`
  crate makes them.
- **Pictures** are decoded and resized in Rust (`image` and
  `fast_image_resize`, MIT or Apache-2.0), with their size and dimensions
  checked before decoding; never libvips (LGPL) or ImageMagick.
- **Dependencies**: permissive licenses only (`deny.toml`), few and
  well kept; a new one says why in its commit.

## The database

- **One file, tables by part**: `db` holds the connections, the one
  writer and the migrations; each part's migrations live with that part
  and touch only its tables ([overview.md](overview.md#data)).
- **Migrations** go forward only, numbered, one per change, and run at
  start after the before-upgrade backup ([ops.md](ops.md#upgrades)).
- Each is tested on a database made by the previous release, in CI, and
  timed on one at the target library size; one that takes more than a
  few seconds there runs its slow part in the background after start, so
  start stays quick ([the overview's targets](overview.md#quality-targets)).
- A migration never deletes people's data it can't rebuild; one that
  drops something says so in the release notes.
- A patch release never migrates ([Versions](#versions)).
- **One baseline, for the first release.** On 2026-12-26, just before it,
  the migrations were squashed into one baseline
  (`crates/db/migrations/20270700000000_baseline.sql`), with nothing kept
  for data, builds or clients from before it: no backfills, no "read
  again" passes, no fallbacks for older servers or transcoders. A
  database from before it isn't upgraded (the server says it's from
  before the baseline, and doesn't start): start again from an empty data
  folder. A backup from before it isn't restored, and reads as a newer
  version's. The baseline never changes: migrations are added after it,
  each the next number, by the rules above.

## API stability

- `/api/v1` changes only by adding, as [api.md](api.md#versions) says;
  the OpenAPI document is made from the code, committed, and CI fails when
  it changes in a way `v1` doesn't allow.
- Until the first release, `/api/v1` changes with the web client, its
  only client ([api.md](api.md#versions)).
- The federation protocol follows the same rule, with its own version
  ([pairing.md](pairing.md#versions)). The transcoder protocol is the
  same release's only: the server and the transcoder are built together,
  and neither keeps fields or fallbacks for another release's
  ([ops.md](ops.md#upgrades)).
- The Jellyfin- and Plex-compatible APIs follow Jellyfin and Plex: their
  tests ([Testing](#testing)) are what keeps them working.

## Testing

| Layer | What | Where |
|---|---|---|
| Unit | Each crate's rules: decisions, matching, scoring, limits, rows | `cargo nextest run`, every change |
| Conformance | Each role's suite (`sources_api`, `live_api`, `automation_api`) against every integration with that role; `GuideSource`, `MetadataProvider` and `Notifier` have none, so their integrations have tests of their own ([integrations.md](integrations.md#testing)). Planned: the recorded answers of the client API ([the overview's clients](overview.md#clients)) | Every change |
| Server | The `bosh` program started, asked and stopped, without a real transcoder; in the crates' tests, scanning made-up folders, playing against a fake transcoder, Live TV against fakes. The transcoder's own tests run FFmpeg where it's installed. Planned: a running server with a fixture library of short test files, playing direct and converted, and pairing two servers over iroh on one machine | Every change |
| Web | Vitest; browser journeys, by Playwright against the built client and the demo's data; Playwright against a running server, not built yet ([web.md](web.md#testing)) | Every change to the web app or the API |
| [Jellyfin comparison](../docs/jellyfin-comparison.md#running-in-ci) | Bosh and Jellyfin 12.4 with the same generated movies and disposable accounts | Locally, weekly on the default branch and by hand there |
| Other tools | Authelia and Authentik in Docker, when the files [their workflow](../.github/workflows/sign-in-providers.yml) lists change; tsidp needs a tailnet, so it's tried by hand ([accounts.md](accounts.md#testing)). Not built yet: Jellyfin's SDKs, Home Assistant ([jellyfin.md](jellyfin.md#apps-tested)); Plex's OpenAPI document and Kometa ([plex.md](plex.md#testing)). Apps' calls replayed in the crates' tests stand in for some ([jellyfin.md](jellyfin.md#apps-tested)) | Every change to those crates |
| Migrations | The schema on a new database, and a database from before the baseline refused; upgrading one made by earlier migrations, for some that move what's kept, and the previous release's, once there are any (planned) | Every change to the schema |
| Benchmarks | The quality targets: memory, listings, first scan, start, against a generated library at the target size; not built yet. By hand, `tools/first-impression` times a real server, an ignored test (`crates/api/tests/it/bench.rs`) times the main pages on a large generated library, and the [library benchmark](../bench-results/README.md#library-regressions) compares catalog CPU time, elapsed time and peak memory at three sizes | Nightly, and before a release; a slip of more than 10% fails (planned) |
| Devices | The two tiers in [Devices](#devices), and the apps in [jellyfin.md](jellyfin.md#apps-tested), by the checks in [hand-checks.md](hand-checks.md) | By hand: critical ones for every phase and release, secondary ones before a release, and those a pull request names ([Review](#review)) |

- Parsers of what comes from outside are fuzzed in their unit tests: the
  transcoder's (Matroska, MP4 and fragmented MP4, Dolby Vision and HDR10+
  metadata, MPEG-TS edits), the scan's (movie file and folder names,
  which files a walk keeps, NFO files, subtitle files' names, language
  codes, pictures' headers, lossless WebPs decoded) and Live TV's (HLS
  playlists, fragmented MP4 segments). Each test runs its parser on inputs from a fixed seed (random
  bytes and text, and valid inputs changed) and fails at the first that
  panics, takes more than 10 seconds or holds more memory than it may (a
  counting allocator in their test builds), naming the case and its input.
  Playback's language codes have a smaller check of their own, without the
  memory count, its cases timed together. A few thousand cases each keep
  CI to seconds; to look further on your own computer,
  `BOSH_FUZZ_CASES=<n>` runs `n` cases of each and `BOSH_FUZZ_SEED=<n>`
  other ones, best in a debug build, which checks arithmetic for overflow
  (`BOSH_FUZZ_CASES=100000 cargo test -p scan --lib`). An input that fails
  is fixed in the parser and added to its tests. The transcoder's tests
  that run FFmpeg are skipped where it isn't installed, unless
  `BOSH_TEST_FFMPEG=1`.
- A crate's integration tests are one test program, `tests/it/`: its
  `main.rs` declares a module for each area (`mod queue;`), and helpers
  they share are a module of it too (`tests/it/common/`). A program
  links against the whole server, so one a crate keeps CI's builds
  short; nextest still runs each test in a process of its own, and names
  it by the program and module (`jobs::it queue::…`). Unit tests stay
  beside the code they test, except in the `api` crate.
- The `api` crate has no unit tests: with even one, Cargo compiles the
  whole crate a second time. Cargo wouldn't build a
  test in its library (`test = false`), so `scripts/check-rules.mjs`
  refuses one. What would be unit tests are in
  `crates/api/tests/it/parts/`, named for the file they test. Test through
  the API where you can. To test something the crate keeps to itself, make
  it `pub` in its private module and name it in
  [`testing.rs`](../crates/api/src/testing.rs), which only the crate's
  `test-util` feature compiles.
- Outside services are never called in CI: TMDB, providers and IPTV are
  fakes or recorded answers.
- A test that fails is fixed, never weakened or skipped to pass; a test
  that's wrong says why in the commit that changes it.
- What can't be checked (no device to hand) is said plainly in the pull
  request and the release notes, never claimed.

## Devices

Checked by hand, in two tiers:

| Tier | Servers | Clients | When |
|---|---|---|---|
| Critical | A Synology DS920+ (the package, and the Docker image in Container Manager), the reference machine for the benchmarks; macOS on Apple silicon (the archive, and the Docker image) | Apple TV, iPhone, iPad, Mac | Every phase's "done when" and every release; a release doesn't ship without them |
| Secondary | Linux and Docker on a Proxmox server; Windows on x86-64 and on ARM64, in virtual machines; Raspberry Pi 4 and Pi 3 | Fire TV; a Samsung or LG TV as a DLNA cast target, if DLNA is taken on | Before a release, as time allows; the release notes say which were checked |

- **Hardware encoding**: Intel Quick Sync on the Synology (in the package,
  and in Docker with `/dev/dri` passed through) and VideoToolbox on the
  Mac's archive are critical. Docker on the Mac has no hardware encoder,
  so it checks the image's software path. NVIDIA and AMD are built and
  tested in CI and checked by beta testers.
- **Benchmarks** (planned) run nightly in CI for trends, and on the DS920+ before a
  release: the quality targets are met there
  ([the overview's targets](overview.md#quality-targets)).
- Linux needs few hand checks: CI builds and runs it, and the Docker image,
  on every change.
- **Results** of hand checks and measurements, unlike Pley's test logs,
  are tracked, in `bench-results/` ([hand-checks.md](hand-checks.md#results)):
  they name kinds of machine, never addresses, host names, user names or
  keys.

## CI

- **Before review**, fetch `origin/main` and run `bun scripts/check.mjs` from the root. It compares the working
  tree with the branch point, including staged, unstaged and untracked files outside Git's ignores. Use
  `bun scripts/check.mjs --all` to run every group. It reports failures together and exits unsuccessfully if
  any check failed. Run `bun install --frozen-lockfile` at the root, in `web/` for client or site work, and
  in `site/` for site work.
  - Always: formatting, spelling, repository rules, [file sizes](#the-repository) and the scripts' tests.
    Run `bun run format` to fix formatting.
  - Server paths: Rust formatting (`cargo fmt --all` to fix), Clippy, nextest (four tests at once to leave room
    for other worktrees), doc tests, SQLx against a fresh temporary database, cargo-deny and crate boundaries.
    Install nextest with `cargo install --locked cargo-nextest`. See [migrations](../crates/db/migrations/README.md)
    for the SQLite CLI and refreshing saved queries.
  - Of the tools, only `tools/iroh-bench` belongs to the Rust workspace. A change to it alone runs
    Rust formatting, Clippy on the tool, cargo-deny and the crate boundary check. Changes to shared Rust
    inputs such as `Cargo.lock` still run all the server checks.
  - The [Jellyfin comparison tests](../.github/workflows/jellyfin-tests.yml) need Python 3.11 or later
    on Linux or macOS. They run for changes to the comparison tools, script or workflows, the endpoint
    table and the Jellyfin crate's source. Run `python3 -m unittest discover -s tools/jellyfin` from the root.
    These tests check the recorded results and routes without starting either server.
  - Client, demo, API or OpenAPI changes: web checks, build and size limit, then demo checks and tests. Site
    changes run the site build and guide checks.
  - Run the browser checks separately. Run the [navigation tests](../demo/README.md#navigation-regression-tests)
    when a change touches focus or the keyboard, and the startup check below for startup changes.
- **The Web workflow** runs client checks and tests in one job. Beside it, the build job builds the client and
  demo, tests the demo, startup and navigation, then builds the site with the demo and checks the guides.
  One of those browser checks failing doesn't skip the rest. The size limit is checked whenever the client builds.
  - In `web/`, `bun run check:size` prints the [initial JavaScript](web.md#performance) files of the last
    `bun run build` and fails above [250,000 bytes](../web/scripts/initial-js.mjs). `bun run check:size:bun`
    does the same for a build made with Bun, as Docker's is, whose sizes differ slightly. It leaves `dist/`
    alone. CI and `bun scripts/check.mjs` run both. `bun run build` has no limit, so an image or a release
    never fails on size.
  - After `bun run build`, with the site dependencies installed, run
    `node site/node_modules/playwright-core/cli.js install chromium` once from the root (add
    `--with-deps` on Linux if needed), then `node site/capture/startup.mjs`. The
    [startup check](../site/capture/startup.mjs) opens the built client with a sample profile and
    taps the user menu when the first movie appears. It fails if Home or the menu never appears, or if the
    page reports an error, and prints the errors. It also fails if the page requests a script its HTML
    doesn't name before the first movie and the user menu button show, since the size limit misses it.
    From Home, fetch ahead only once those show, in idle time or on hover. An effect that runs as Home is
    drawn is too soon. A separate opening checks the same rule with Downloads allowed and a
    simulated installing worker, and checks that the page does request Downloads afterward.
    Compare the median and 95th percentile from navigation to each on the same computer and browser
    version. The timings vary with load, so only the byte budget gates performance in CI.
    See the [baseline](../bench-results/2026-12-26-web-startup-baseline.md) for the conditions.
- **Repository rules** run on every pull request, including description and label changes, and check it as
  it is by then. No run cancels another. For `visible`
  pull requests that aren't drafts they require a matching before and after pair on desktop, phone and TV (desktop and
  phone when the change is to the public website and nothing the client shows). Reviewers check the
  content and coverage. They also run on `main`, where two pull requests that passed alone can break a
  link between them. The job checks [file sizes](#the-repository) too. The rules check migration numbers
  against the base, commit and pull request attribution lines, and emoji in client and website sources, and refuse a
  [test Cargo wouldn't build](#testing).
  They also check local links and images in Markdown and MDX, written as Markdown or HTML, against repository
  paths, and links to headings in Markdown files. The guide checks (`bun run check:docs`) cover published routes. Each `AGENTS.md` needs a neighboring `CLAUDE.md`
  containing only `@AGENTS.md`, including at the root.
  The local command checks commits too. Only CI has the pull request description. The English catalog check
  flags known product examples and placeholders. Reviewers still check whether a name is needed, including
  in the mockup. Web lint rejects download attributes and device save pickers.

- On every change: Linux, macOS and Windows (x86-64 and ARM64) build and
  run the tests for what changed; the web app's checks; the licenses; the
  spelling; the formatting; the OpenAPI document; the translations. The
  tests run with cargo-nextest (`.config/nextest.toml`), each in a
  process of its own and tests from every program side by side; one that
  runs for over 10 minutes is ended and named, rather than holding its
  job to the job's limit. The doc tests run after, with `cargo test
  --doc`, when tests failed too (but not when they didn't build), so
  one run lists every failure. CI's test builds keep line tables only of
  the debug info, and a panicking test prints its backtrace with file
  and line; errors capture no backtrace. Windows (`.cargo/config.toml`,
  for every build there) and Linux link with rust-lld: on Linux, the
  toolchain's default on x86-64, and on ARM64 in CI's test jobs only.
  Nextest runs the binaries listed by the build step without rebuilding
  them. Windows keeps builds and temporary files on a Dev
  Drive, which the virus scanner doesn't hold up; when one can't be set up,
  the job warns and goes on in an ordinary folder. On Windows and macOS,
  the slowest, the tests run on two runners for each architecture: `api`,
  `jellyfin` and `bosh` on one, the server's other crates on the other. On Linux the tests'
  temporary files are kept in memory.
- CI and `bun scripts/check.mjs` give the tests a new temporary
  folder for each run (`BOSH_TEST_DB_DIR`, a full path). A test that needs an
  empty, migrated database takes it from `db::migrated` (the `db` crate's
  `test-util` feature), which copies one kept in that folder. Without the
  folder each makes its own from scratch. Tests of migrating itself open
  their own.
- Clippy, the sign-in provider tests and the Linux and macOS server
  tests use mr boxington (`mbx`) to cache Cargo's `target/` and registry.
  Windows server tests use Cargo and `rust-cache` to reuse dependencies
  separately for each architecture and half of the crates. Only pushes to `main` save these
  caches. Pull requests and manual runs can restore them.
  A cache that can't be fetched is a warning, and the job builds without it.
  `mbx` itself is fetched first, with a warning for each try that fails, and
  checked against a pinned SHA-256. If every try fails, the copy in its cache
  is used. Each workflow that uses it sets its version and that sum.
  `rust-cache`'s keys include a hash of the root `Cargo.toml`'s dev and test profiles.
  mbx's cache keeps a dependency's older builds beside its new one, so the server tests and Clippy name theirs
  by a hash of the crates from outside and how they're compiled, and start afresh when it changes.
  Each half of the macOS tests has its own.
  The sign-in providers and the package builds have a number to raise by hand (`cache-generation`).
  The [server cache measurements](../bench-results/2026-12-28-server-cache.md)
  show how to time restores, builds, tests and saves from the job logs.
- The macOS tests take the longest to build, mostly the API crate, which
  nearly any change compiles again. To shorten that it has
  [no unit tests](#testing), which would compile it twice, and its handlers
  are [registered erased](#rust).
- SQLx checks the saved queries in parallel with Clippy. Its own
  `rust-cache` keeps the SQLx CLI with SQLite support and compiled
  dependencies. The job always migrates a new database and checks the
  workspace against it.
- The Web workflow keeps the navigation tests' browsers, by Playwright's
  version and the Ubuntu release, and the system packages they need, by the
  runner image's version too. With none kept for the image, or if they don't
  install, it downloads the packages from the runner's Ubuntu mirror. A pull
  request or a release branch saves these for itself alone, and can restore
  `main`'s.
- The caches share a limit of 65 GB, set in the repository's Actions
  settings. After a push to `main`, the Server workflow deletes the
  replaced mbx caches of the jobs that keep incremental state (the server
  tests, Clippy and the sign-in providers), which leaves room for the
  package builds'. A pull request on other dependencies than
  `main`'s then builds the server tests and Clippy from scratch, until it's merged or brought up to date.
- Before a release, and nightly once that is built: everything above, plus the Docker
  images for x86-64 and ARM64, the Synology package, the Windows
  installers, the other tools' tests and the benchmarks. The release
  workflow publishes only a commit the Server, Web and Repository
  workflows have passed on, and builds the images and the packages
  itself; the rest isn't checked by it yet.
- CI has no secrets of its own. Releases carry [no project
  keys](scanning.md#project-keys), and are signed as the workflow, with no key
  to keep. One added later (the Windows installer's certificate) goes in a
  GitHub environment that only release branches can use, never reachable from
  a pull request's build.
- **When checks run**: on pull requests and on pushes to `main`, each
  workflow for the paths it covers, macOS included, except for the pull request rules above. The Server, Web
  and Repository workflows, which a release needs, also run on pushes to
  `release/**`, for the same paths as on `main`. So do the [benchmark checks](../.github/workflows/iroh-bench.yml)
  and Jellyfin comparison tests. Repository runs the scripts'
  tests there, as Repository rules does elsewhere. A new push
  to a pull request cancels its running checks, but for Repository rules; runs on pushes to `main`
  and release branches are never canceled. See [Merging](../AGENTS.md#merging) for when to update a branch.
  Pull requests
  from forks run with `pull_request` (never `pull_request_target`), a
  read-only token and no secrets.
- The [Jellyfin comparison](../.github/workflows/jellyfin-comparison.yml) runs separately
  on the public repository's default branch. It runs weekly and by hand, never as a
  pull request or release check. See [running and investigating it](../docs/jellyfin-comparison.md#running-in-ci).
- **Development builds**: the Packages workflow builds
  the archives, the Synology package and the Docker images on pushes to
  `main` and pull requests that change the packaging (`deploy/`, `scripts/build.sh`,
  `scripts/build-spk.sh`), macOS's archive included, and by hand. Its jobs are in
  [build-packages.yml](../.github/workflows/build-packages.yml), which the
  release workflow runs too.
  Validation and development builds reuse mbx per archive target and
  Docker layers per architecture. Only pushes to `main` save them.
  An image to publish takes the Debian packages of the day, never a kept layer.
  Only a pull request's Docker images are compiled with fewer
  optimizations, to save time.
  Only manual runs on `main` publish to `ghcr.io/<owner>/bosh:main` and
  `:sha-<commit>`. The job with permission to publish copies the two
  tested OCI archives by digest without rebuilding them. The image takes
  FFmpeg from Pley's published FFmpeg image until Bosh builds its own from
  the same recipe.
- **Base images**: the Dockerfile pins each by digest, so they get Debian's
  security fixes only when they're moved on, which is [part of a
  release](../docs/RELEASING.md#making-a-release).

## Versions

Semantic versions for the server, one number for the server, the
transcoder and the web app it embeds:

| Change | Means | Going back |
|---|---|---|
| Patch (1.2.3 → 1.2.4) | Fixes only; never a migration | Safe: install the older version |
| Minor (1.2 → 1.3) | New features; may migrate the database | Restore the backup taken before the upgrade, with the older version |
| Major (1 → 2) | Something the owner must act on: a platform dropped, a setting removed, backups from old versions no longer read | As for a minor version; the release notes say what to do first |

- **0.x until version 1**: phase 1d's release is the first public one, 0.1;
  subsequent 0.x releases build toward the [single-server household
  release](../PLAN.md#version-1), 1.0.0. Federation follows 1.0.
  Steps 0 to 1c are tagged builds, not
  released. While it's 0.x, a minor version can change anything, and the
  release notes say what.
- **Separate from the protocols**: `/api/v1`, `bosh/federation/1`
  and the transcoder protocol keep their own versions; paired servers and
  clients check those, never the release number.
- **One place**: the workspace's version in `Cargo.toml`. The programs, the
  archives and the Synology package take it from there, and the web client
  is part of the server. `Cargo.lock` and `crates/api/openapi.json` repeat it:
  `bun scripts/release.mjs set <version>` sets all three, and a test fails
  when they differ.
- **Pre-releases**: `1.3.0-beta.1`, then `1.3.0-rc.1`, on a beta channel:
  the Docker image's `:beta`, which takes the final version too.
- **Native apps** (phase 6) each have their own version and changelog, as
  Pley's do; only the server's says anything about compatibility.

## Releases

- From a release branch (`release/1.3`), by a workflow
  ([RELEASING.md](../docs/RELEASING.md)): the version set in
  each manifest, the changelog's Unreleased moved under it, a tag
  (`v1.3.2`), the files built and attached, the notes from the changelog.
  It starts by hand, checks everything before anything is public, and
  waits for approval before it signs and publishes.
- Release candidates and official releases build from scratch. Only
  dependency downloads may be reused.
- **Files**, named `bosh-<version>-<os>-<arch>`: archives for Linux
  (`linux-x86_64`, `linux-arm64`, and `linux-x86_64-static`, built with
  musl) and macOS (`macos-arm64`), as `.tar.gz`; the Synology package
  (`synology-x86_64.spk`); and `SHA256SUMS`. Windows' archives and
  installers, for x86-64 and ARM64, come once Windows has been checked by
  hand. For whoever writes an app, `bosh-<version>-openapi.json` is the
  [API's document](api.md#the-openapi-document) as that version serves it.
- **Docker images** for x86-64 and ARM64, tagged `:1.3.2`, `:1.3`, `:1`
  and `:latest`. A pre-release has its own tag and `:beta`. Each tag
  moves only to a newer version, so a fix to an older line leaves
  `:latest` alone, and so does a pre-release. A final version newer than
  every other moves `:beta` too, so those who follow it don't miss it. There is no `:0`: while it's
  0.x, a minor version can change anything.
- **Built** with the release profile, which leaves out the debug info but
  keeps the symbol table, so the files stay a fraction of the size: a
  panic in the server's log names its file and line, and its backtrace
  the functions that weren't inlined. On Windows the names are in a file
  of their own beside each program, `bosh.pdb` and `bosh_transcoder.pdb`,
  which the archive carries and an installer must too. A Mac's
  cross-build of Linux (`BOSH_ZIGBUILD`) strips the names.
- **Signed**: the archives, the Synology package, the API's document and
  the Docker images carry GitHub's signed provenance (artifact
  attestations), which says which workflow and commit they were built
  from, and the files have checksums in `SHA256SUMS` ([how to check
  them](../docs/RELEASING.md#checking-a-download)). Later: the Windows
  installer, with a code-signing certificate.
- **Notes** say, for each version, whether the schema changes and how
  long migrating a large library takes ([ops.md](ops.md#upgrades)), what
  was checked on devices and what wasn't.
- **Supported**: the latest minor version gets fixes; security fixes go to
  the one before it too, for three months after a new minor version.

## Security reports

- `SECURITY.md` names a private way to report (GitHub's private reports),
  what's supported ([Releases](#releases)), and how long to expect for an
  answer.
- A fix ships before the details are public, and its notes credit the
  reporter if they want it.
- The security model ([the overview's rules](overview.md#rules-for-every-part),
  each spec's Security section) is written up in `SECURITY.md`, as Pley's
  is.

## Docs

- **Write for the next person changing the code.** Use plain [American English](#from-pley) and the present
  tense. Use the same term for the same thing across the spec, interface and code. Define unfamiliar terms on
  first use. Cut stock introductions and claims such as “handles errors gracefully.”
- **Specs** describe what someone can observe. Name the actor, trigger, result and important failure cases.
  For example, “If the token expires, the server returns 401 and the client asks the user to sign in again.”
  Separate current behavior from plans and open decisions. When a part is built, describe the shipped behavior
  in its spec, update the build notes at the top and keep remaining questions in ignored notes.
- **Comments** explain a constraint, tradeoff or surprising choice. If a reader can see what a loop does,
  explain why its order matters or leave the comment out.
- **Developer docs** give prerequisites, commands from a named directory and a way to tell whether they worked.
  Link to the rule where it lives. The [code map](../docs/code-map.md) connects specs to code and tests.
- **User docs** in [the website collection](../site/src/content/docs/docs/), for people who run the server and watch
  on it, in English and, from version 1, the languages chosen for it,
  updated in the same change as what they describe. Use Markdown by
  default and MDX for components. Follow the [writing and verification
  rules](user-documentation.md#writing-and-checking).

## Review

- Every change goes through a pull request, with CI passing.
- **Reviewed before it's opened**, in the order below, with the commands
  named (in Claude Code) or by a person. Fix each finding, or answer it in
  the pull request.
- **Simplified first**: a change that adds code has one pass for reuse
  and simplicity (`/simplify`) before the first review: delegates write
  helpers the code already has. It changes the code, so it comes before
  the review that checks it. A change that mostly deletes or rewords
  skips it.
- **In rounds**: the first review is of the whole change (`/code-review
  xhigh`); its fixes are reviewed again on their own (`high`), and so on
  until a round finds nothing important, at most three rounds. Fixes are
  new, hurried code: the first reviews found bugs CI had passed, and
  fixes brought in bugs of their own. At the third round, small and clear
  fixes are made, each with a test where it can have one, and the pull
  request says they weren't reviewed again; findings that point at the
  design (the same part breaking case after case) stop the change until
  it's decided. The pull request records each round's findings and fixes.
- **Security review** runs once after the code review rounds. Run `/security-review` in a subagent so its
  final report returns control to the batch agent. Then push and open the pull request.
- **Hand checks**: a pull request that changes what CI can't exercise on
  real hardware (watching, file systems and shares, a platform's paths,
  services, real clients) lists the checks it needs by their names in
  [hand-checks.md](hand-checks.md), and says which were run and where the
  results are (`bench-results/`). One that brings new behavior that
  depends on the platform adds or updates checks there in the same change.
- While one person works on it, they may merge their own pull requests;
  a second person's review is asked for on security, the database's
  schema, and the protocols once there is someone to ask.
- Follow [Merging](../AGENTS.md#merging) for approval, checks and the merge command.

## Open questions

None.
