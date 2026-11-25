//! A profile's track choices (catalog.md#peoples-data, Tracks): the
//! subtitles it chose, kept on the show for an episode and on the work
//! otherwise, by the track's properties rather than its place in a file, so
//! the choice carries to the next episode and to other copies.
//!
//! Kept as JSON in `work_states.tracks`, an object whose `subtitles` this
//! writes; other keys (the audio, later) are kept as they are.

use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{Catalog, CatalogError};

/// Text a kept property may have at most: a title's.
const TEXT_AT_MOST: usize = 256;

/// The subtitles a profile chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubtitleChoice {
    /// None.
    Off,
    /// A track like this one.
    Like(TrackLike),
}

/// What a chosen track was like, to find one like it in another file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackLike {
    /// Its language as one code whichever the file gives (`fra` for `fre`
    /// or `fr`), with any region or script (`por-br`); `None` when
    /// undetermined.
    pub language: Option<String>,
    pub title: Option<String>,
    pub forced: bool,
    pub hearing_impaired: bool,
    /// Its codec, so a text track is chosen over pictures alike.
    pub codec: Option<String>,
}

impl SubtitleChoice {
    fn to_json(&self) -> Value {
        let mut object = Map::new();
        match self {
            Self::Off => {
                object.insert("off".into(), Value::Bool(true));
            }
            Self::Like(like) => {
                let text = |s: &Option<String>| s.as_deref().map_or(Value::Null, |s| Value::String(bounded(s)));
                object.insert("language".into(), text(&like.language));
                object.insert("title".into(), text(&like.title));
                object.insert("forced".into(), Value::Bool(like.forced));
                object.insert("hearing_impaired".into(), Value::Bool(like.hearing_impaired));
                object.insert("codec".into(), text(&like.codec));
            }
        }
        Value::Object(object)
    }

    fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        if object.get("off").and_then(Value::as_bool) == Some(true) {
            return Some(Self::Off);
        }
        let text = |key: &str| object.get(key).and_then(Value::as_str).map(bounded);
        let flag = |key: &str| object.get(key).and_then(Value::as_bool).unwrap_or(false);
        Some(Self::Like(TrackLike {
            language: text("language"),
            title: text("title"),
            forced: flag("forced"),
            hearing_impaired: flag("hearing_impaired"),
            codec: text("codec"),
        }))
    }
}

fn bounded(text: &str) -> String {
    text.chars().take(TEXT_AT_MOST).collect()
}

impl Catalog {
    /// The subtitles `profile` chose for `work`: on its show for an
    /// episode, else on the work itself. `None` when it chose none yet.
    pub async fn subtitles_chosen(&self, profile: Uuid, work: Uuid) -> Result<Option<SubtitleChoice>, CatalogError> {
        let tracks = sqlx::query_scalar!(
            "SELECT s.tracks FROM works w
             JOIN work_states s ON s.work_id = CASE WHEN w.kind IN ('season', 'episode') THEN w.root_id ELSE w.id END
             WHERE w.id = ?1 AND s.profile_id = ?2",
            work,
            profile
        )
        .fetch_optional(self.db.read())
        .await?
        .flatten();
        let Some(tracks) = tracks else { return Ok(None) };
        let parsed: Value = match serde_json::from_str(&tracks) {
            Ok(parsed) => parsed,
            Err(err) => {
                tracing::warn!(%work, "a profile's track choices can't be read: {err}");
                return Ok(None);
            }
        };
        Ok(parsed.get("subtitles").and_then(SubtitleChoice::from_json))
    }

    /// Keeps `choice` as the subtitles `profile` chose for `work`'s show,
    /// or the work. A work that's gone keeps nothing.
    pub async fn choose_subtitles(
        &self,
        profile: Uuid,
        work: Uuid,
        choice: &SubtitleChoice,
    ) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        // A show's seasons and episodes keep it on the show; any other work
        // (a movie, an extra) on itself.
        let Some(root) = sqlx::query_scalar!(
            r#"SELECT CASE WHEN kind IN ('season', 'episode') THEN root_id ELSE id END AS "root!: Uuid"
               FROM works WHERE id = ?1"#,
            work
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(());
        };
        let kept =
            sqlx::query_scalar!("SELECT tracks FROM work_states WHERE profile_id = ?1 AND work_id = ?2", profile, root)
                .fetch_optional(&mut *tx)
                .await?
                .flatten();
        // Other choices are kept as they are; one that can't be read goes.
        let mut tracks = kept
            .and_then(|kept| serde_json::from_str::<Value>(&kept).ok())
            .and_then(|value| match value {
                Value::Object(object) => Some(object),
                _ => None,
            })
            .unwrap_or_default();
        tracks.insert("subtitles".into(), choice.to_json());
        let tracks = Value::Object(tracks).to_string();
        let seq = sqlx::query_scalar!(
            r#"INSERT INTO profile_seq (profile_id, value) VALUES (?1, 1)
               ON CONFLICT (profile_id) DO UPDATE SET value = value + 1 RETURNING value AS "v!: i64""#,
            profile
        )
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query!(
            "INSERT INTO work_states (profile_id, work_id, tracks, seq) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (profile_id, work_id) DO UPDATE SET tracks = excluded.tracks, seq = excluded.seq",
            profile,
            root,
            tracks,
            seq
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_reads_back_as_it_was_kept() {
        let like = SubtitleChoice::Like(TrackLike {
            language: Some("eng".into()),
            title: Some("English (SDH)".into()),
            forced: false,
            hearing_impaired: true,
            codec: Some("subrip".into()),
        });
        for choice in [SubtitleChoice::Off, like] {
            assert_eq!(SubtitleChoice::from_json(&choice.to_json()), Some(choice));
        }
        assert_eq!(SubtitleChoice::from_json(&Value::String("eng".into())), None, "not an object");
    }

    #[test]
    fn a_long_title_is_cut() {
        let choice = SubtitleChoice::Like(TrackLike { title: Some("x".repeat(10_000)), ..TrackLike::default() });
        let Some(SubtitleChoice::Like(read)) = SubtitleChoice::from_json(&choice.to_json()) else { panic!() };
        assert_eq!(read.title.map(|t| t.len()), Some(TEXT_AT_MOST));
    }
}
