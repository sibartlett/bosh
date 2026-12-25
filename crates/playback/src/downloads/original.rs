//! What a download's Original copies as it is
//! (playback.md#converted-downloads): the video its device plays from a
//! file it keeps. Every browser plays H.264 in 8 bits and SDR; HEVC only a
//! device that says it does ([`Decodes`]), which is asked again as the file
//! is made: one of HEVC goes to no device that doesn't.

use std::sync::OnceLock;

use db::DbError;
use transcoder_api::{MediaInfo, MediaStream};
use uuid::Uuid;

use super::{Downloads, FilePlan, Size};
use crate::profile::{DeviceProfile, VideoDecoder};

/// The video a device plays from a file it keeps, beyond the H.264 every
/// one does, as it says itself. One that hasn't said plays none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Decodes {
    /// HEVC in 8 bits (Main).
    pub hevc: bool,
    /// HEVC in 10 bits (Main 10).
    pub hevc10: bool,
}

impl Decodes {
    /// As kept with the device; anything else there says nothing.
    fn kept(names: Option<&str>) -> Self {
        let names: Vec<String> = names.and_then(|n| serde_json::from_str(n).ok()).unwrap_or_default();
        let has = |name: &str| names.iter().any(|n| n == name);
        Self { hevc: has("hevc"), hevc10: has("hevc10") }
    }

    pub(super) fn to_keep(self) -> String {
        let names: Vec<&str> = [(self.hevc, "hevc"), (self.hevc10, "hevc10")]
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name))
            .collect();
        serde_json::to_string(&names).unwrap_or_else(|_| "[]".into())
    }

    /// What both play.
    fn and(self, other: Self) -> Self {
        Self { hevc: self.hevc && other.hevc, hevc10: self.hevc10 && other.hevc10 }
    }

    /// Whether it plays a file whose video is `named` (`download_files.video`,
    /// `None` for H.264).
    fn plays(self, named: Option<&str>) -> bool {
        match named {
            None => true,
            Some("hevc") => self.hevc,
            Some("hevc10") => self.hevc10,
            Some(_) => false,
        }
    }
}

/// The H.264 every browser plays, as playback asks of a device
/// ([`crate::decide::video_copies`]).
fn h264() -> &'static DeviceProfile {
    static PLAYS: OnceLock<DeviceProfile> = OnceLock::new();
    PLAYS.get_or_init(|| DeviceProfile {
        video: vec![VideoDecoder { codec: "h264".into(), max_bit_depth: Some(8), ..VideoDecoder::default() }],
        ..DeviceProfile::default()
    })
}

/// The HEVC a device that plays it does: up to level 5.1 and 4K at 60
/// frames a second, what the web client asks its browser about
/// (web/src/downloads/decodes.ts).
fn hevc() -> &'static DeviceProfile {
    static PLAYS: OnceLock<DeviceProfile> = OnceLock::new();
    PLAYS.get_or_init(|| DeviceProfile {
        video: vec![VideoDecoder {
            codec: "hevc".into(),
            max_width: Some(4096),
            max_height: Some(2304),
            max_fps: Some(60.0),
            max_level: Some(153),
            ..VideoDecoder::default()
        }],
        ..DeviceProfile::default()
    })
}

/// Which of a device's decoders ([`Decodes`]) the video needs to be played
/// as it is: `Some(None)` for H.264, which every one plays, and `None`
/// where none is sure to.
fn needs(video: &MediaStream, media: &MediaInfo) -> Option<Option<&'static str>> {
    // 4:2:0, as browsers decode it.
    let pixels = video.pix_fmt.as_deref();
    let (name, plays) = match (video.codec.as_str(), video.profile.as_deref(), pixels) {
        // The bit depth may be unsaid.
        ("h264", _, None | Some("yuv420p" | "yuvj420p")) => (None, h264()),
        // Which devices play HEVC depends on its profile, pixels and level:
        // with any unsaid, none is sure to.
        ("hevc", Some("Main"), Some("yuv420p" | "yuvj420p")) => (Some("hevc"), hevc()),
        ("hevc", Some("Main 10"), Some("yuv420p10le")) => (Some("hevc10"), hevc()),
        _ => return None,
    };
    let said = name.is_none() || video.level.is_some();
    (said && crate::decide::video_copies(video, media, plays)).then_some(name)
}

