//! Builds the crate again when a migration is added or removed:
//! `sqlx::migrate!` watches each migration it embeds, but not the folder
//! itself, so a pulled migration would otherwise be left out until a clean
//! build, and every query on its tables fails with "no such table". Any
//! change in the folder (its README too) rebuilds the crate.

fn main() {
    println!("cargo:rerun-if-changed=migrations");
}
