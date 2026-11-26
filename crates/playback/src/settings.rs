//! The server's playback settings (web.md#administration, Settings →
//! Playback): the conversion limits an administrator set over the
//! hardware's defaults ([playback.md](../../../specs/playback.md#the-transcoder)),
//! whether video is converted at all, and what's done with picture
//! subtitles a player can't draw. Read at start, kept in memory, and
//! written as they change.

use db::{Db, DbError};

/// The most video conversions that can be set.
pub const VIDEO_CONVERSIONS_AT_MOST: u32 = 32;
/// The most streams through the transcoder that can be set.
pub const STREAMS_AT_MOST: u32 = 64;

/// Picture subtitles (PGS, VobSub, DVB) for a player that can't draw them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PictureSubtitles {
    /// Drawn into the picture, converting the video while they show.
    #[default]
    Burn,
    /// Left out on that player; text subtitles still show.
    Off,
}

impl PictureSubtitles {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Burn => "burn",
            Self::Off => "off",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "burn" => Some(Self::Burn),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}

/// The settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// Video conversions at once; `None` follows the hardware.
    pub video_conversions: Option<u32>,
    /// Streams through the transcoder at once; `None` follows the hardware.
    pub streams: Option<u32>,
    /// Whether video is converted for a device that can't play it.
    pub convert_video: bool,
    pub picture_subtitles: PictureSubtitles,
}

impl Default for Settings {
    fn default() -> Self {
        Self { video_conversions: None, streams: None, convert_video: true, picture_subtitles: PictureSubtitles::Burn }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    /// A field that can't be used: which, and why, for people (a key of
    /// the server's catalogs, `crates/i18n/locales`).
    #[error("{field} can't be used: {}", i18n::t_with(i18n::ENGLISH, why, &[("most", &most.to_string())]))]
    Invalid { field: &'static str, why: &'static str, most: u32 },
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<sqlx::Error> for SettingsError {
    fn from(err: sqlx::Error) -> Self {
        Self::Db(DbError::Sql(err))
    }
}

impl Settings {
    /// Whether they can be kept.
    pub fn check(&self) -> Result<(), SettingsError> {
        if self.video_conversions.is_some_and(|n| n == 0 || n > VIDEO_CONVERSIONS_AT_MOST) {
            return Err(SettingsError::Invalid {
                field: "video_conversions",
                why: "settings.videoConversions",
                most: VIDEO_CONVERSIONS_AT_MOST,
            });
        }
        if self.streams.is_some_and(|n| n == 0 || n > STREAMS_AT_MOST) {
            return Err(SettingsError::Invalid { field: "streams", why: "settings.streams", most: STREAMS_AT_MOST });
        }
        Ok(())
    }

    /// The settings as saved.
    pub async fn read(db: &Db) -> Result<Self, SettingsError> {
        let row = sqlx::query!(
            r#"SELECT video_conversions, streams, convert_video AS "convert_video: bool", picture_subtitles
               FROM playback_settings WHERE id = 1"#
        )
        .fetch_one(db.read())
        .await?;
        Ok(Self {
            video_conversions: row.video_conversions.and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0),
            streams: row.streams.and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0),
            convert_video: row.convert_video,
            picture_subtitles: PictureSubtitles::parse(&row.picture_subtitles).unwrap_or_default(),
        })
    }

    /// Saves them, once checked.
    pub async fn write(&self, db: &Db) -> Result<(), SettingsError> {
        self.check()?;
        let (videos, streams) = (self.video_conversions.map(i64::from), self.streams.map(i64::from));
        let pictures = self.picture_subtitles.as_str();
        let mut tx = db.write().await?;
        sqlx::query!(
            "UPDATE playback_settings SET video_conversions = ?1, streams = ?2, convert_video = ?3,
                    picture_subtitles = ?4
             WHERE id = 1",
            videos,
            streams,
            self.convert_video,
            pictures
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
