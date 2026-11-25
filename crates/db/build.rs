//! Builds the crate again when a migration is added or changed:
//! `sqlx::migrate!` embeds `migrations/` at compile time, but doesn't tell
//! Cargo to watch it, so a pulled migration would otherwise be left out
//! until a clean build, and every query on its tables fails with "no such
//! table".

fn main() {
    println!("cargo:rerun-if-changed=migrations");
}
