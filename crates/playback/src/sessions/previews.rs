//! A session's seek previews (playback.md#progress-and-markers): those of
//! its copy, which `crate::previews` makes, and their sheets' names at its
//! stream's key.

use uuid::Uuid;

use super::{Playback, SessionPart};

/// The name, at a session's stream key, of sheet `n` of its seek previews.
pub fn preview_sheet(n: i64) -> String {
    format!("preview-{n}.jpg")
}

/// The sheet a name at a stream key is, if it's one.
pub(super) fn sheet_named(file: &str) -> Option<i64> {
    let n = file.strip_prefix("preview-")?.strip_suffix(".jpg")?;
    if n.is_empty() || n.len() > 6 || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
}

impl Playback {
    /// The seek previews of a copy's parts: those of its one file, as a
    /// copy of several gets none yet (playback.md#progress-and-markers).
    pub(super) async fn previews_of(&self, parts: &[SessionPart]) -> Option<catalog::PreviewSet> {
        let [SessionPart { file: Some(file), .. }] = parts else { return None };
        match self.inner.catalog.previews_of_file(*file).await {
            Ok(set) => set,
            Err(err) => {
                tracing::warn!(file = %file, "a file's seek previews can't be read: {err}");
                None
            }
        }
    }

    /// The live sessions playing one of `files` (a copy of that one file),
    /// with their profiles and stream keys: those to tell of the file's
    /// previews made a moment ago.
    pub fn sessions_playing(&self, files: &[Uuid]) -> Vec<(Uuid, Uuid, String)> {
        let state = self.state();
        state
            .sessions
            .values()
            .filter(|s| s.ended.is_none())
            .filter(|s| matches!(s.parts.as_slice(), [SessionPart { file: Some(file), .. }] if files.contains(file)))
            .map(|s| (s.id, s.profile, s.key.clone()))
            .collect()
    }

    /// The seek previews a session's stream key gives, if its copy has them.
    pub async fn previews_at(&self, key: &str) -> Option<catalog::PreviewSet> {
        let parts = {
            let state = self.state();
            let session = state.keys.get(key).and_then(|id| state.sessions.get(id))?;
            if session.ended.is_some() {
                return None;
            }
            session.parts.clone()
        };
        self.previews_of(&parts).await
    }
}
