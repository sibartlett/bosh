// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/server/src/cast/profile.rs and airplay/device.rs
// (https://github.com/pley-media-server/pley, commit 63a0e7d90), Copyright (c)
// 2026 the Pley authors: its models told apart, and what each plays made a
// table of rows that give playback's device profiles.
//! What each device plays (casting.md#what-each-device-plays). Cast and
//! AirPlay devices don't say what they decode, so the server knows them by
//! model: each model is a row here, which gives playback the device's
//! profile ([`playback::DeviceProfile`]). A new model is a row.
//!
//! Text subtitles go beside the stream as WebVTT on every row: a Google
//! Cast player shows them from there, and an AirPlay player from the
//! stream's playlist, which names them ([`playback::subtitled`]). Picture
//! subtitles, which no row shows, are burned in.

use playback::DeviceProfile;
use playback::profile::{Hdr, Hls, Screen, Segments, VideoDecoder};

use crate::devices::Protocol;
use crate::googlecast::setup::Hardware;

/// A model's row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Model {
    /// Every Google Cast device: the first Chromecasts, TVs with Cast built
    /// in, and any the server doesn't know.
    CastBasic,
    /// Chromecast Ultra, Chromecast with Google TV (4K), Google TV Streamer.
    Cast4k,
    /// Chromecast with Google TV (HD).
    CastHd,
    /// TVs with Google TV or Android TV built in.
    CastAndroidTv,
    AppleTv4k,
    AppleTvHd,
    /// Other AirPlay receivers: TVs with AirPlay 2, Macs.
    AirPlayOther,
}

/// What a row's devices play.
struct Row {
    model: Model,
    /// HEVC beside H.264.
    hevc: bool,
    /// The most lines a picture has: 1080 or 2160.
    lines: i64,
    hdr: &'static [Hdr],
    audio: &'static [&'static str],
    /// Audio sent on to the TV or a receiver as it is.
    passthrough: &'static [&'static str],
    channels: u32,
    /// What a file plays in as it is.
    containers: &'static [&'static str],
    segments: &'static [Segments],
}

/// The table.
const ROWS: &[Row] = &[
    Row {
        model: Model::CastBasic,
        hevc: false,
        lines: 1080,
        hdr: &[],
        audio: &["aac", "mp3"],
        passthrough: &[],
        channels: 2,
        containers: &["mp4", "m4v"],
        segments: &[Segments::Ts],
    },
    Row {
        model: Model::Cast4k,
        hevc: true,
        lines: 2160,
        hdr: &[Hdr::Hdr10],
        audio: &["aac", "mp3"],
        passthrough: &["ac3", "eac3"],
        channels: 6,
        containers: &["mp4", "m4v"],
        segments: &[Segments::Fmp4],
    },
    Row {
        model: Model::CastHd,
        hevc: true,
        lines: 1080,
        hdr: &[],
        audio: &["aac", "mp3"],
        passthrough: &[],
        channels: 2,
        containers: &["mp4", "m4v"],
        segments: &[Segments::Fmp4],
    },
    Row {
        model: Model::CastAndroidTv,
        hevc: true,
        lines: 2160,
        hdr: &[],
        audio: &["aac", "mp3"],
        passthrough: &[],
        channels: 2,
        containers: &["mp4", "m4v"],
        segments: &[Segments::Fmp4],
    },
    Row {
        model: Model::AppleTv4k,
        hevc: true,
        lines: 2160,
        hdr: &[Hdr::Hdr10, Hdr::Hlg, Hdr::DolbyVision],
        audio: &["aac", "ac3", "eac3"],
        passthrough: &[],
        channels: 6,
        containers: &["mp4", "m4v", "mov"],
        segments: &[Segments::Fmp4, Segments::Ts],
    },
    Row {
        model: Model::AppleTvHd,
        hevc: false,
        lines: 1080,
        hdr: &[],
        audio: &["aac", "ac3", "eac3"],
        passthrough: &[],
        channels: 6,
        containers: &["mp4", "m4v", "mov"],
        segments: &[Segments::Ts],
    },
    Row {
        model: Model::AirPlayOther,
        hevc: false,
        lines: 1080,
        hdr: &[],
        audio: &["aac"],
        passthrough: &[],
        channels: 2,
        containers: &["mp4", "m4v"],
        segments: &[Segments::Ts],
    },
];

impl Model {
    /// The basic row of `protocol`'s devices: what a device that refused
    /// its own row's stream gets.
    pub fn basic(protocol: Protocol) -> Model {
        match protocol {
            Protocol::Cast => Model::CastBasic,
            Protocol::AirPlay => Model::AirPlayOther,
        }
    }

