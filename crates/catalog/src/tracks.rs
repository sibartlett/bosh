//! A profile's track choices (catalog.md#peoples-data, Tracks): the
//! subtitles it chose, kept on the show for an episode and on the work
//! otherwise, by the track's properties rather than its place in a file, so
//! the choice carries to the next episode and to other copies.
//!
//! Kept as JSON in `work_states.tracks`, an object whose `subtitles` this
//! writes; other keys (the audio, later) are kept as they are.

use std::collections::HashMap;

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
    /// A commentary's subtitles; false in a choice kept before it was.
    pub commentary: bool,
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
                object.insert("commentary".into(), Value::Bool(like.commentary));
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
            commentary: flag("commentary"),
            codec: text("codec"),
        }))
    }
}

fn bounded(text: &str) -> String {
    text.chars().take(TEXT_AT_MOST).collect()
}

/// The stored audio language that means the work's original language
/// (`profiles.audio_language`; accounts keeps the same word).
const ORIGINAL_LANGUAGE: &str = "original";

/// A profile's audio language (playback.md#audio), as it plays: what it
/// set, and its own language (its titles', else the server's).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioWanted {
    pub setting: AudioSetting,
    /// The profile's own language: the one its titles are in.
    pub own: Option<String>,
}

/// What a profile set its audio to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum AudioSetting {
    /// The same as its titles: its own language.
    #[default]
    Own,
    /// The work's original language.
    Original,
    /// This language.
    Language(String),
}

impl AudioSetting {
    /// As `profiles.audio_language` keeps it: `NULL` for its own,
    /// [`ORIGINAL_LANGUAGE`], or a language tag.
    pub fn stored(value: Option<&str>) -> Self {
        match value.map(str::trim).filter(|v| !v.is_empty()) {
            None => Self::Own,
            Some(ORIGINAL_LANGUAGE) => Self::Original,
            Some(tag) => Self::Language(tag.to_owned()),
        }
    }
}

impl AudioWanted {
    /// The languages to play, most wanted first, for a work made in
    /// `original`: the original, then the profile's own, for "The
    /// original language"; the one set, or its own, otherwise. After
    /// them, the file's default track plays.
    pub fn languages(&self, original: Option<&str>) -> Vec<String> {
        let wanted: Vec<Option<&str>> = match &self.setting {
            AudioSetting::Own => vec![self.own.as_deref()],
            AudioSetting::Original => vec![original, self.own.as_deref()],
            AudioSetting::Language(tag) => vec![Some(tag)],
        };
        let mut languages: Vec<String> = Vec::new();
        for language in wanted.into_iter().flatten().map(str::trim).filter(|l| !l.is_empty()) {
            if !languages.iter().any(|l| l.eq_ignore_ascii_case(language)) {
                languages.push(language.to_owned());
            }
        }
        languages
    }
}

/// When a profile's subtitles show (playback.md#subtitles), with no
/// choice made for the work.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SubtitlesShow {
    /// None, but forced ones in the audio's language.
    Off,
    /// When the audio isn't in the profile's own language: a new
    /// profile's.
    #[default]
    Foreign,
    Always,
}

impl SubtitlesShow {
    /// As `profiles.subtitles` keeps it (the names
    /// `accounts::Subtitles::name` writes); anything else as a new
    /// profile's.
    pub fn stored(value: &str) -> Self {
        match value {
            "off" => Self::Off,
            "always" => Self::Always,
            _ => Self::Foreign,
        }
    }
}

/// A profile's subtitle setting (playback.md#subtitles), as it plays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubtitlesWanted {
    pub show: SubtitlesShow,
    /// The language they show in: the one set, else the profile's own.
    pub language: Option<String>,
    /// The profile's own language, which the audio is compared with.
    pub own: Option<String>,
}

/// A profile's audio and subtitle settings, read at once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TracksWanted {
    pub audio: AudioWanted,
    /// `None` for a profile that isn't one, or whose settings can't be
    /// read: the file's flags choose.
    pub subtitles: Option<SubtitlesWanted>,
}

impl Catalog {
    /// `profile`'s audio and subtitle settings, and its own language (its
    /// titles', else the server's): read once for several works. A
    /// profile that isn't one, or whose settings can't be read, wants
    /// none: the file's default audio plays, and its flags choose the
    /// subtitles.
    pub async fn tracks_wanted(&self, profile: Uuid) -> TracksWanted {
        self.read_tracks_wanted(profile).await.unwrap_or_else(|err| {
            tracing::warn!(%profile, "the profile's track settings can't be read: {err}");
            TracksWanted::default()
        })
    }

