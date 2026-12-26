# Migrations

The database's schema, one SQL file per step, applied in order at start
by sqlx (`<version>_<what>.sql`). A step is never changed once released:
a new one follows it. Each part owns its tables
([overview.md](../../../specs/overview.md#data)), and its steps say which
part they belong to in their name (`20270701000000_catalog_works.sql`).

The first step, `20270700000000_baseline.sql`, is the whole schema the
first release starts from. The steps before it were squashed into it on
2026-12-26: nothing had been released, so no database is brought up to
date from them. It's never changed; steps are added after it
([practices.md](../../../specs/practices.md#the-database)).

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
