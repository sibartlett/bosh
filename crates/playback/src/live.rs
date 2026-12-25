//! Sessions as administrators' Activity shows them (web.md#activity): what
//! plays each one, where it is and how it plays, as a snapshot; the changes
//! to them as they happen; and stopping one with a message.

use std::net::IpAddr;

use uuid::Uuid;

use crate::{Method, PlayState, Quality, QualityId, Reason, StreamOut};

/// The longest message a session is stopped with, in characters.
pub const STOP_MESSAGE_AT_MOST: usize = 200;

/// What a session plays on, as the player or app says it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Client {
    pub kind: ClientKind,
    /// Home or away when the path decides it independently of the address.
    pub path_home: Option<bool>,
    /// The device's name, as the app or cast device says it ("Living Room
    /// Apple TV"), or for a browser the name the person had given it as it
    /// started; empty for a browser not named, which the client words from
    /// `user_agent`.
    pub device: String,
    /// A browser's or a Jellyfin app's device among its account's devices
    /// (playback.md#an-accounts-devices), whose name is read as it's shown.
    pub account_device: Option<Uuid>,
    /// The app and its version, as a Jellyfin app says them ("Swiftfin
    /// 1.3").
    pub app: Option<String>,
    /// A browser's user agent, cut short.
    pub user_agent: Option<String>,
    /// For a cast, the profile who cast it.
    pub cast_by: Option<Uuid>,
    /// The browser's session or the app's token it's asked with, which it
    /// ends with (accounts.md#what-ends-with-a-sign-in); none for a cast, whose own rule
    /// says when it ends (casting.md#who-may-cast).
    pub sign_in: Option<Uuid>,
}

impl Client {
    /// The client, with what it says kept within bounds.
    pub fn bounded(mut self) -> Self {
        self.device = self.device.chars().filter(|c| !c.is_control()).take(100).collect::<String>().trim().to_owned();
        self.app =
            self.app.map(|a| a.chars().filter(|c| !c.is_control()).take(100).collect::<String>().trim().to_owned());
        self.app = self.app.filter(|a| !a.is_empty());
        self.user_agent = self.user_agent.map(|a| a.chars().filter(|c| !c.is_control()).take(256).collect());
        self
    }
}

/// What kind of client plays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ClientKind {
    /// Bosh's web client.
    #[default]
    Browser,
    /// A Jellyfin app, through the Jellyfin-compatible API.
    Jellyfin,
    Cast,
    AirPlay,
}

impl ClientKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Browser => "browser",
            Self::Jellyfin => "jellyfin",
            Self::Cast => "cast",
            Self::AirPlay => "airplay",
        }
    }
}

/// A live session, as Activity shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Live {
    pub id: Uuid,
    pub profile: Uuid,
    pub work: Uuid,
    pub copy: Uuid,
    pub client: Client,
    /// Where it is now, in milliseconds: its last report, moved on by the
    /// time since while it plays.
    pub position_ms: i64,
    pub duration_ms: Option<i64>,
    pub state: PlayState,
    /// When it started, in milliseconds since 1970.
    pub started_ms: i64,
    /// Where the player asked from.
    pub address: Option<IpAddr>,
    pub method: Method,
    pub reasons: Vec<Reason>,
    /// What the transcoder makes, for a stream.
    pub output: Option<StreamOut>,
    pub chosen: Quality,
    /// The quality it plays at; `None`: the Original.
    pub playing: Option<QualityId>,
    /// What it sends, in kbps: its stream's bitrate while it plays, 0
    /// paused; `None` where it isn't known.
    pub kbps: Option<u32>,
    /// The copy's file as it is, where it was read: of several parts, the
    /// one playing, as `output` and `kbps` are its.
    pub source: Option<Source>,
}