    /// [`Self::tracks_wanted`], or why the settings can't be read.
    pub async fn read_tracks_wanted(&self, profile: Uuid) -> Result<TracksWanted, CatalogError> {
        let row = sqlx::query!(
            r#"SELECT p.audio_language, p.subtitles, p.subtitle_language,
                      COALESCE(p.language, (SELECT language FROM catalog_defaults WHERE id = 1)) AS "own?: String"
               FROM profiles p WHERE p.id = ?1"#,
            profile
        )
        .fetch_optional(self.db.read())
        .await?;
        let Some(row) = row else { return Ok(TracksWanted::default()) };
        let set = row.subtitle_language.map(|l| l.trim().to_owned()).filter(|l| !l.is_empty());
        Ok(TracksWanted {
            audio: AudioWanted { setting: AudioSetting::stored(row.audio_language.as_deref()), own: row.own.clone() },
            subtitles: Some(SubtitlesWanted {
                show: SubtitlesShow::stored(&row.subtitles),
                language: set.or_else(|| row.own.clone()),
                own: row.own,
            }),
        })
    }

    /// The subtitles `profile` chose for `work`: on its show for an
    /// episode, else on the work itself. `None` when it chose none yet.
    pub async fn subtitles_chosen(&self, profile: Uuid, work: Uuid) -> Result<Option<SubtitleChoice>, CatalogError> {
        Ok(self.subtitles_chosen_of(profile, &[work]).await?.remove(&work))
    }

    /// The subtitles `profile` chose for each of `works`, as
    /// [`Self::subtitles_chosen`] has them, read at once for a listing:
    /// only those it chose for.
    pub async fn subtitles_chosen_of(
        &self,
        profile: Uuid,
        works: &[Uuid],
    ) -> Result<HashMap<Uuid, SubtitleChoice>, CatalogError> {
        let wanted = crate::ids_json(works);
        let rows = sqlx::query!(
            r#"SELECT w.id AS "work!: Uuid", s.tracks AS "tracks!: String" FROM works w
               JOIN work_states s ON s.work_id = CASE WHEN w.kind IN ('season', 'episode') THEN w.root_id ELSE w.id END
               WHERE w.id IN (SELECT unhex(value) FROM json_each(?1)) AND s.profile_id = ?2
                 AND s.tracks IS NOT NULL"#,
            wanted,
            profile
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let parsed: Value = serde_json::from_str(&row.tracks)
                    .inspect_err(
                        |err| tracing::warn!(work = %row.work, "a profile's track choices can't be read: {err}"),
                    )
                    .ok()?;
                Some((row.work, parsed.get("subtitles").and_then(SubtitleChoice::from_json)?))
            })
            .collect())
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
            commentary: true,
            codec: Some("subrip".into()),
        });
        for choice in [SubtitleChoice::Off, like] {
            assert_eq!(SubtitleChoice::from_json(&choice.to_json()), Some(choice));
        }
        assert_eq!(SubtitleChoice::from_json(&Value::String("eng".into())), None, "not an object");
    }

    #[test]
    fn the_audio_setting_gives_its_languages_in_order() {
        let wanted = |stored: Option<&str>, own: Option<&str>| AudioWanted {
            setting: AudioSetting::stored(stored),
            own: own.map(str::to_owned),
        };
        // The original language: the work's, then the profile's own.
        assert_eq!(wanted(Some("original"), Some("en-US")).languages(Some("ja")), ["ja", "en-US"]);
        assert_eq!(wanted(Some("original"), Some("en-US")).languages(None), ["en-US"], "none known: its own");
        assert_eq!(wanted(Some("original"), Some("en")).languages(Some("EN")), ["EN"], "once");
        // Its own language, as a new profile has it.
        assert_eq!(wanted(None, Some("fr")).languages(Some("ja")), ["fr"]);
        assert_eq!(wanted(Some(" "), Some("fr")).languages(Some("ja")), ["fr"], "empty is its own");
        // A language set: that one alone.
        assert_eq!(wanted(Some("de"), Some("fr")).languages(Some("ja")), ["de"]);
        // No profile: none, so the file's default plays.
        assert!(AudioWanted::default().languages(Some("ja")).is_empty());
    }

    #[test]
    fn a_long_title_is_cut() {
        let choice = SubtitleChoice::Like(TrackLike { title: Some("x".repeat(10_000)), ..TrackLike::default() });
        let Some(SubtitleChoice::Like(read)) = SubtitleChoice::from_json(&choice.to_json()) else { panic!() };
        assert_eq!(read.title.map(|t| t.len()), Some(TEXT_AT_MOST));
    }
}
