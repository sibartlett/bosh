//! A viewing of a work (catalog.md#peoples-data): counted as watched once,
//! however often its end is reached, or a play of it starts again under
//! another session. What's played from the start again is another.

use std::sync::Arc;

use tokio::sync::Mutex;

use crate::{Catalog, CatalogError, Kept, PlayedTo};

/// How close a place kept is to the one a viewing left to be that one: a
/// report sooner than this after another isn't kept.
const SAME_PLACE_MS: i64 = 1_000;

/// One viewing, shared by all that write its place: a session, the one that
/// takes over from it, and an app's play whose session has ended.
#[derive(Debug, Clone, Default)]
pub struct Viewing(Arc<Mutex<Counted>>);

#[derive(Debug, Default)]
struct Counted {
    /// It has counted as watched.
    counted: bool,
    /// The places it went back to since, one an edition.
    back: Vec<PlayedTo>,
}

impl Viewing {
    /// One known only by what was kept of it: that it counted, and where it
    /// was last written to be since.
    pub fn counted(back: Option<PlayedTo>) -> Self {
        Self(Arc::new(Mutex::new(Counted { counted: true, back: back.into_iter().collect() })))
    }

    /// Where it was last written to be, having gone back after it counted.
    pub async fn back(&self) -> Option<PlayedTo> {
        self.0.lock().await.back.last().cloned()
    }
}

impl Catalog {
    /// Keeps where a profile got to in `viewing`, as [`Catalog::played_to`]
    /// does, but counts it as watched once: at its end again, the places it
    /// went back to go, and nothing else changes. A place kept elsewhere
    /// since stays.
    pub async fn played_in(&self, viewing: &Viewing, played: &PlayedTo) -> Result<Kept, CatalogError> {
        // One write at a time, so two at the end count once.
        let mut viewing = viewing.0.lock().await;
        if viewing.counted && crate::past_watched(played.position, played.duration, played.credits) {
            while let Some(back) = viewing.back.last() {
                let kept = self.progress(back.profile, back.work, &back.edition_key).await?;
                if kept.is_some_and(|place| (place.position - back.position).abs() < SAME_PLACE_MS) {
                    // The place goes as it does when a play starts over.
                    self.played_to(&PlayedTo { position: 0, ..back.clone() }).await?;
                }
                viewing.back.pop();
            }
            return Ok(Kept::Watched);
        }
        let kept = self.played_to(played).await?;
        if kept == Kept::Watched {
            viewing.counted = true;
            viewing.back.clear();
        } else if viewing.counted {
            viewing.back.retain(|back| back.edition_key != played.edition_key);
            viewing.back.push(played.clone());
        }
        Ok(kept)
    }
}
