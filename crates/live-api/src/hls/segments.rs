//! Reading a playlist's segments: whole, or the bytes of a file they are,
//! and those in fragmented MP4 made into MPEG-TS ([`fmp4`]), with the
//! initialization section they need (`#EXT-X-MAP`: RFC 8216, 4.3.2.5).
//!
//! A segment is read in two steps, as it came ([`Segments::fetch`]) and then
//! as MPEG-TS ([`Segments::in_ts`]), so that one that came before is told by
//! the provider's own bytes, and leaves the stream made so far as it is.

use std::sync::Arc;
use std::time::Duration;

use url::Url;

use super::fmp4::{self, Remux, Unread, Written};
use super::{BAD_ADDRESS, Fetch, Missed, Segment, audio};
use crate::ts;

/// The most of a provider's segment read, and of an initialization section,
/// which are a few kilobytes.
const SEGMENT_BYTES: usize = 64 << 20;
const INIT_BYTES: usize = 1 << 20;

/// Where an initialization section is.
#[derive(Debug, PartialEq)]
pub(super) struct Init {
    pub(super) uri: String,
    pub(super) part: Option<Part>,
}

/// The bytes of a file that a segment is (`#EXT-X-BYTERANGE`).
#[derive(Debug, Clone, Copy, PartialEq, Hash)]
pub(super) struct Part {
    pub(super) start: u64,
    pub(super) length: u64,
}

impl Part {
    /// Of a segment whose bytes can't be.
    pub(super) const NONE: Self = Self { start: 0, length: 0 };

    /// From a playlist's `<length>[@<start>]`; without a start, `after` what
    /// came before. `None` for bytes that can't be.
    pub(super) fn read(text: &str, after: u64) -> Option<Self> {
        let (length, start) = match text.split_once('@') {
            Some((length, start)) => (length, start.trim().parse().ok()?),
            None => (text, after),
        };
        let length = length.trim().parse().ok().filter(|&length| length > 0)?;
        let part = Self { start, length };
        start.checked_add(length).map(|_| part)
    }

    /// The first byte after it.
    pub(super) fn end(self) -> u64 {
        self.start.saturating_add(self.length)
    }
}

/// Whose segments are read.
#[derive(Debug, Clone, Copy)]
pub(super) enum Of {
    Picture,
    /// Sound, which the picture may be waiting for: all of it within a time.
    Sound {
        within: Duration,
    },
}

impl Of {
    pub(super) fn at_most(self) -> usize {
        match self {
            Self::Picture => SEGMENT_BYTES,
            Self::Sound { .. } => audio::SEGMENT_BYTES,
        }
    }

    /// The same, when so much of the time is over.
    fn after(self, taken: Duration) -> Self {
        match self {
            Self::Picture => self,
            Self::Sound { within } => Self::Sound { within: within.saturating_sub(taken) },
        }
    }
}

/// Reads one playlist's segments.
pub(super) struct Segments {
    /// The playlist's address, which its segments' are read against.
    pub(super) playlist: Url,
    init: Option<Known>,
    remux: Remux,
    /// Sound left out was said in the log (once is enough).
    said_left_out: bool,
}

/// The initialization section read last. After a discontinuity it's read
/// again: a provider that starts again may put another at the same address.
struct Known {
    init: Arc<Init>,
    discontinuities: u64,
    kept: Kept,
}

enum Kept {
    /// Read by the [`Remux`].
    Fmp4,
    /// MPEG-TS's: the tables its segments come without.
    Ts(Vec<u8>),
    /// Of segments that can't be read, and why.
    Unreadable(String),
}

impl Segments {
    /// `written`: what the connection before made of the feed.
    pub(super) fn new(playlist: Url, written: Written) -> Self {
        Self { playlist, init: None, remux: Remux::after(written), said_left_out: false }
    }

    pub(super) fn at(&self, uri: &str) -> Result<Url, String> {
        self.playlist.join(uri).map_err(|_| BAD_ADDRESS.to_owned())
    }

    /// How far the MPEG-TS made here has got.
    pub(super) fn written(&self) -> Written {
        self.remux.written()
    }

    /// The initialization section is read again for the next segment.
    pub(super) fn forget(&mut self) {
        self.init = None;
    }

    /// A segment as it comes, for [`in_ts`](Self::in_ts), once its
    /// initialization section is read, when that isn't the last's.
    pub(super) async fn fetch(&mut self, fetch: &Fetch, segment: &Segment, mut of: Of) -> Result<Vec<u8>, Missed> {
        let url = self.at(&segment.uri).map_err(Missed::Failed)?;
        if let Some(init) = &segment.init {
            let known = self.init.as_ref();
            if known.is_none_or(|known| known.discontinuities != segment.discontinuities || known.init != *init) {
                self.init = None;
                let at = self.at(&init.uri).map_err(Missed::Failed)?;
                let asked = fetch.now();
                let read = fetch.part(&at, init.part, of, INIT_BYTES).await?;
                of = of.after(fetch.now().saturating_sub(asked));
                let kept = self.read_init(read).map_err(Missed::Failed)?;
                self.init = Some(Known { init: init.clone(), discontinuities: segment.discontinuities, kept });
            }
            if let Some(Known { kept: Kept::Unreadable(why), .. }) = &self.init {
                return Err(Missed::Failed(why.clone()));
            }
        }
        fetch.part(&url, segment.part, of, of.at_most()).await
    }

    fn read_init(&mut self, init: Vec<u8>) -> Result<Kept, String> {
        if ts::sync(&init) == Some(0) {
            return Ok(Kept::Ts(init));
        }
        match self.remux.init(&init) {
            Ok(()) => {}
            Err(Unread::Never(why)) => return Ok(Kept::Unreadable(why)),
            Err(Unread::Broken(why)) => return Err(why.to_owned()),
        }
        if let Some(name) = self.remux.left_out()
            && !std::mem::replace(&mut self.said_left_out, true)
        {
            tracing::warn!("a live channel's sound can't be played: it's {name}");
        }
        Ok(Kept::Fmp4)
    }

    /// The `segment` fetched last, whose bytes are `data`, as MPEG-TS.
    pub(super) async fn in_ts(&mut self, segment: &Segment, data: Vec<u8>) -> Result<Vec<u8>, String> {
        match &self.init {
            _ if segment.init.is_none() => return Ok(data),
            Some(Known { kept: Kept::Ts(tables), .. }) => return Ok([&tables[..], &data].concat()),
            _ => {}
        }
        // Megabytes are gone through: not on a thread others wait for.
        let mut remux = std::mem::take(&mut self.remux);
        let made = tokio::task::spawn_blocking(move || {
            let made = remux.segment(&data);
            (remux, made)
        });
        let Ok((remux, made)) = made.await else {
            self.forget();
            return Err(fmp4::BROKEN.to_owned());
        };
        self.remux = remux;
        made.map_err(str::to_owned)
    }
}
