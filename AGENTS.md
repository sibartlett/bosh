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

## A batch, end to end

- **Branch** from an up-to-date `origin/main`, named `<kind>/<topic>` (`fix`, `feature`, `design`, `docs`,
  `optimization`, `experiment`, `deployment`), the name #426 gives. One batch, one branch, one pull request.
- **Migrations** take the next number after the newest in `crates/db/migrations/`. Two branches in flight must not
  pick the same one.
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
  open the pull request after it.
- **The pull request** says what each review round found and fixed, lists the issue lines it finished, and lists
  what it left: items for a later batch, questions for the owner (each with a recommendation), and design problems.
  Use `Closes #N` only when every line of #N is done; otherwise `Part of #N`.
- **Commits and pull requests** carry no `Co-Authored-By`, "Generated with" or other tool trailers. Subjects start
  with the area (`server: …`, `web: …`, `docs: …`).

## Merging

- **Server-only and docs changes** merge once every check passes and the reviews are done.
- **Anything visible in the web client or the mockup** waits for the owner to approve screenshots of it: desktop,
  phone (390 px wide) and TV, covering its states. Design pull requests (mockup and DESIGN.md) are always the owner's to
  approve.
- **How:** squash, with the title only:
  `gh pr merge N --squash --subject "<title> (#N)" --body "" --match-head-commit <sha> --delete-branch`.
- **A flaky check** in code the change doesn't touch is rerun once. A CI fix goes on the same branch, not a separate
  pull request.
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

## Rules that are easy to miss

- **Never name Kometa** in interface text, server messages or the mockup. Say "a tool", or the name given to its
  token. Specs may name it.
- **Web client copy:** A page's lede is one short sentence, or none. It never lists the fields below it. No hints or
  notices that repeat what the interface already shows. Copy speaks to what the person decides, not how Bosh was built.
- **Public website copy:** Keep copy concise, natural and specific. Lead with the benefit to the reader. Use concrete
  examples to explain what makes Bosh different. Avoid marketing clichés, exaggerated claims and unnecessary technical
  language. Preserve the first-person voice of the founder's note.
- **No buttons that save files to the device** anywhere in the web client. A copy kept inside the app for offline
  play is allowed (offline downloads, kept in the browser's private storage and reached only through Bosh); a file
  handed to the device (a `download` link, a save dialog, anything that lands in its Downloads folder or Files app)
  is not.
- **Design work** runs impeccable's critique on every surface, lists the taste calls for the owner with a
  recommendation, and adds each new page to DESIGN.md. Keep web client pages in the mockup too.
  Keep public website prototypes and review screenshots outside the repository.
- **`crates/transcoder`** mirrors Pley's layout. Don't split or reorganize it.
- **Finish before starting:** work in flight is merged, and its leftovers filed, before anything new begins.
- **The owner's details** (email, machines, addresses) never go into the repository, issues or outside services. The
  repository is public.
