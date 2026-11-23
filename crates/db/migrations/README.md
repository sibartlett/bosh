# Migrations

The database's schema, one SQL file per step, applied in order at start
by sqlx (`<version>_<what>.sql`). A step is never changed once released:
a new one follows it. Each part owns its tables
([overview.md](../../../specs/overview.md#data)), and its steps say which
part they belong to in their name (`20261124000000_catalog_works.sql`).
