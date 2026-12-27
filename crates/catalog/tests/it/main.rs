//! The catalog crate's integration tests, in one program so it links once:
//! each module is an area (specs/practices.md#testing).

mod box_sets;
mod collections;
mod covers;
mod double_files;
mod home_arrivals;
mod home_rows;
mod libraries;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod library_bench;
mod library_order;
mod newest_seen;
mod not_here;
mod probed;
mod queried;
mod ranks;
mod related;
mod requested;
mod search;
mod seen_copies;
mod shows;
mod shows_seen;
mod splits;
mod tmdb_lists;
mod tracks;
mod waiting;
mod watch_states;
mod watched;
