//! The api crate's integration tests, in one program so it links once:
//! each module is an area (specs/practices.md#testing).

mod activity;
mod activity_now;
mod artwork;
mod attention;
mod auth;
mod background;
mod backups;
mod bench;
mod cast;
mod collections;
mod connections;
mod household;
mod libraries;
mod limits;
mod live;
mod live_recordings;
mod live_watch;
mod log_secrets;
mod logs;
mod moving_in;
mod my_list;
mod paging;
mod people;
mod places;
mod play;
mod queue;
mod remote;
mod routes;
mod schedules_direct;
mod search;
mod shows;
mod shows_playing;
mod task_runs;
mod watched;
mod works;
