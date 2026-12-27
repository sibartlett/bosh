# The web client

First-start setup and signing in, then the shell around Home, the
libraries with their collections, box sets and playlists
(`src/collections/`, `src/boxSets/`), My List (`src/myList/`), a work's
page, shows (`src/shows/`), search, the player and its queue
(`src/player/`, `src/queue/`), Live TV (`src/live/`), casting and remote
control (`src/remote/`), Account, Settings (moving in from Plex in
`src/movingIn/`, Logs in `src/settings/logs/`) and Users, and Activity
(`src/activity/`) ([specs/web.md](../specs/web.md)).
Styled with Tailwind 4 over the design's tokens (`src/tokens.css`, the
mockup's as is, mapped in `src/styles.css`); the shared components are
in `src/ui/`, the shell in `src/shell/`, and the browsing pieces
in `src/browse.tsx` (posters and shelves) and `src/PosterGrid.tsx`, with their styles in
`src/browse.css` ([DESIGN.md](../DESIGN.md#mapping-to-the-stack)).
`public/theme.js` applies light or dark, and the last profile's theme, font
set and text size (`src/shell/look.ts`), before the page draws.

```sh
bun install && (cd .. && bun install)   # Prettier is the root's
bun run dev        # http://localhost:5173, the API passed to cargo run -p bosh on 2674
bun run check      # the generated client, types, words outside the catalogs, formatting, and tests
bun run format     # Prettier, as the root's .prettierrc.json5 says
bun run build      # dist/, which release builds of the server embed
bun run check:size # the size limit on the JavaScript dist/ loads first (specs/web.md#performance)
```

The API client's types (`src/schema.d.ts`) are generated from
`crates/api/openapi.json` by `bun run generate`, which each script runs
first; they aren't committed. Debug builds of the server serve `dist/`
from disk, so a rebuilt client shows without rebuilding the server.