    /// The model's device profile.
    pub fn profile(self) -> DeviceProfile {
        // Every model has its row (a test says so); a missing one plays as
        // the basic Cast row would.
        let Some(row) = ROWS.iter().find(|r| r.model == self).or_else(|| ROWS.first()) else {
            return DeviceProfile::default();
        };
        let width = if row.lines >= 2160 { 3840 } else { 1920 };
        let mut video = vec![VideoDecoder {
            codec: "h264".into(),
            profiles: ["Constrained Baseline", "Baseline", "Main", "High"].map(str::to_owned).to_vec(),
            max_width: Some(width),
            max_height: Some(row.lines),
            max_fps: Some(60.0),
            max_bit_depth: Some(8),
            max_level: Some(if row.lines >= 2160 { 51 } else { 42 }),
            max_bitrate: None,
        }];
        if row.hevc {
            video.push(VideoDecoder {
                codec: "hevc".into(),
                profiles: vec!["Main".into(), "Main 10".into()],
                max_width: Some(width),
                max_height: Some(row.lines),
                max_fps: Some(60.0),
                max_bit_depth: Some(10),
                max_level: Some(if row.lines >= 2160 { 153 } else { 123 }),
                max_bitrate: None,
            });
        }
        DeviceProfile {
            containers: row.containers.iter().map(|c| (*c).to_owned()).collect(),
            video,
            hdr: row.hdr.to_vec(),
            audio_decode: row.audio.iter().map(|c| (*c).to_owned()).collect(),
            audio_passthrough: row.passthrough.iter().map(|c| (*c).to_owned()).collect(),
            // Each row's codecs decode at its output's channels.
            audio_decode_channels: Default::default(),
            audio_channels: row.channels,
            subtitles: vec!["webvtt".into()],
            audio_track_switching: false,
            seamless_switch: false,
            hls: Some(Hls { segments: row.segments.to_vec(), variants: true, ..Hls::default() }),
            screen: Some(Screen { width, height: row.lines }),
            part_lists: false,
        }
        .bounded()
    }

    /// The HLS it is sent is of fMP4 segments, which Google's player is told.
    pub fn fmp4(self) -> bool {
        ROWS.iter().find(|r| r.model == self).is_some_and(|r| r.segments.first() == Some(&Segments::Fmp4))
    }
}

/// The row of a Cast device of mDNS model `model`, with what its setup API
/// said. The models Google lists as playing HEVC, 4K and HDR10 get them;
/// Google TV and Android TV, nearly all of which decode HEVC, get it up to
/// 4K, in SDR (an HDR stream on a screen without HDR plays washed out
/// rather than failing, so it is never guessed); everything else gets the
/// basic row. A device whose owner turned 4K off gets no 4K row.
pub fn cast_model(model: Option<&str>, hardware: Option<&Hardware>) -> Model {
    let names: Vec<String> =
        [model, hardware.and_then(|h| h.model.as_deref()), hardware.and_then(|h| h.product.as_deref())]
            .into_iter()
            .flatten()
            .map(str::to_lowercase)
            .collect();
    let named = |known: &[&str]| names.iter().any(|n| known.contains(&n.as_str()));
    let no_4k = hardware.is_some_and(|h| h.no_4k);
    if named(&["chromecast ultra", "google tv streamer", "kirkwood", "sabrina"]) {
        if no_4k { Model::CastHd } else { Model::Cast4k }
    } else if named(&["chromecast hd", "boreal"]) || (no_4k && hardware.is_some_and(|h| h.android_tv)) {
        Model::CastHd
    } else if hardware.is_some_and(|h| h.android_tv) {
        Model::CastAndroidTv
    } else {
        Model::CastBasic
    }
}

/// The row of an AirPlay device of `model`: `AppleTV5,3` is the HD, 6 and
/// later the 4Ks; anything else is another receiver.
pub fn airplay_model(model: Option<&str>) -> Model {
    let Some(rest) = model.and_then(|m| m.strip_prefix("AppleTV")) else { return Model::AirPlayOther };
    match rest.split(',').next().and_then(|major| major.parse::<u32>().ok()) {
        Some(major) if major >= 6 => Model::AppleTv4k,
        _ => Model::AppleTvHd,
    }
}

/// Whether the AirPlay model is an Apple TV, rather than another receiver.
pub fn apple_tv(model: Option<&str>) -> bool {
    matches!(airplay_model(model), Model::AppleTv4k | Model::AppleTvHd)
}

