//! Automatic quality can put players on different sizes of the same
//! ladder. Reserve one conversion per size and let the server tell the
//! transcoder which producers must survive a switch.
use std::collections::{BTreeSet, HashMap};
use std::sync::PoisonError;

use tokio::task::JoinHandle;
use uuid::Uuid;

use super::conversions::Conversion;
use super::counts::count_conversions;
use super::{Playback, StreamError};
use crate::parts;

#[derive(Default)]
pub(super) struct Sizes {
    revision: u64,
    readers: HashMap<Uuid, u32>,
    // A cached switch can finish before its old producer stops.
    parking: HashMap<Uuid, JoinHandle<()>>,
}

impl Sizes {
    fn active(&self) -> BTreeSet<u32> {
        self.readers.values().copied().collect()
    }

    pub fn count(&self, keep: impl Fn(&Uuid) -> bool) -> usize {
        self.readers.iter().filter(|(id, _)| keep(id)).map(|(_, k)| *k).collect::<BTreeSet<_>>().len().max(1)
    }

    fn header(&self) -> String {
        serde_json::json!([self.revision, self.active()]).to_string()
    }
}

impl Playback {
    pub(super) fn select_size(&self, reader: Uuid, file: &str, variants: u32) -> Result<Option<String>, StreamError> {
        if variants == 0 || file.ends_with(".m3u8") {
            return Ok(None);
        }
        let settings = self.settings();
        let limits = self.conversion_limits_with(settings);
        let state = self.state();
        let c = state.sessions.get(&reader).and_then(|s| s.conversion.as_ref()).ok_or(StreamError::Gone)?;
        let (index, name) =
            if c.requests.len() == 1 { (0, file) } else { parts::part_file(file).ok_or(StreamError::NotFound)? };
        let size = c.size(index, name).filter(|k| *k <= variants).ok_or(StreamError::NotFound)?;
        let mut sizes = c.remake.sizes.lock().unwrap_or_else(PoisonError::into_inner);
        if sizes.readers.get(&reader) == Some(&size) {
            return Ok(Some(sizes.header()));
        }
        let before = sizes.active();
        let old = sizes.readers.insert(reader, size);
        let after = sizes.active();
        if after.len() > before.len().max(1) {
            // The state lock protects the reservation through this check.
            drop(sizes);
            let (streams, video) = count_conversions(&state, |_| true);
            sizes = c.remake.sizes.lock().unwrap_or_else(PoisonError::into_inner);
            if !settings.convert_video || limits.is_none_or(|(s, v)| streams > s || video > v) {
                sizes.readers.remove(&reader);
                if let Some(old) = old {
                    sizes.readers.insert(reader, old);
                }
                return Err(StreamError::Unavailable("no conversion slot for another size".into()));
            }
        }
        if before != after {
            sizes.revision += 1;
            if !before.is_subset(&after) {
                let park = c.park_unused(sizes.header());
                sizes.parking.insert(reader, park);
            }
        }
        Ok(Some(sizes.header()))
    }
}

impl Conversion {
    pub fn leave_size(&self, reader: Uuid) -> Option<JoinHandle<()>> {
        let mut sizes = self.remake.sizes.lock().unwrap_or_else(PoisonError::into_inner);
        let pending = sizes.parking.remove(&reader);
        if let Some(size) = sizes.readers.remove(&reader)
            && !sizes.readers.values().any(|&other| size == other)
        {
            sizes.revision += 1;
            return Some(self.park_unused(sizes.header()));
        }
        pending
    }

    // A removed reader may never fetch again. Send the reduced selection
    // even on cancellation. A later GET carries its own, newer revision.
    fn park_unused(&self, header: String) -> JoinHandle<()> {
        let ids = self.remake.jobs.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let transcoder = self.transcoder.clone();
        super::ending::spawn_cleanup(async move {
            for id in ids {
                if let Err(err) = transcoder.touch_sizes(&id, Some(&header)).await {
                    tracing::debug!("could not update the active sizes: {err}");
                }
            }
        })
    }
}