/// The video's bitrate, in kbit/s, of a copy whose video a download can
/// copy as it is (playback.md#converted-downloads): one file of `bytes`
/// (0 where unknown), its video H.264 in 8 bits, or HEVC its device
/// `decodes`, SDR, with no picture subtitle to burn in (the caller's to
/// check). `None` where it can't.
pub fn original_kbps(media: &MediaInfo, bytes: u64, decodes: Decodes) -> Option<u32> {
    let video = media.video()?;
    // A woven or turned picture is made anew (deinterlaced, turned), never
    // copied.
    let as_it_is = video.interlaced != Some(true) && video.rotation_degrees() == 0;
    // SDR only: a Dolby Vision picture on an SDR base layer would keep its
    // signalling, which playback may follow.
    let sdr = !video.dynamic_range().is_hdr();
    if !as_it_is || !sdr || !needs(video, media).is_some_and(|needed| decodes.plays(needed)) {
        return None;
    }
    let bps = video.bitrate.filter(|b| *b > 0).or_else(|| {
        // Matroska seldom says a stream's bitrate: the file's, less the
        // other streams' that are said.
        let whole = media.bitrate.filter(|b| *b > 0).or_else(|| {
            let ms = media.duration_ms.filter(|d| *d > 0)?;
            i64::try_from(bytes).ok().filter(|b| *b > 0).map(|b| b.saturating_mul(8_000) / ms)
        })?;
        let others: i64 = media.streams.iter().filter(|s| s.index != video.index).filter_map(|s| s.bitrate).sum();
        Some(whole.saturating_sub(others).max(whole / 2))
    })?;
    // At least 1: a copy offered is never one of no size.
    u32::try_from(bps / 1000).ok().map(|kbps| kbps.max(1))
}

/// The size an original is made at where its video can't be copied: the
/// ladder's largest within it.
pub(super) fn instead(media: &MediaInfo) -> Size {
    let video = media.video();
    Size::P1080.within(video.and_then(|v| v.width), video.and_then(|v| v.height))
}

impl Downloads {
    /// What `account`'s `device` says it plays, beyond H.264.
    pub(super) async fn decodes(&self, account: Uuid, device: Uuid) -> Result<Decodes, DbError> {
        let kept = sqlx::query_scalar!(
            "SELECT decodes FROM account_devices WHERE account_id = ?1 AND id = ?2",
            account,
            device
        )
        .fetch_optional(self.db().read())
        .await?;
        Ok(Decodes::kept(kept.flatten().as_deref()))
    }

    /// The video's bitrate of `file`, an original about to be made of
    /// `media` ([`original_kbps`]), where every device it's for plays it:
    /// each may have stopped saying so since it was asked for, or the
    /// copy's file been replaced. HEVC is recorded, so no device that
    /// doesn't play it joins the file from then on ([`FilePlan::for_device`]).
    pub(super) async fn original_for_all(
        &self,
        file: Uuid,
        media: &MediaInfo,
        bytes: u64,
    ) -> Result<Option<u32>, DbError> {
        let mut tx = self.db().write().await?;
        let devices = sqlx::query_scalar!(
            "SELECT v.decodes FROM downloads d
             LEFT JOIN account_devices v ON v.account_id = d.account_id AND v.id = d.device_id
             WHERE d.file_id = ?1 AND d.state IN ('queued', 'converting')",
            file
        )
        .fetch_all(&mut *tx)
        .await?;
        let all = devices.iter().map(|kept| Decodes::kept(kept.as_deref())).reduce(Decodes::and).unwrap_or_default();
        let kbps = original_kbps(media, bytes, all);
        let video = kbps.and_then(|_| needs(media.video()?, media)?);
        sqlx::query!("UPDATE download_files SET video = ?2 WHERE id = ?1 AND video IS NOT ?2", file, video)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(kbps)
    }

