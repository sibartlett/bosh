//! The server's playback settings (web.md#administration, Settings →
//! Playback): the conversion limits an administrator set over the
//! hardware's defaults ([playback.md](../../../specs/playback.md#the-transcoder)),
//! whether video is converted at all, what's done with picture subtitles a
//! player can't draw, the disk budget for converted downloads
//! ([playback.md](../../../specs/playback.md#converted-downloads)), and when
//! a disk counts as low ([ops.md](../../../specs/ops.md#disk-space)). Read at
//! start, kept in memory, and written as they change.

use db::{Db, DbError};

use crate::machine::LowDisk;

/// The most video conversions that can be set.
pub const VIDEO_CONVERSIONS_AT_MOST: u32 = 32;
/// The most streams through the transcoder that can be set.
pub const STREAMS_AT_MOST: u32 = 64;
/// The budget for converted downloads' `conversions/`, in GB, unless set.
pub const CONVERSIONS_BUDGET_GB: u32 = 50;
/// The most it can be set to, in GB: 100 TB.
pub const CONVERSIONS_BUDGET_AT_MOST_GB: u32 = 100_000;
/// The free space below which a disk counts as low, in GB, unless set.
pub const LOW_DISK_GB: u32 = 5;
/// The most it can be set to, in GB: 1 TB.
pub const LOW_DISK_AT_MOST_GB: u32 = 1_000;
/// The share of a disk below which it counts as low where that's less, in
/// percent, unless set.
pub const LOW_DISK_PERCENT: u32 = 5;
/// The most it can be set to, in percent.
pub const LOW_DISK_AT_MOST_PERCENT: u32 = 50;
/// A GB, in bytes, as disk sizes are told.
const GB: u64 = 1_000_000_000;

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
    /// What converted downloads' files may take in `conversions/`, in GB:
    /// past it, the oldest no device is collecting goes first.
    pub conversions_budget_gb: u32,
    /// A disk counts as low with less than this free, in GB, or than
    /// `low_disk_percent` of it where that's less.
    pub low_disk_gb: u32,
    pub low_disk_percent: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            video_conversions: None,
            streams: None,
            convert_video: true,
            picture_subtitles: PictureSubtitles::Burn,
            conversions_budget_gb: CONVERSIONS_BUDGET_GB,
            low_disk_gb: LOW_DISK_GB,
            low_disk_percent: LOW_DISK_PERCENT,
        }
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
        if self.conversions_budget_gb == 0 || self.conversions_budget_gb > CONVERSIONS_BUDGET_AT_MOST_GB {
            return Err(SettingsError::Invalid {
                field: "conversions_budget_gb",
                why: "settings.conversionsBudget",
                most: CONVERSIONS_BUDGET_AT_MOST_GB,
            });
        }
        if self.low_disk_gb == 0 || self.low_disk_gb > LOW_DISK_AT_MOST_GB {
            return Err(SettingsError::Invalid {
                field: "low_disk_gb",
                why: "settings.lowDiskSpace",
                most: LOW_DISK_AT_MOST_GB,
            });
        }
        if self.low_disk_percent == 0 || self.low_disk_percent > LOW_DISK_AT_MOST_PERCENT {
            return Err(SettingsError::Invalid {
                field: "low_disk_percent",
                why: "settings.lowDiskShare",
                most: LOW_DISK_AT_MOST_PERCENT,
            });
        }
        Ok(())
    }

    /// The budget for `conversions/`, in bytes.
    pub fn conversions_budget(&self) -> u64 {
        u64::from(self.conversions_budget_gb).saturating_mul(GB)
    }

    /// When a disk counts as low.
    pub fn low_disk(&self) -> LowDisk {
        LowDisk { bytes: u64::from(self.low_disk_gb).saturating_mul(GB), percent: self.low_disk_percent }
    }

    /// The settings as saved.
    pub async fn read(db: &Db) -> Result<Self, SettingsError> {
        let row = sqlx::query!(
            r#"SELECT video_conversions, streams, convert_video AS "convert_video: bool", picture_subtitles,
                      conversions_budget_gb, low_disk_gb, low_disk_percent
               FROM playback_settings WHERE id = 1"#
        )
        .fetch_one(db.read())
        .await?;
        Ok(Self {
            video_conversions: row.video_conversions.and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0),
            streams: row.streams.and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0),
            convert_video: row.convert_video,
            picture_subtitles: PictureSubtitles::parse(&row.picture_subtitles).unwrap_or_default(),
            conversions_budget_gb: within(
                row.conversions_budget_gb,
                CONVERSIONS_BUDGET_AT_MOST_GB,
                CONVERSIONS_BUDGET_GB,
            ),
            low_disk_gb: within(row.low_disk_gb, LOW_DISK_AT_MOST_GB, LOW_DISK_GB),
            low_disk_percent: within(row.low_disk_percent, LOW_DISK_AT_MOST_PERCENT, LOW_DISK_PERCENT),
        })
    }

    /// Saves them, once checked.
    pub async fn write(&self, db: &Db) -> Result<(), SettingsError> {
        self.check()?;
        let (videos, streams) = (self.video_conversions.map(i64::from), self.streams.map(i64::from));
        let pictures = self.picture_subtitles.as_str();
        let budget = i64::from(self.conversions_budget_gb);
        let (low_gb, low_percent) = (i64::from(self.low_disk_gb), i64::from(self.low_disk_percent));
        let mut tx = db.write().await?;
        sqlx::query!(
            "UPDATE playback_settings SET video_conversions = ?1, streams = ?2, convert_video = ?3,
                    picture_subtitles = ?4, conversions_budget_gb = ?5, low_disk_gb = ?6, low_disk_percent = ?7
             WHERE id = 1",
            videos,
            streams,
            self.convert_video,
            pictures,
            budget,
            low_gb,
            low_percent
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

/// A number as saved, from 1 to `most`, else `default`.
fn within(saved: i64, most: u32, default: u32) -> u32 {
    u32::try_from(saved).ok().filter(|n| (1..=most).contains(n)).unwrap_or(default)
}
