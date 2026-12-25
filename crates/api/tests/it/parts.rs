//! Tests of single functions and types of the crate, each module named for
//! the file in `src/` it tests. What the crate keeps to itself, they reach
//! through `api::testing` (specs/practices.md#testing).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::http::{HeaderMap, HeaderValue};

mod activity;
mod address;
mod auth;
mod background;
mod backups;
mod casting;
mod choice_orders;
mod compress;
mod connections;
mod disk_looks;
mod downloads;
mod error;
mod events;
mod formats;
mod history;
mod household;
mod language;
mod layers;
mod live_watch;
mod manage;
mod needs_match;
mod notices;
mod notices_episodes;
mod notices_worker;
mod paging;
mod play;
mod profile_limits;
mod queue;
mod remote;
mod requests;
mod scan_status;
mod serving;
mod show_marks;
mod sso;
mod tailscale;
mod trusted_proxies;
mod watched;
mod web;

fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in pairs {
        headers.append(*name, HeaderValue::from_static(value));
    }
    headers
}

fn accepting(coding: &'static str) -> HeaderMap {
    headers(&[("accept-encoding", coding)])
}
