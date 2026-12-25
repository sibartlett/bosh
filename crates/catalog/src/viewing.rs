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
    /// Where it was last written to be since, having gone back: an
    /// edition's key and the place in it, one an edition.
    back: Vec<(String, i64)>,
    /// It was last at its end.
    at_end: bool,
}

impl Viewing {
    /// One that has counted already, whatever wrote it.
    pub fn counted() -> Self {
        Self(Arc::new(Mutex::new(Counted { counted: true, ..Counted::default() })))
    }

    /// Whether it has counted as watched; not while it's being written.
    pub fn has_counted(&self) -> bool {
        self.0.try_lock().is_ok_and(|viewing| viewing.counted)
    }

    /// Whether it was at its end when last written, whichever session or app
    /// said so; not while it's being written.
    pub fn at_end(&self) -> bool {
        self.0.try_lock().is_ok_and(|viewing| viewing.at_end)
    }
}

impl Catalog {
    /// Keeps where a profile got to in `viewing`, as [`Catalog::played_to`]
    /// does, but counts it as watched once: at its end again, the places it
    /// went back to go, and nothing else changes. A place kept elsewhere
    /// since stays. Marked unwatched by hand since it counted, then gone back
    /// in, it counts at the end again.
    pub async fn played_in(&self, viewing: &Viewing, played: &PlayedTo) -> Result<Kept, CatalogError> {
        // One write at a time, so two at the end count once.
        let mut viewing = viewing.0.lock().await;
        viewing.at_end = crate::past_watched(played.position, played.duration, played.credits);
        if viewing.counted && viewing.at_end && !self.unmarked(&viewing, played).await? {
            while let Some((edition_key, position)) = viewing.back.last().cloned() {
                let kept = self.progress(played.profile, played.work, &edition_key).await?;
                if kept.is_some_and(|place| (place.position - position).abs() < SAME_PLACE_MS) {
                    // The place goes as it does when a play starts over.
                    self.played_to(&PlayedTo { position: 0, edition_key, ..played.clone() }).await?;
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
            viewing.back.retain(|(edition_key, _)| *edition_key != played.edition_key);
            viewing.back.push((played.edition_key.clone(), played.position));
        }
        Ok(kept)
    }

    /// Whether the work was marked unwatched since `viewing` counted and then
    /// went back: left at its end, it stays as it was marked.
    async fn unmarked(&self, viewing: &Counted, played: &PlayedTo) -> Result<bool, CatalogError> {
        if viewing.back.is_empty() {
            return Ok(false);
        }
        let data = self.people_data(played.profile, &[played.work]).await?;
        Ok(!data.get(&played.work).is_some_and(|data| data.watched))
    }
}