    /// Whether a device that `decodes` can still be given an original of
    /// `copy`, and the size it's given where not: for one asked for a while
    /// ago, whose copy's file may have been replaced. As it was where the
    /// copy can't be read now.
    pub(super) async fn original_still(&self, copy: Uuid, decodes: Decodes) -> Result<(bool, Size), DbError> {
        let part = sqlx::query!(
            r#"SELECT f.probe, f.size FROM copy_parts p JOIN files f ON f.id = p.file_id
               WHERE p.copy_id = ?1 ORDER BY p.position LIMIT 1"#,
            copy
        )
        .fetch_optional(self.db().read())
        .await?;
        let read = part.and_then(|p| {
            let media: MediaInfo = serde_json::from_str(p.probe.as_deref()?).ok()?;
            Some((media, u64::try_from(p.size).unwrap_or(0)))
        });
        Ok(match read {
            Some((media, bytes)) => (original_kbps(&media, bytes, decodes).is_some(), instead(&media)),
            None => (true, Size::P1080),
        })
    }
}

impl FilePlan {
    /// The plan for a device that `decodes`: an original is made at a size
    /// instead where there's a file of it already whose video that device
    /// doesn't play, made of the copy's file before it was replaced.
    pub(super) async fn for_device(
        &mut self,
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        decodes: Decodes,
    ) -> Result<(), DbError> {
        if self.size != Size::Original {
            return Ok(());
        }
        let size = self.size.as_str();
        let video = sqlx::query_scalar!(
            "SELECT video FROM download_files
             WHERE copy_id = ?1 AND size = ?2 AND audio = ?3 AND burned = ?4 AND kept IS NULL AND state <> 'failed'",
            self.copy,
            size,
            self.audio,
            self.burned
        )
        .fetch_optional(&mut **tx)
        .await?;
        if !decodes.plays(video.flatten().as_deref()) {
            self.size = self.instead;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use transcoder_api::StreamKind;

    use super::*;

    #[test]
    fn only_an_sdr_h264_video_in_8_bits_is_copied_as_it_is() {
        let video = MediaStream {
            index: 0,
            kind: StreamKind::Video,
            codec: "h264".into(),
            width: Some(1920),
            height: Some(1080),
            bitrate: Some(9_500_000),
            pix_fmt: Some("yuv420p".into()),
            ..MediaStream::default()
        };
        let audio = MediaStream { index: 1, kind: StreamKind::Audio, codec: "truehd".into(), ..MediaStream::default() };
        let media = |video: MediaStream| MediaInfo {
            duration_ms: Some(5_340_000),
            streams: vec![video, audio.clone()],
            ..MediaInfo::default()
        };
        assert_eq!(original_kbps(&media(video.clone()), 0, Decodes::default()), Some(9_500), "the video's own bitrate");
        let hevc = MediaStream { codec: "hevc".into(), ..video.clone() };
        assert_eq!(original_kbps(&media(hevc), 0, Decodes::default()), None);
        let ten_bits = MediaStream { pix_fmt: Some("yuv420p10le".into()), bit_depth: Some(10), ..video.clone() };
        assert_eq!(original_kbps(&media(ten_bits), 0, Decodes::default()), None, "browsers don't play High 10");
        let hdr = MediaStream { dynamic_range: Some(transcoder_api::DynamicRange::Hdr10), ..video.clone() };
        assert_eq!(original_kbps(&media(hdr), 0, Decodes::default()), None);
        let woven = MediaStream { interlaced: Some(true), ..video.clone() };
        assert_eq!(original_kbps(&media(woven), 0, Decodes::default()), None, "deinterlaced, never copied");
        let turned = MediaStream { rotation: Some(90), ..video.clone() };
        assert_eq!(original_kbps(&media(turned), 0, Decodes::default()), None, "turned, never copied");
        // Matroska saying no stream's bitrate: the file's, less the others'.
        let unsaid = MediaStream { bitrate: None, ..video.clone() };
        let mut film = media(unsaid.clone());
        film.bitrate = Some(10_000_000);
        film.streams[1].bitrate = Some(640_000);
        assert_eq!(original_kbps(&film, 0, Decodes::default()), Some(9_360));
        // Nor the file's: its size over its length.
        let bytes = 6_675_000_000_u64;
        assert_eq!(original_kbps(&media(unsaid), bytes, Decodes::default()), Some(10_000));
    }

    #[test]
    fn an_sdr_hevc_video_is_copied_for_a_device_that_says_it_plays_it() {
        let film = |change: fn(&mut MediaStream)| {
            let mut video = MediaStream {
                index: 0,
                kind: StreamKind::Video,
                codec: "hevc".into(),
                profile: Some("Main 10".into()),
                level: Some(120),
                width: Some(3840),
                height: Some(1600),
                bitrate: Some(12_000_000),
                pix_fmt: Some("yuv420p10le".into()),
                ..MediaStream::default()
            };
            change(&mut video);
            MediaInfo { streams: vec![video], ..MediaInfo::default() }
        };
        let main = |video: &mut MediaStream| {
            (video.profile, video.pix_fmt) = (Some("Main".into()), Some("yuv420p".into()));
        };
        let both = Decodes { hevc: true, hevc10: true };
        let copied = |media: &MediaInfo, decodes| original_kbps(media, 0, decodes).is_some();
        assert!(copied(&film(|_| ()), both) && copied(&film(main), both));
        assert!(!copied(&film(|_| ()), Decodes { hevc: true, hevc10: false }), "in 10 bits, where it plays 8");
        assert!(copied(&film(main), Decodes { hevc: true, hevc10: false }));
        assert!(!copied(&film(main), Decodes::default()), "one that hasn't said");
        assert!(!copied(&film(|v| v.dynamic_range = Some(transcoder_api::DynamicRange::Hdr10)), both), "HDR");
        assert!(!copied(&film(|v| v.level = Some(156)), both), "past the level asked about");
        assert!(!copied(&film(|v| (v.width, v.height) = (Some(7680), Some(4320))), both), "8K");
        assert!(!copied(&film(|v| v.frame_rate = Some(120.0)), both));
        assert!(!copied(&film(|v| v.pix_fmt = Some("yuv422p10le".into())), both));
        assert!(!copied(&film(|v| v.profile = Some("Rext".into())), both));
        // Not said by the probe: no device is sure to play it.
        for unsaid in [
            |v: &mut MediaStream| v.level = None,
            |v: &mut MediaStream| v.profile = None,
            |v: &mut MediaStream| v.pix_fmt = None,
        ] {
            assert!(!copied(&film(unsaid), both));
        }
        let av1 =
            film(|v| (v.codec, v.profile, v.pix_fmt) = ("av1".into(), Some("Main".into()), Some("yuv420p".into())));
        assert!(!copied(&av1, both), "neither H.264 nor HEVC");
    }

    #[test]
    fn what_a_device_said_it_plays_is_read_as_it_was_kept() {
        for (hevc, hevc10) in [(false, false), (true, false), (false, true), (true, true)] {
            let said = Decodes { hevc, hevc10 };
            assert_eq!(Decodes::kept(Some(&said.to_keep())), said);
        }
        assert_eq!(Decodes::kept(None), Decodes::default(), "one that hasn't said");
        assert_eq!(Decodes::kept(Some("[\"vvc\"]")), Decodes::default());
        assert_eq!(Decodes::kept(Some("hevc")), Decodes::default(), "not a list");
    }
}
