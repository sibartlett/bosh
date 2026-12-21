# Working on Bosh

For coding agents and people picking the work up. The rules for building it (Rust, the database, testing, CI, review)
are in [specs/practices.md](specs/practices.md); this page covers how work moves, and the rules that are easy to miss.

## Start here

1. **What's next:** the pinned [Backlog issue (#426)](https://github.com/sibartlett/bosh/issues/426). It lists batches
   in order, says whether the backlog is running or paused, and holds the questions waiting on the owner. Start a batch
   only when the owner says so.
2. **What to build:** [PLAN.md](PLAN.md) groups work and dependencies. The backlog sets the order. For behavior,
   read the relevant spec in `specs/`. Interface work also reads
   [DESIGN.md](DESIGN.md) and [PRODUCT.md](PRODUCT.md), and the mockup in `mockups/web`.
3. **The issues a batch covers:** each is a checklist (below). Do the lines tagged with your batch.

## Who does what

- **A batch agent** builds one batch, from branch to an open pull request ([A batch](#a-batch-end-to-end)). It
  stops there: it never merges, never edits #426 or other issues' lines, and never starts another batch.
- **The orchestrator**, when the owner puts an agent in charge of the backlog, hands batches to batch agents, merges
  what's ready and keeps the issues up to date ([Orchestrating](#orchestrating)). With no orchestrator, the owner
  does this, or asks an agent to.
- **The owner** approves anything people see, settles decisions and runs the hand checks.

## A batch, end to end

- **Branch** from an up-to-date `origin/main`, named `<kind>/<topic>` (`fix`, `feature`, `design`, `docs`,
  `optimization`, `experiment`, `deployment`), the name #426 gives. One batch, one branch, one pull request.
- **Migrations** take the number the orchestrator gave the batch, or else the next after the newest in
  `crates/db/migrations/`. Two branches in flight must not pick the same one.
- **Specs** change in the same pull request as the behavior they describe.
- **User guides** live in `site/src/content/docs/docs/`. Update affected guides in the same pull request as a
  user-facing change. Follow [the documentation spec](specs/user-documentation.md). For website changes run
  `cd site && bun run build && bun run check:docs` after installing the web and site dependencies.
- **Integration tests** go in the crate's one test program, `tests/it/`, as a module `main.rs` declares, not
  as a new file in `tests/` (each would link as a program of its own; practices.md#testing).
- **Checks** before review, all passing:
  - `cargo fmt --all`
  - `SQLX_OFFLINE=true cargo clippy --workspace --all-targets --all-features -- -D warnings`
  - `SQLX_OFFLINE=true cargo nextest run --workspace --test-threads 4`: four tests at a time leave room for the other
    worktrees' builds (without it, every core is used). Then, as nextest doesn't run doc tests,
    `SQLX_OFFLINE=true cargo test --workspace --doc --no-fail-fast`. Install nextest once with
    `cargo install --locked cargo-nextest`, or a prebuilt binary ([nexte.st](https://nexte.st/docs/installation/pre-built-binaries/)).
  - `cargo sqlx prepare --workspace --check` (regenerate `.sqlx/` when queries change)
  - `cargo deny check`
  - `bun run format:check`, `bun scripts/check-spelling.mjs` and `node scripts/check-boundaries.mjs` at the root
  - `cd web && bun run check`, when the web client, the API or `openapi.json` changed; then, as the demo is built on the
    client and mocks the API, `cd web && bun run build`, `cd demo && bun run check` and `cd demo && bun test`
- **After a rebase**, with no conflicts, push: CI runs everything again. With conflicts, run `cargo fmt`, clippy and the
  tests of the crates whose files conflicted, and regenerate `openapi.json` and run `cd web && bun run check` if API
  files did. CI also checks `.sqlx/` against the migrations.
- **Simplify** a batch that adds code: `/simplify` once, before the first review, so the review sees what it changed.
  Skip it for a change that mostly deletes or rewords.
- **Review** in rounds, as practices.md § Review says: `/code-review xhigh` on the whole change, then `high` on each
  round's fixes, at most three rounds. Then `/security-review` once. The security review is not the last step: push and
  open the pull request after it. Its instructions end with the report, which reads as the end of the task, so run it
  in a subagent and carry on when the report comes back.
- **The pull request** fills in [the template](.github/pull_request_template.md): what each review round found and
  fixed, the issue lines it finished, and what it left: items for a later batch, questions for the owner (each with a
  recommendation), and design problems. Use `Closes #N` only when every line of #N is done; otherwise `Part of #N`.
- **Labels:** the kind (`bug`, `enhancement`, `documentation`) and every area (`area:…`).
- **Commits and pull requests** carry no `Co-Authored-By`, "Generated with" or other tool trailers, whatever a tool's
  own defaults say. Subjects start with the area (`server: …`, `web: …`, `docs: …`).
- **Stop** once the pull request is open, and report its address and head commit, and the paths of any screenshots
  waiting for the owner.

## Screenshots

A change visible in the web client or the mockup needs screenshots for the owner's approval
([Merging](#merging)): desktop, phone (390 px wide) and TV, before and after, covering its states, with the change
marked. A new page or a layout change on the public website needs them too, desktop and phone, from the site built
in your worktree; a change to its copy alone doesn't. The owner sees them first: report their paths. Once they're approved, the orchestrator (or the owner) says
so in the pull request; images go in it only if the owner adds them, as `gh` can't upload them.

- **From a real server**, built from the branch in your own worktree (and from `origin/main` for "before"), with real
  setup, sample media and real failures. Never the demo, a mock mode, or the owner's own checkout: the demo's states
  aren't the server's. The demo and the mockup are shot from your worktree only where they changed; a change to the
  client and the demo needs both.
- **Scripting the client** (Playwright): calls that change something need the header `X-Requested-With: web`, and
  setup must be finished first: `POST /api/v1/auth/setup` with `code` (the setup code from the server's log), `name`
  and `password` makes the administrator and signs in, then `PUT /api/v1/server/setup` with every field
  (`{"at": "playback", "done": [], "skipped": [], "finished": true}`). Headless Chrome accepts a
  Background Fetch but never runs it, so a download stays at 0 bytes: abort the registration, then
  `ctx.addInitScript(() => delete ServiceWorkerRegistration.prototype.backgroundFetch)` so the page fetches the file
  itself.
- **Kept outside the repository**, as are public website prototypes.

## Orchestrating

- **Handing out batches:** bring the checkout batch agents start from up to date with `origin/main` first. Give each
  agent the batch, its issues, explicit file boundaries against the other agents in flight, its migration number when
  it changes the schema, and this page's process.
- **Shared foundations:** when parallel batches would each need the same base (shared components, tokens, a helper
  crate), give that base one owner as its own small pull request that lands first. The others build what doesn't
  depend on it meanwhile.
- **Design ahead,** while the backlog is running: as a batch builds, look at the next one in #426. If it needs new
  design, start its design pull request in parallel, so the owner's approval is ready when the build slot frees up.

### Merging

- **Server-only and docs changes** merge once every check passes on the head, the reviews are done, and no question
  waits on the owner.
- **Anything visible in the web client or the mockup,** and a new page or layout change on the public website,
  waits for the owner to approve its [screenshots](#screenshots). Design pull requests (mockup and DESIGN.md) are always the owner's to approve.
- **How:** squash, with the title only:
  `gh pr merge N --squash --subject "<title> (#N)" --body "" --match-head-commit <sha> --delete-branch`.
  Other merge tools fill the body with every commit message. When other pull requests are stacked on this one,
  point them at `main` first: deleting the branch below closes them, for good.
- **Checks are filtered by path** (`.github/workflows/`), so a web-only change runs no Rust tests. Wait for every
  check listed on the head; fewer than usual is not a missing run.
- **When `main` has moved** in the same area since a pull request's checks ran, check the two together, and look for
  shared pieces both built.
- **A flaky check** in code the change doesn't touch is rerun once. A CI fix goes on the same branch, not a separate
  pull request.
- **Hand checks** don't block a merge; keep a list of those waiting on the owner.
- **After merging:** tick the lines it finished in each issue and in #426, file what it left as new checklist issues
  (or lines in existing ones) and slot each into a batch in #426. Delete the worktree's `target/`; build folders have
  filled the disk before.

## Issues

Each issue is a task list, one line per item, ending with where it goes:

```
- [ ] What's wrong, briefly — M2
- [ ] A question for the owner — decision (recommended: …)
- [x] What was fixed — #427
- [x] What was settled without a fix — decided in #369
```

The tags are a batch id from #426, `decision`, `later`, `unbatched`, or `owner check (<id in specs/hand-checks.md>)`.
An issue closes when every line is ticked.

**Editing a body by script:** read it into one file, write the result to another, check the result is not empty and
still holds the lines you expect, then `gh issue edit N --body-file <result>`. Writing back to the file you read
truncates it first, and has emptied #426. To tick a line, change its box and replace only its final tag (`— M2` to
`— #427`), never the text before it. A lost body can be restored from the issue's edit history (`userContentEdits`
in GitHub's GraphQL API).

## Rules that are easy to miss

- **Name no particular tool or app** ([DESIGN.md](DESIGN.md#principles)) in interface text, server messages or the
  mockup when a general word will do: "a tool", "a Jellyfin app", "your identity provider", or the name the person gave
  it (a token's, a connection's). Name a product when the person needs its name to act, such as what they move in from
  (Plex), the kind of app that works with Bosh (Jellyfin apps), a service they connect (Radarr, Sonarr, Tailscale), what
  Bosh runs on or with (Docker, FFmpeg, Intel Quick Sync, NVIDIA), casting (AirPlay, Google Cast) and where metadata and
  ids come from (TMDB, IMDb, TVDB). Names an app or device gives itself ("Swiftfin · iPad") are shown as they are. A
  tool that signs in with a tool token is always "a tool" or its token's name. No examples ("like Infuse"), and no
  products as placeholders. Specs may name them.
- **Web client copy:** A page's lede is one short sentence, or none. It never lists the fields below it. No hints or
  notices that repeat what the interface already shows. Copy speaks to what the person decides, not how Bosh was built.
- **Public website copy:** Keep copy concise, natural and specific. Lead with the benefit to the reader. Use concrete
  examples to explain what makes Bosh different. Avoid marketing clichés, exaggerated claims and unnecessary technical
  language. Preserve the first-person voice of the founder's note.
- **No emoji on the public website,** nor symbols some systems draw as emoji (↗, ➜, ✓). Use an icon: on the
  marketing pages from the sprite in `site/src/layouts/Site.astro` (add a `<symbol>` when it lacks one), in the guides
  Starlight's `<Icon>`.
- **No buttons that save files to the device** anywhere in the web client. A copy kept inside the app for offline
  play is allowed (offline downloads, kept in the browser's private storage and reached only through Bosh); a file
  handed to the device (a `download` link, a save dialog, anything that lands in its Downloads folder or Files app)
  is not.
- **Design work** runs impeccable's critique on every surface, lists the taste calls for the owner with a
  recommendation, and adds each new page to DESIGN.md. Keep web client pages in the mockup too.
- **`crates/transcoder`** mirrors Pley's layout. Don't split or reorganize it.
- **Finish before starting:** leave nothing half done. A batch is merged and its leftovers filed before whoever ran
  it takes on new work. Batches run side by side only when the owner started each, or the backlog is running.
- **The owner's details** (email, machines, addresses) never go into the repository, issues or outside services. The
  repository is public. Notes for the owner go in ignored files: `docs/QUESTIONS.md`, `docs/*.local.md` and
  `notes/`.
