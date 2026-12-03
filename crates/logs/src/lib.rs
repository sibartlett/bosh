// SPDX-License-Identifier: AGPL-3.0-only

//! The server's and the transcoder's logs ([ops.md](../../../specs/ops.md#logs)):
//! `logs/bosh.log` and `logs/transcoder.log` hold one JSON object a line
//! ([`Line`]), with its area, so Settings → Logs can filter them, read them
//! back a page at a time, follow them, find one request's lines, copy them
//! with placeholders for a support request, and log an area in more detail
//! for an hour.

pub mod areas;
pub mod layer;
pub mod levels;
pub mod line;
pub mod read;
pub mod support;

pub use areas::{Log, area_of};
pub use layer::JsonLines;
pub use levels::{Levels, LevelsError, Raise, filter};
pub use line::{Level, Line};
pub use read::{Filters, Page, Pos, Shown};

use std::path::{Path, PathBuf};

/// The server's log in `data_dir`.
pub fn server_log(data_dir: &Path) -> PathBuf {
    data_dir.join("logs").join("bosh.log")
}

/// The transcoder's log in `data_dir`.
pub fn transcoder_log(data_dir: &Path) -> PathBuf {
    data_dir.join("logs").join("transcoder.log")
}