/// How many digits the PIN an AirPlay device of `model` shows has, where
/// that is known: an Apple TV's are 4. A TV with AirPlay built in may ask
/// for a password set in its settings instead.
pub fn pin_digits(model: Option<&str>) -> Option<u8> {
    apple_tv(model).then_some(4)
}

#[cfg(test)]
mod tests {
    use playback::NoCopy;
    use playback::decide::{Converter, Input, decide};
    use playback::subtitles::Wanted;
    use transcoder_api::{AudioCodec, AudioMode, MediaInfo, MediaStream, StreamKind};

    use super::*;

    const EVERY: [Model; 7] = [
        Model::CastBasic,
        Model::Cast4k,
        Model::CastHd,
        Model::CastAndroidTv,
        Model::AppleTv4k,
        Model::AppleTvHd,
        Model::AirPlayOther,
    ];

    fn hardware(model: &str, product: &str, android_tv: bool) -> Hardware {
        Hardware { model: Some(model.into()), product: Some(product.into()), android_tv, ..Hardware::default() }
    }

    /// What a profile's video is: (codecs, lines, HDR).
    fn video(model: Model) -> (Vec<String>, Option<i64>, Vec<Hdr>) {
        let p = model.profile();
        (p.video.iter().map(|v| v.codec.clone()).collect(), p.video[0].max_height, p.hdr)
    }

    #[test]
    fn every_model_has_its_row() {
        for model in EVERY {
            assert_eq!(ROWS.iter().filter(|r| r.model == model).count(), 1, "{model:?}");
            let p = model.profile();
            assert_eq!(p.subtitles, ["webvtt"], "{model:?}: text beside, pictures burned in");
            assert!(p.plays_track("aac", 2), "{model:?}");
        }
    }

    #[test]
    fn every_cast_device_plays_h264_at_1080p_with_stereo_aac_in_mp4_or_hls_of_mpeg_ts() {
        let p = Model::CastBasic.profile();
        assert_eq!(video(Model::CastBasic), (vec!["h264".into()], Some(1080), vec![]));
        assert_eq!((p.audio_channels, p.plays_track("ac3", 2)), (2, false));
        assert!(p.plays_container("mp4"));
        assert_eq!(p.hls.unwrap().segments, [Segments::Ts]);
        assert!(!Model::CastBasic.fmp4());
    }

    #[test]
    fn chromecast_ultra_and_google_tv_4k_play_hevc_4k_hdr10_in_fmp4() {
        assert_eq!(video(Model::Cast4k), (vec!["h264".into(), "hevc".into()], Some(2160), vec![Hdr::Hdr10]));
        let p = Model::Cast4k.profile();
        assert!(p.passes_through("ac3") && p.passes_through("eac3"));
        assert_eq!(p.hls.unwrap().segments, [Segments::Fmp4]);
        assert!(Model::Cast4k.fmp4());
        for (model, hardware) in [
            (Some("Chromecast Ultra"), None),
            (Some("Google TV Streamer"), None),
            // Chromecast with Google TV calls itself "Chromecast" over
            // mDNS: its hardware tells it apart from the first ones.
            (Some("Chromecast"), Some(hardware("Chromecast", "sabrina", true))),
        ] {
            assert_eq!(cast_model(model, hardware.as_ref()), Model::Cast4k, "{model:?}");
        }
    }

    #[test]
    fn chromecast_with_google_tv_hd_plays_hevc_at_1080p() {
        assert_eq!(video(Model::CastHd), (vec!["h264".into(), "hevc".into()], Some(1080), vec![]));
        let hd = hardware("Chromecast HD", "boreal", true);
        assert_eq!(cast_model(Some("Chromecast HD"), Some(&hd)), Model::CastHd);
        // Its owner turned 4K off: a 4K one plays as the HD.
        let capped = Hardware { no_4k: true, ..hardware("Google TV Streamer", "kirkwood", true) };
        assert_eq!(cast_model(None, Some(&capped)), Model::CastHd);
    }

    #[test]
    fn tvs_with_google_tv_play_hevc_up_to_4k_without_hdr() {
        assert_eq!(video(Model::CastAndroidTv), (vec!["h264".into(), "hevc".into()], Some(2160), vec![]));
        let tv = hardware("BRAVIA 4K VH2", "BRAVIA_VH2_M_EU", true);
        assert_eq!(cast_model(Some("BRAVIA 4K VH2"), Some(&tv)), Model::CastAndroidTv);
        // Unknown, or a first Chromecast: the basic row.
        assert_eq!(cast_model(Some("LG webOS TV"), None), Model::CastBasic);
        assert_eq!(cast_model(Some("Chromecast"), None), Model::CastBasic);
        assert_eq!(cast_model(Some("Chromecast"), Some(&hardware("Chromecast", "unknown", false))), Model::CastBasic);
    }

