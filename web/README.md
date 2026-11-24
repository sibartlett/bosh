# The web client

For now a thin one: first-start setup, signing in and out, and the list of
libraries. It proves the path from the server's OpenAPI document to a
signed-in page; the real client, from the design pass, replaces it whole
([specs/web.md](../specs/web.md)).

```sh
bun install
bun run dev        # http://localhost:5173, the API passed to cargo run -p bosh on 2674
bun run check      # the generated client, types and tests
bun run build      # dist/, which release builds of the server embed
```

The API client's types (`src/schema.d.ts`) are generated from
`crates/api/openapi.json` by `bun run generate`, which each script runs
first; they aren't committed. Debug builds of the server serve `dist/`
from disk, so a rebuilt client shows without rebuilding the server.
