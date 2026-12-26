# Working on Bosh

For coding agents and people picking the work up. The rules for building it (Rust, the database, testing, CI, review)
are in [specs/practices.md](specs/practices.md); this page covers how work moves, and the rules that are easy to miss.

## Start here

1. **What's next:** the pinned [Backlog issue (#426)](https://github.com/sibartlett/bosh/issues/426). It lists batches
   in order, says whether the backlog is running or paused, and holds the questions waiting on the owner. Start a batch
   only when the owner says so.
2. **What to build:** [PLAN.md](PLAN.md) groups work and dependencies. The backlog sets the order. For behavior and
   implementation status, read the [relevant spec](PLAN.md#specs). For interface work, read the
   [product principles](PRODUCT.md#product-principles), [what Bosh can do](PRODUCT.md#capabilities-and-constraints) and
   [accessibility](PRODUCT.md#accessibility--inclusion), then follow the guide for the surface.
   - Web client and mockup: read the [client principles](DESIGN.md#principles), use the
     [navigation table](DESIGN.md) to find the relevant sections and check the [mockup](mockups/web/).
   - Public website and guides: read [copy and icons](site/DESIGN.md#copy-and-icons),
     [the rules for every page](site/DESIGN.md#every-page) and the [section for the page](site/DESIGN.md).
3. **The issues a batch covers:** each is a checklist (below). Do the lines tagged with your batch.

For specs, comments and developer docs, follow the [writing guidance](specs/practices.md#docs).
Use the [code map](docs/code-map.md) to find the implementation and tests for a spec. Before editing an area,
read its local instructions too: [web client](web/AGENTS.md), [public site](site/AGENTS.md) or
[transcoder](crates/transcoder/AGENTS.md).

## Who does what

- **A batch agent** builds one batch, from branch to an open pull request ([A batch](#a-batch-end-to-end)). It
  stops there: it never merges, never edits #426 or other issues' lines, and never starts another batch.
- **The orchestrator**, when the owner puts an agent in charge of the backlog, hands batches to batch agents, merges
  what's ready and keeps the issues up to date ([Orchestrating](#orchestrating)). With no orchestrator, the owner
  does this, or asks an agent to.
- **The owner** decides what Bosh does and how it looks ([What needs approval](#what-needs-approval)), can object to
  any other choice, and runs the hand checks.

## A batch, end to end

- **Branch** from an up-to-date `origin/main`, named `<kind>/<topic>` (`fix`, `feature`, `design`, `docs`,
  `optimization`, `experiment`, `deployment`), using the name #426 gives for a scheduled batch.
  Avoid tool-generated names. One batch, one branch, one pull request.
- **Migrations** take the number the orchestrator gave the batch, or else the next after the newest in
  `crates/db/migrations/`. Two branches in flight must not pick the same one.
- **Specs** change in the same pull request as the behavior they describe.
- **User guides** live in `site/src/content/docs/docs/`. Update affected guides in the same pull request as a
  user-facing change. Follow [the documentation spec](specs/user-documentation.md). For website changes run
  `cd site && bun run build && bun run check:docs` after installing the web and site dependencies.
- **Integration tests** go in the crate's one test program, `tests/it/`, as a module `main.rs` declares, not
  as a new file in `tests/` (each would link as a program of its own; practices.md#testing).
- **Checks** before review: run `bun scripts/check.mjs` from the root and fix every failure. Use `--all` for
  everything. See [CI](specs/practices.md#ci) for setup, path selection and what CI enforces.
- **After a rebase**, with no conflicts, push: CI runs everything again. With conflicts, run `cargo fmt`, clippy and the
  tests of the crates whose files conflicted, and regenerate `openapi.json` and run `cd web && bun run check` if API
  files did. CI also checks `.sqlx/` against the migrations.
- **Review** before opening the pull request. Follow the [review sequence and stopping rules](specs/practices.md#review).
- **The pull request** fills in [the template](.github/pull_request_template.md) with a short description, what each review round found and
  fixed, the issue lines it finished, and what it left: items for a later batch, questions for the owner (each with a
  recommendation), and design problems. Use `Closes #N` only when every line of #N is done; otherwise `Part of #N`.
- **Labels:** the kind (`bug`, `enhancement`, `documentation`) and every area (`area:…`). Add `visible` for
  every change that needs [screenshots](#screenshots), opened as a draft until they're published, and `design-first` for work starting with a design pull request or mockup change.
- **Commits** contain one logical change each. Start commit subjects and pull request titles with the area
  (`server: …`, `web: …`, `docs: …`) and say what changed for the reader. Give the reason in a short commit body.
  Keep tool attribution and trailers such as `Co-Authored-By` and "Generated with" out of commits, pull requests
  and comments.
- **Stop** once the pull request is open and any required screenshots are published and verified.
  Report its address and head commit, whether it needs approval and why, and the paths of the screenshots' local copies.

## Screenshots

A change visible in the web client or the mockup needs screenshots, whether or not it
[needs approval](#what-needs-approval): desktop, phone (390 px wide) and TV, before and after, covering its states, with
a red box and caption marking the change. A new page or a layout change on the public website needs them too, desktop and phone, from the site built
in your worktree; a change to its copy alone doesn't. Publish the comparisons in the pull request
as part of opening it. For a nonvisual change, omit the Screenshots section and the `visible` label. Where focus moves
with the arrow keys or a remote, and what a screen reader says, are nonvisual too, but can still need approval.

1. Use synthetic accounts and sample data. Inspect every image before uploading. Mask credentials, codes,
   private addresses, identifying details and sensitive links at capture time. Recapture anything unsafe.
   GitHub attachments are public immediately, even if removed from the description later.
2. Put only the inspected PNGs in a dedicated directory outside the repository. Name each pair
   `before-desktop-01-setup.png` and `after-desktop-01-setup.png`, for example. Repeat with `phone` and
   `tv`. Use lowercase words and hyphens. Start with the main comparison. Include a pair for the existing
   entry point even for a new page. New states can have just an after image, and a state that only some devices
   have can leave the others out.
3. Keep the template’s `## Screenshots` heading, and open the pull request as a draft
   (`gh pr create --draft`): one that's ready fails its checks until it has them. With its head checked out and
   GitHub CLI signed in with push access, run `bun scripts/pr-screenshots.mjs NUMBER DIRECTORY --publish`,
   which also marks it ready.
   Omit `--publish` to preview the Markdown. Use a version of `gh pr edit` with `--attach`. This replaces the
   Screenshots section, so keep other notes outside it.
4. Check the published comparisons. If publication fails, check for partial uploads, fix the cause and
   rerun with the complete set. After a visible revision, recapture and republish, for fresh approval
   where it's needed. The orchestrator or owner records approval in place of "Waiting for the owner." Where none is
   needed, the batch agent writes "No approval needed:" and why there, after each time it publishes: the script puts
   the first line back.

- **From a real server**, built from the branch in your own worktree (and from `origin/main` for "before"), with real
  setup, sample media and real failures. Never the demo, a mock mode, or the owner's own checkout: the demo's states
  aren't the server's. The demo and the mockup are shot from your worktree only where they changed; a change to the
  client and the demo needs both.
- **Scripting the client** (Playwright): calls that change something need the header `X-Requested-With: web`, and
  setup must be finished first: `POST /api/v1/auth/setup` with `code` (the setup code from the server's log), `name`
  and `password` makes the administrator and signs in, then `PUT /api/v1/server/setup` with every field
  (`{"at": "playback", "changed": [], "done": [], "skipped": [], "finished": true}`). Headless Chrome accepts a
  Background Fetch but never runs it, so a download stays at 0 bytes: abort the registration, then
  `ctx.addInitScript(() => delete ServiceWorkerRegistration.prototype.backgroundFetch)` so the page fetches the file
  itself.
- **Kept outside the repository**, as are public website prototypes.

## What needs approval

The owner decides what Bosh does, how it looks and what can't be taken back. Everything else is decided without
asking, and the owner is told, so they can object.

- **Waits for the owner:**
  - a new feature, page or control, a changed layout, or how something looks (colors, icons, type), beyond the small
    additions below
  - removing something people use
  - what gets built, changes to an order the owner set, and what a release carries
  - privacy, and anything that lets someone see or do more than they can now, or weakens a check
  - outside services, keys, costs, releases and the repository's settings
  - anything that could lose people's data or can't be undone
  - going against something the owner decided
  - a design pull request (one that proposes a design in the mockup or a design guide), a new page or a layout change
    on the public website, and anything the owner asked to see first
  - a choice between ways that are about as good as each other, with no clear recommendation
- **Decided without asking,** and merges once reviewed and passing:
  - making the client match what a design guide, spec, the approved mockup or an owner decision already says
  - fixing a plain fault with the components already there: something broken, out of date, cut off, overlapping,
    hidden, unreachable or misspelled
  - wording for something that's already there, including a message where nothing was said
  - how a fault or a rare case behaves, when a similar place in Bosh already shows the way
  - a small addition with components already there, such as a line, a note or a Try again button
  - correcting a design guide, a spec or the mockup to match what the owner approved, or what was decided this way
  - leaving something alone because it's rare
  - any other change to the public website, such as to its copy

A control the approved mockup shows can merge, though it's new to the client, and so can a plain fault's fix that moves
things no further than it must. When in doubt, it waits.

**Telling the owner.** Each choice made this way takes the recommendation, and is written down where it can be found
and undone:

- A batch agent makes the choices its lines need, and lists each under What changed in the pull request, with what else
  it could have been. It says there which case the pull request is and why. A choice outside its lines it reports with
  a recommendation.
- The orchestrator checks the choices before merging, adds each to #492's history marked "owner may object", and lists
  them in its next update to the owner, with pictures where they show. If the owner objects, undoing it is the next
  thing built.
- Questions that do wait go to the owner together, not one at a time.

In #426, items that need approval go in batches apart from those that don't, so that nothing else waits with them. A
batch agent that finds one in another batch leaves it out and reports it, or says the whole batch now needs approval if
the rest can't go without it.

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
- **Changes that [need approval](#what-needs-approval)** wait for the owner, who approves their
  [screenshots](#screenshots). Where no picture can show the change, "Waiting for the owner." goes under What changed,
  and approval is recorded there in its place.
- **Other changes to what people see** merge as server-only changes do. Before merging one, the orchestrator checks
  that it needs no approval. After, it tells the owner what changed and which choices were made, so they can object.
- **How:** squash, with the title only:
  `gh pr merge N --squash --subject "<title> (#N)" --body "" --match-head-commit <sha> --delete-branch`.
  Other merge tools fill the body with every commit message. When other pull requests are stacked on this one,
  point them at `main` first: deleting the branch below closes them, for good.
- **Except for Repository rules, checks are filtered by path** (`.github/workflows/`), so a web-only change runs
  no Rust tests. Wait for every check listed on the head; fewer than usual is not a missing run.
- **When `main` has moved** in the same area since a pull request's checks ran, bring the branch up to date,
  look for shared pieces both built and wait for checks on the new head.
- **A flaky check** in code the change doesn't touch is rerun once. A CI fix goes on the same branch, not a separate
  pull request.
- **[Hand checks](specs/hand-checks.md)** don't block a merge; keep a list of those waiting on the owner.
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

- **Use general names** for tools and apps in interface text, server messages and the mockup whenever possible.
  Follow the [naming exceptions and client copy rules](DESIGN.md#principles).
- **Website copy** has [rules of its own](site/DESIGN.md#copy-and-icons).
- **No emoji in the web client or on the public website**, including symbols some systems draw as emoji (↗, ➜, ✓).
  Use [client icons](DESIGN.md#icons-and-the-brand) or [website icons](site/DESIGN.md#copy-and-icons).
- **No buttons that save files to the device** anywhere in the web client. A copy kept inside the app for offline
  play is allowed (offline downloads, kept in the browser's private storage and reached only through Bosh); a file
  handed to the device (a `download` link, a save dialog, anything that lands in its Downloads folder or Files app)
  is not.
- **Design work** runs impeccable's critique on every surface, lists for the owner the taste calls that
  [need approval](#what-needs-approval), each with a recommendation, and adds each new page to the [client](DESIGN.md) or [website](site/DESIGN.md) design guide.
  Keep web client pages in the mockup too.
- **`crates/transcoder`** mirrors Pley's layout. Don't split or reorganize it.
- **Finish before starting:** leave nothing half done. A batch is merged and its leftovers filed before whoever ran
  it takes on new work. Batches run side by side only when the owner started each, or the backlog is running.
- **The owner's details** (email, machines, addresses) never go into the repository, issues or outside services. The
  repository is public. Notes for the owner go in ignored files: `docs/QUESTIONS.md`, `docs/*.local.md` and
  `notes/`.
