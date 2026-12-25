//! How far a library's scan has got
//! ([scanning.md](../../../specs/scanning.md#progress)): told by
//! [`crate::libraries::scan_status`].

use context::time::rfc3339;
use serde::Serialize;
use utoipa::ToSchema;

/// How long a scan must have been reading before its time left is told.
const PACE_AFTER_MS: i64 = 10_000;

/// How far a library's scan has got (scanning.md#progress), and its files
/// past it.
#[derive(Serialize, ToSchema)]
pub struct ScanStatus {
    /// Whether one of its locations is being scanned now.
    pub scanning: bool,
    /// Whether a scan of one of its locations is queued or under way:
    /// asked for, or due, and not ended. A library scanned now is queued
    /// until every location's scan has ended, however many there are.
    /// Null when the queue can't be read now, and nothing is scanned.
    pub queued: Option<bool>,
    /// When the earliest scan running began.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<String>,
    /// Whether one of the scans running is its location's first: the
    /// library is filling, which Home says above its rows.
    pub first: bool,
    /// Whether every scan running has listed its files and counted those
    /// it has to read, so `found` and `to_read` are all there are.
    pub listed: bool,
    /// The scans running: the files found, those new or changed to read
    /// and read, and those in their copies, ready to play (all found, once
    /// done). For a profile whose limits hide works, only the files of
    /// works it sees, found and grouped alike: none to read, and
    /// `seconds_left` none, so nothing hints at what's hidden.
    pub found: u64,
    pub to_read: u64,
    pub read: u64,
    pub grouped: u64,
    /// About how long the scans running have left, once the pace can be
    /// told; none until then, or while nothing runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds_left: Option<u64>,
    /// The library's files, and how many have got through identifying
    /// (matched, or waiting in Needs a match) and fetching.
    pub files: i64,
    pub identified: i64,
    pub fetched: i64,
}

/// `status` as a profile whose limits hide works reads it: of the files
/// found and ready, those of the works it sees, which are all ready
/// (they're in copies); none to read, and no time left, which would come
/// from the rest. Whether the scans have listed everything says nothing of
/// what's hidden, and stays, so a client stops asking as it would.
pub fn seen_only(status: ScanStatus) -> ScanStatus {
    let files = u64::try_from(status.files).unwrap_or(0);
    ScanStatus { found: files, to_read: 0, read: 0, grouped: files, seconds_left: None, ..status }
}

/// The status `running` scans make at `now`, with the library's `counts`.
pub fn status_of(running: &[scan::ScanProgress], now: i64, counts: catalog::LibraryCounts) -> ScanStatus {
    let sum = |f: fn(&scan::ScanProgress) -> u64| running.iter().map(f).sum::<u64>();
    // Each scan's time left by its reading's pace: none until each has
    // read for long enough to tell.
    let mut left: Option<u64> = (!running.is_empty()).then_some(0);
    for p in running {
        let rest = p.to_read.saturating_sub(p.read);
        let this = match p.reading_since {
            _ if p.listed && rest == 0 => Some(0),
            Some(since) if p.listed && p.read > 0 && now.saturating_sub(since) >= PACE_AFTER_MS => {
                let spent = u64::try_from(now.saturating_sub(since)).unwrap_or(0);
                Some(rest.saturating_mul(spent) / p.read / 1000)
            }
            _ => None,
        };
        // Scans of a library's locations run side by side: the longest
        // is how long it has left.
        left = left.zip(this).map(|(a, b)| a.max(b));
    }
    ScanStatus {
        scanning: !running.is_empty(),
        queued: Some(false),
        started: running.iter().map(|p| p.started).min().map(rfc3339),
        first: running.iter().any(|p| p.first),
        listed: running.iter().all(|p| p.listed),
        found: sum(|p| p.found),
        to_read: sum(|p| p.to_read),
        read: sum(|p| p.read),
        grouped: sum(|p| p.grouped),
        seconds_left: left,
        files: counts.files,
        identified: counts.identified,
        fetched: counts.fetched,
    }
}