    #[test]
    fn an_apple_tv_4k_plays_hevc_4k_and_every_hdr() {
        assert_eq!(airplay_model(Some("AppleTV14,1")), Model::AppleTv4k);
        assert_eq!(airplay_model(Some("AppleTV6,2")), Model::AppleTv4k);
        let (codecs, lines, hdr) = video(Model::AppleTv4k);
        assert_eq!((codecs, lines), (vec!["h264".into(), "hevc".into()], Some(2160)));
        assert!(hdr.contains(&Hdr::Hdr10) && hdr.contains(&Hdr::Hlg) && hdr.contains(&Hdr::DolbyVision));
        let p = Model::AppleTv4k.profile();
        assert!(p.plays_track("eac3", 2) && p.audio_channels == 6);
    }

    #[test]
    fn an_apple_tv_hd_plays_h264_with_dolby_digital() {
        assert_eq!(airplay_model(Some("AppleTV5,3")), Model::AppleTvHd);
        assert_eq!(video(Model::AppleTvHd), (vec!["h264".into()], Some(1080), vec![]));
        assert!(Model::AppleTvHd.profile().plays_track("ac3", 2));
        assert_eq!(Model::AppleTvHd.profile().hls.unwrap().segments, [Segments::Ts]);
    }

    #[test]
    fn other_airplay_receivers_play_h264_with_stereo_aac() {
        assert_eq!(airplay_model(Some("UN55TU8000")), Model::AirPlayOther);
        assert_eq!(airplay_model(None), Model::AirPlayOther);
        let p = Model::AirPlayOther.profile();
        assert_eq!(
            (video(Model::AirPlayOther).0, p.audio_channels, p.plays_track("ac3", 2)),
            (vec!["h264".into()], 2, false)
        );
        assert_eq!(Model::basic(Protocol::AirPlay), Model::AirPlayOther);
        assert_eq!(Model::basic(Protocol::Cast), Model::CastBasic);
    }

    /// What 5.1 DTS in Matroska is sent to `model` as: its codec and
    /// channels.
    fn surround_made(model: Model) -> (AudioCodec, Option<u32>) {
        let streams = vec![
            MediaStream {
                index: 0,
                kind: StreamKind::Video,
                codec: "h264".into(),
                width: Some(1920),
                height: Some(1080),
                ..MediaStream::default()
            },
            MediaStream {
                index: 1,
                kind: StreamKind::Audio,
                codec: "dts".into(),
                channels: Some(6),
                ..MediaStream::default()
            },
        ];
        let media =
            MediaInfo { container: Some("mkv".into()), duration_ms: Some(60_000), streams, ..MediaInfo::default() };
        let profile = model.profile();
        let decision = decide(&Input {
            media: Some(&media),
            container: Some("mkv"),
            profile: &profile,
            audio: None,
            audio_languages: &[],
            asked: None,
            no_copy: NoCopy::default(),
            converter: Converter { fmp4_segments: true, ..Converter::default() },
            quality: None,
            subtitles: &Wanted::Unchosen,
            fmp4: false,
        })
        .unwrap();
        let audio = decision.stream.unwrap().audio.unwrap();
        assert_eq!(audio.mode, AudioMode::Transcode);
        (audio.codec, audio.channels)
    }

    #[test]
    fn surround_is_sent_as_e_ac_3_where_the_device_takes_it_else_stereo_aac() {
        // Apple TVs decode E-AC-3 into their 5.1; a Chromecast 4K passes it
        // through to the TV.
        for model in [Model::AppleTv4k, Model::AppleTvHd, Model::Cast4k] {
            assert_eq!(surround_made(model), (AudioCodec::Eac3, Some(6)), "{model:?}");
        }
        for model in [Model::CastBasic, Model::CastHd, Model::CastAndroidTv, Model::AirPlayOther] {
            assert_eq!(surround_made(model), (AudioCodec::Aac, Some(2)), "{model:?}");
        }
    }

    #[test]
    fn an_apple_tv_s_pin_has_4_digits_and_another_tv_s_isnt_known() {
        assert_eq!(pin_digits(Some("AppleTV5,3")), Some(4));
        assert_eq!(pin_digits(Some("AppleTV14,1")), Some(4));
        assert_eq!(pin_digits(Some("UN55TU8000")), None);
        assert_eq!(pin_digits(None), None);
    }
}
