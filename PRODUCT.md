# Bosh

<!-- impeccable:product-schema 1 -->

Bosh is a self-hosted media server. Its first-party web client lets people resume, browse, and play media from their libraries.

## Platform

web

The [web client specification](specs/web.md) defines screen behavior and accessibility requirements.

## Users

- **Watchers come first.** These are members of one household and their friends, up to 50 accounts, each with profiles. They use the client to pick up where they left off, browse a library and play something, on a phone, a laptop or a TV's browser. When the needs of watching and administering conflict, watching wins.
- **The owner comes second.** The owner runs the server on a NAS, a home server or a seedbox, is comfortable with Docker but shouldn't need to be, and is often moving over from Plex. Setup, Settings and Activity have to work well, but the owner rarely visits them.

## Product Purpose

The web client is the only first-party client in version 1, and the server has it built in. It covers signing in and choosing a profile, Home, libraries, a work's page, search, the player, Live TV, requests and the calendar, casting and remote control, account settings, first-run setup and administration. Success means a watcher gets back to what they were watching, or finds something new, with no friction, and the owner gets from setup to a watchable library with as few questions as possible.

## Positioning

- **The server decides and the client shows.** The server composes Home's rows, the filters, how a copy plays and what Automatic does, so the client mostly draws what it is told. Anything the client does, another app could do through the same public API.
- **Everything runs on the owner's hardware.** There is no central account, no hosted service the server needs and no telemetry. Files from the owner's NAS, a seedbox and a friend's server feed one library.
- **Wanting, recording and watching are one catalog.**

## Operating Context

- The server runs on modest hardware. The reference machine is a Synology DS920+ with a 4-core Celeron, 4 GB of memory and spinning disks.
- Libraries can be large: up to 100,000 video items, and 2,000 live channels with 14 days of guide.
- Watchers use the client in the browser at home over the home network, away through remote access, or installed to a phone's home screen.
- Supported browsers are the last two versions of Chrome, Edge, Firefox and Safari on computers, Safari on iPhone and iPad, and Chrome on Android. Samsung's and LG's TV browsers get a layout that fits and works with the remote's arrow keys.

## Capabilities and Constraints

- The stack is TypeScript, React and Vite, using the TypeScript client generated from the OpenAPI document, TanStack Query, React Router and Tailwind with the design pass's tokens. The built app is embedded in the server binary.
- Every screen has an address that can be bookmarked. Every screen works at 360 pixels wide, where navigation becomes a bottom bar.
- Lists are virtualized so that 50,000 works scroll smoothly.
- The first screen is interactive within 2 seconds on a mid-range phone, with a budget of 250 KB compressed for the JavaScript sent first. The player, the guide, administration and the music bar load on demand.
- Every word people read comes from i18next catalogs, never from the code. The client ships in American English until version 1. Text from the server, such as row titles, filter names and errors, arrives already translated, so layouts must allow for longer text.
- Version 1 covers movies, TV, Live TV and DVR, and home videos. Music and audiobooks follow in phase 5, so screens must leave room for media kinds that arrive later.
- Terms follow the [glossary](specs/overview.md#glossary): a *work* is a title in the catalog, a *copy* is a file, and a *connection* is one configured integration. "Account" always means a person's account.
- The project isn't ready for others yet: phases 1a to 1b3 are built and wait on their checks by hand, most of 1c and of Live TV is built ahead, and the first public release is phase 1d ([PLAN.md](PLAN.md#phases)). The client in `web/` has signing in and setup, Home, the libraries, a work's page, shows, search, the player and its queue, collections, playlists and box sets, My List, Live TV with its guide, player and recordings, casting and remote control, moving in from Plex, Account, Settings (Logs among them), Users and Activity.

## Brand Commitments

- The product is named **Bosh**.
- The logo, the ticket mark and the app icons are in `mockups/web/brand/` ([DESIGN.md](DESIGN.md#icons-and-the-brand)).

## Evidence on Hand

- `mockups/web/` holds a clickable mockup of the web client, covering what's built (phases 1a to 1b3, Live TV, collections and box sets, moving in from Plex, Logs and places), and [DESIGN.md](DESIGN.md) records the design system from it.
- There are no users, testimonials, press or public benchmarks yet. Quality targets in `specs/overview.md` are goals, not results.

## Product Principles

1. **Keep navigation and controls recognizable as the emphasis changes from page to page.**
2. **Home helps someone pick up where they left off.** It reflects the current profile and the rows the server supplies. Household presence, meaning who else is watching, has no place on Home.
3. **Libraries support scanning and narrowing a collection.**
4. **A work's page gives its artwork, story and playback choices room.**
5. **Draw what the server sends.** Don't rebuild server decisions in the client, so a feature the server adds needs little or no client change.

## Accessibility & Inclusion

- The client meets WCAG 2.2 AA. Everything works by keyboard with visible focus, and screen readers get names, roles and live regions for changes. Colors meet contrast requirements, and motion follows the "reduce motion" setting.
- The player's controls are named buttons, its progress bar is a slider, and captions are always reachable.
- Checks run with axe in the end-to-end tests, and by hand with VoiceOver and NVDA before each release.
