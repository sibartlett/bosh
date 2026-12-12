# Migrations

The database's schema, one SQL file per step, applied in order at start
by sqlx (`<version>_<what>.sql`). A step is never changed once released:
a new one follows it. Each part owns its tables
([overview.md](../../../specs/overview.md#data)), and its steps say which
part they belong to in their name (`20270510000000_catalog_works.sql`).

The first step, `20270500000000_baseline.sql`, is the whole schema as it
stood on 2026-12-11, when the steps before it were squashed into it:
nothing had been released, so no database needed them. Steps are added
after it as usual until the first release, and squashed again into one
baseline just before it ([practices.md](../../../specs/practices.md#the-database)).

## Queries checked at build time

Queries are written with sqlx's macros (`sqlx::query!`), checked against
this schema when the code builds. The answers are committed in `.sqlx/` at
the repository's root, so builds need no database
([practices.md](../../../specs/practices.md#rust)). After adding a step or
changing a query, write them again with sqlx-cli (`cargo install sqlx-cli
--no-default-features --features sqlite`):

```sh
export DATABASE_URL="sqlite:$PWD/target/sqlx-dev.db"
rm -f target/sqlx-dev.db && cargo sqlx database create
cargo sqlx migrate run --source crates/db/migrations
cargo sqlx prepare --workspace
```

and commit `.sqlx/`. With `DATABASE_URL` unset, the macros use `.sqlx/`.