/// A copy's file as it is, as Activity's How it plays says it goes in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Source {
    /// Its container's name: `mkv`, `mp4`.
    pub container: Option<String>,
    /// Its bitrate, kbps.
    pub kbps: Option<u32>,
    pub video: Option<SourceVideo>,
    pub audio: Option<SourceAudio>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceVideo {
    /// FFmpeg's name: `h264`, `hevc`, `av1`.
    pub codec: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// `sdr`, `hdr10`, `hdr10plus`, `hlg` or `dolby_vision`.
    pub dynamic_range: &'static str,
    pub dv_profile: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceAudio {
    pub codec: String,
    pub channels: Option<i64>,
    pub language: Option<String>,
}

impl Source {
    /// From a file's probe, and its audio track that plays.
    pub(crate) fn of(media: &transcoder_api::MediaInfo, audio: Option<i64>) -> Self {
        let video = media.video().map(|v| SourceVideo {
            codec: v.codec.clone(),
            width: v.width,
            height: v.height,
            dynamic_range: match v.dynamic_range.unwrap_or_default() {
                transcoder_api::DynamicRange::Sdr => "sdr",
                transcoder_api::DynamicRange::Hdr10 => "hdr10",
                transcoder_api::DynamicRange::Hdr10plus => "hdr10plus",
                transcoder_api::DynamicRange::Hlg => "hlg",
                transcoder_api::DynamicRange::DolbyVision => "dolby_vision",
            },
            dv_profile: v.dv_profile,
        });
        let chosen =
            audio.and_then(|index| media.streams.iter().find(|s| s.index == index)).or_else(|| media.default_audio());
        let audio =
            chosen.map(|a| SourceAudio { codec: a.codec.clone(), channels: a.channels, language: a.language.clone() });
        let kbps = media.bitrate.and_then(|b| u32::try_from(b / 1000).ok());
        Self { container: media.container.clone(), kbps, video, audio }
    }
}

/// A change to the sessions, for Activity's events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveChange {
    Started {
        session: Uuid,
        profile: Uuid,
    },
    /// It paused, played on, or buffered.
    Changed {
        session: Uuid,
        profile: Uuid,
    },
    Ended {
        session: Uuid,
        profile: Uuid,
    },
    /// An administrator stopped it ([`crate::Playback::stop`]): its player
    /// or app is told, with the message.
    Stopped {
        session: Uuid,
        profile: Uuid,
        note: StopNote,
    },
}

impl LiveChange {
    pub fn session(&self) -> Uuid {
        match self {
            Self::Started { session, .. }
            | Self::Changed { session, .. }
            | Self::Ended { session, .. }
            | Self::Stopped { session, .. } => *session,
        }
    }

    pub fn profile(&self) -> Uuid {
        match self {
            Self::Started { profile, .. }
            | Self::Changed { profile, .. }
            | Self::Ended { profile, .. }
            | Self::Stopped { profile, .. } => *profile,
        }
    }
}

/// Who stopped a session, and what they said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopNote {
    /// The administrator's profile's name.
    pub by: String,
    /// Their message, plain text, cleaned ([`clean_message`]); `None` for
    /// none.
    pub message: Option<String>,
}

/// A stop's message as it's kept: plain text of 200 characters at most,
/// with control characters (but for spaces) and direction overrides taken
/// out, and spaces at its ends; `None` when nothing's left.
pub fn clean_message(message: &str) -> Option<String> {
    let kept: String = message
        .chars()
        .map(|c| if c == '\n' || c == '\t' || c == '\r' { ' ' } else { c })
        .filter(|c| !c.is_control() && !is_direction_override(*c))
        .collect();
    let kept: String = kept.trim().chars().take(STOP_MESSAGE_AT_MOST).collect();
    let kept = kept.trim_end().to_owned();
    (!kept.is_empty()).then_some(kept)
}

/// Unicode's direction embeddings, overrides and isolates, which could make
/// the message read otherwise than written.
fn is_direction_override(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_plain_text_of_200_characters_at_most() {
        assert_eq!(clean_message("  Time for bed.  ").as_deref(), Some("Time for bed."));
        assert_eq!(clean_message("a\u{202E}b\u{0007}c\nd").as_deref(), Some("abc d"));
        assert_eq!(clean_message(" \u{2066} "), None);
        assert_eq!(clean_message(&"é".repeat(250)).map(|m| m.chars().count()), Some(200));
        assert_eq!(clean_message("<b>hi</b>").as_deref(), Some("<b>hi</b>"), "kept as text, never read as HTML");
    }
}
