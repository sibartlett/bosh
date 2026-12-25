//! What callers ask playback with and are told: a play request and its
//! answer, a player's report, what a stream's address answers, and why
//! something can't play.

use std::io;
use std::net::IpAddr;
use std::sync::Arc;

use bytes::Bytes;
use catalog::CatalogError;
use futures_util::stream::BoxStream;
use sources_api::{Source, SourcePath};
use transcoder_api::MediaStream;
use uuid::Uuid;

use super::{Cut, PROFILE_STREAMS};
use crate::automatic::{Lowered, Measures};
use crate::decide::{Asked, Delivery, Method, NoCopy};
use crate::live::Client;
use crate::output::StreamOut;
use crate::profile::DeviceProfile;
use crate::quality::{Offered, Quality, QualityId};
use crate::queue::{Queued, WhatsNext};
use crate::reason::Reason;
use crate::subtitles;

/// Who asks to play: a profile, on a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Who {
    pub profile: Uuid,
    pub device: Uuid,
}

/// A play request (playback.md#asking-to-play).
#[derive(Debug, Clone, PartialEq)]
pub struct PlayRequest {
    pub work: Uuid,
    /// Left out: the server chooses (playback.md#choosing-a-copy).
    pub copy: Option<Uuid>,
    pub profile: DeviceProfile,
    /// Left out: the resume point. A queue's entry whose place is an old
    /// rewatch's starts from 0.
    pub start_ms: Option<i64>,
    /// The audio track, by stream index; left out: the server chooses.
    pub audio: Option<i64>,
    pub asked: Option<Asked>,
    /// What's converted though the device plays it: a player retrying
    /// after the copy failed.
    pub no_copy: NoCopy,
    /// The session this one takes over from.
    pub replaces: Option<Uuid>,
    /// The replaced session plays on until this one first plays, for 30
    /// seconds at most.
    pub keep_previous: bool,
    /// A session of the profile's, on another device, whose History play
    /// this one carries on when it's of the same work, as one that
    /// replaces it does, though it doesn't end it: a cast sent again to
    /// the device it plays on (each try is a device of its own).
    pub carries: Option<Uuid>,
    /// Left out: the one the profile chose on the device, else Automatic.
    pub quality: Option<Quality>,
    /// The quality asked for is the person's choice for the device from now
    /// on.
    pub choose_quality: bool,
    /// Where the player asks from, for the network's memory.
    pub address: Option<IpAddr>,
    /// The subtitles asked for.
    pub subtitles: SubtitlesAsked,
    /// The subtitles asked for are the profile's choice for the show or
    /// movie from now on.
    pub choose_subtitles: bool,
    /// Only a file played as it is: a copy that would stream is passed
    /// over, and with none left, nothing starts, so the device's session
    /// playing goes on.
    pub direct_only: bool,
    /// What the profile's limits allow (accounts.md#limits).
    pub limits: PlayLimits,
    /// What it plays on, for Activity (web.md#activity).
    pub client: Client,
    /// What it plays of the session's queue, and where it was started from
    /// (playback.md#the-queue).
    pub queued: Queued,
}

/// What a profile's limits allow in playing (accounts.md#limits): the
/// works and copies it reaches, its streams at once, and whether its
/// playback may be converted. The default is no limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayLimits {
    /// The libraries and rules: copies elsewhere aren't chosen, and a work
    /// it doesn't see isn't there.
    pub access: catalog::Access,
    /// Its streams at once.
    pub streams: usize,
    /// Whether its playback may be converted: without, only a file played
    /// as it is.
    pub conversion: bool,
}

impl Default for PlayLimits {
    fn default() -> Self {
        Self { access: catalog::Access::everything(), streams: PROFILE_STREAMS, conversion: true }
    }
}

impl From<limits::Effective> for PlayLimits {
    /// What a profile's limits allow in playing.
    fn from(effective: limits::Effective) -> Self {
        Self {
            access: effective.access,
            streams: effective.playing.streams_at_once(),
            conversion: effective.playing.conversion,
        }
    }
}

/// The subtitles a play request asks for (playback.md#asking-to-play).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SubtitlesAsked {
    /// None named: the profile's choice, else its subtitle setting, else
    /// what the file's flags show.
    #[default]
    Unasked,
    /// None.
    Off,
    /// This track, by stream index.
    Track(i64),
}

/// The decision, with its session.
#[derive(Debug, Clone, PartialEq)]
pub struct Played {
    pub session: Uuid,
    pub copy: Uuid,
    pub method: Method,
    /// The stream's key, and the file in it to open first.
    pub key: String,
    pub entry: String,
    /// What plays, in order: one part for a copy of one file.
    pub parts: Vec<PlayedPart>,
    pub start_ms: i64,
    pub duration_ms: Option<i64>,
    pub audio: Option<i64>,
    pub reasons: Vec<Reason>,
    pub quality: PlayedQuality,
    /// The stream comes in several sizes.
    pub adaptive: bool,
    /// The server converts no video.
    pub original_only: bool,
    /// The subtitles that show, and the file in the stream's address that
    /// has them when beside it.
    pub subtitles: Option<PlayedSubtitles>,
    /// The copy's subtitle tracks, for a menu.
    pub subtitle_tracks: Vec<SubtitleTrack>,
    /// The copy's text tracks the session sends beside its stream as
    /// WebVTT when asked ([`super::Playback::track_subtitles_on`]), shown or not,
    /// by stream index.
    pub beside: Vec<i64>,
    /// What the stream sends, of several parts joined the one it starts
    /// in; `None` played as it is.
    pub output: Option<StreamOut>,
    /// Up next's count, when the session picked up the queue its device
    /// left earlier: said once ("Your queue from earlier is still here").
    pub queue_kept: Option<usize>,
    /// The copy's seek previews, once made; served at the stream's key as
    /// [`super::preview_sheet`]s.
    pub previews: Option<catalog::PreviewSet>,
    /// The copy's intro and credits, in order, in its timeline.
    pub markers: Vec<catalog::Marker>,
    /// The copy's chapters, in order, in its timeline.
    pub chapters: Vec<catalog::Chapter>,
}

/// A part of the copy a session plays, in the copy's timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayedPart {
    /// Played as it is: its file at the stream's key. A stream joins the
    /// parts, so its parts have none.
    pub file: Option<String>,
    /// Where it starts, in milliseconds.
    pub start_ms: i64,
    /// How long it is; `None` when not known.
    pub duration_ms: Option<i64>,
    /// What the stream sends in this part, of several it joins: the parts
    /// are made alike, but each in its own size and bitrate, and one may
    /// have fallen back to converting. `None` otherwise.
    pub output: Option<StreamOut>,
    /// Its file as it is, of several, where it was read.
    pub source: Option<crate::live::Source>,
}

/// The subtitles a session shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayedSubtitles {
    /// The track, by stream index.
    pub track: i64,
    pub delivery: Delivery,
    /// The person's rather than the file's flags (`decide::Subtitles`).
    pub theirs: bool,
    /// Beside the stream: the file at the stream's key with them, as
    /// WebVTT.
    pub file: Option<&'static str>,
}

/// A subtitle track of a copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleTrack {
    /// By stream index.
    pub index: i64,
    /// FFprobe's name: `subrip`, `ass`, `hdmv_pgs_subtitle`…
    pub codec: String,
    /// As the file names it (`fre`, `pt-BR`); `None` when undetermined.
    pub language: Option<String>,
    pub title: Option<String>,
    pub forced: bool,
    pub default: bool,
    pub hearing_impaired: bool,
    /// Commentary's subtitles ([`MediaStream::is_commentary`]).
    pub commentary: bool,
    /// Text, rather than pictures.
    pub text: bool,
    /// A subtitle file beside the video, not a track in it.
    pub external: bool,
    /// The marks its label names ([`crate::offered::label_marks`]).
    pub label_marks: Vec<crate::offered::Mark>,
}

impl SubtitleTrack {
    pub(crate) fn of(stream: &MediaStream) -> Self {
        Self {
            index: stream.index,
            codec: stream.codec.clone(),
            language: stream
                .language
                .as_deref()
                .filter(|_| subtitles::language(stream).is_some())
                .map(|l| l.trim().replace('_', "-")),
            title: stream.title.clone().filter(|t| !t.is_empty()),
            forced: stream.forced,
            default: stream.default,
            hearing_impaired: subtitles::is_hearing_impaired(stream),
            commentary: stream.is_commentary(),
            text: subtitles::is_text(stream),
            external: stream.external,
            label_marks: crate::offered::label_marks(stream),
        }
    }
}

/// The quality a session plays at (playback.md#asking-to-play).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayedQuality {
    pub chosen: Quality,
    /// What plays: `None`, the Original.
    pub playing: Option<QualityId>,
    /// The fixed qualities the copy offers, besides the Original and
    /// Automatic.
    pub offered: Vec<Offered>,
    /// The server's own quality for the copy, when it converts the
    /// Original's video; `None` when the Original plays unconverted.
    pub server_choice: Option<QualityId>,
}

/// Where a player is, as it reports it, and what it measured.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub position_ms: i64,
    pub state: PlayState,
    pub measures: Measures,
    /// Someone touched the player since its last report (a key, a tap):
    /// autoplay's run starts again.
    pub touched: bool,
}

/// The answer to a report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reported {
    /// A step of Automatic: the player asks to play again at the quality,
    /// replacing the session.
    pub change: Option<Change>,
    /// What plays next, from the credits, else
    /// [`crate::queue::NEXT_BEFORE_END_MS`] before the end
    /// (playback.md#the-queue).
    pub next: Option<WhatsNext>,
}

/// A step of Automatic, as the player is told it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    /// `None`: the Original.
    pub quality: Option<QualityId>,
    /// Why it went down; `None` for a step up.
    pub reason: Option<Lowered>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayState {
    Playing,
    Paused,
    Buffering,
    Stopped,
}

/// The limits a session can reach (playback.md#sessions).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// The profile's streams.
    Streams,
    /// The server's streams through the transcoder.
    Conversions,
    /// The server's video conversions.
    VideoConversions,
    /// The server converts no video (Settings → Playback).
    NoVideoConversion,
    /// The profile's limits allow no conversion.
    NoConversion,
}

impl Limit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Streams => "streams",
            Self::Conversions => "conversions",
            Self::VideoConversions => "video_conversions",
            Self::NoVideoConversion => "no_video_conversion",
            Self::NoConversion => "no_conversion",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PlayError {
    /// A work or copy that isn't there, or a session that isn't the
    /// profile's.
    #[error("there's no such work, copy or session")]
    NotFound,
    #[error("no copy plays on this device")]
    NotPlayable(Vec<Reason>),
    /// Every copy's location is offline, or a stream is needed and no
    /// transcoder answers.
    #[error("it can't play now: {0}")]
    Unavailable(Unplayable),
    /// The profile's own sessions holding the limit, which it may stop.
    #[error("the {} limit is reached", .limit.as_str())]
    LimitReached { limit: Limit, sessions: Vec<Uuid> },
    /// The session ended.
    #[error("the session ended")]
    Gone,
    /// More play requests from the device than it may send.
    #[error("too many play requests")]
    TooMany,
    #[error(transparent)]
    Catalog(#[from] CatalogError),
}

/// Why a work can't play now: [`PlayError::Unavailable`]'s, which the API
/// says in the request's language and sends as [`Unplayable::as_str`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unplayable {
    #[error("every copy's location is offline")]
    Offline,
    #[error("its source can't be read")]
    SourceUnreadable,
    #[error("it has no file")]
    NoFile,
    #[error("its connection isn't open")]
    ConnectionClosed,
    #[error("its connection isn't a source")]
    NotASource,
    #[error("its location can't be opened")]
    LocationUnopenable,
    #[error("its file can't be found")]
    FileMissing,
    #[error("its file can't be read")]
    FileUnreadable,
    #[error("a part plays only as it is")]
    PartPlaysAsItIs,
    #[error("the transcoder can't read its file")]
    TranscoderCantRead,
    #[error("its subtitle file can't be read")]
    SubtitlesUnreadable,
    #[error("the transcoder can't make its stream")]
    StreamFailed,
    #[error("the transcoder isn't running")]
    TranscoderDown,
    #[error("a part's stream wasn't made")]
    PartStreamFailed,
    #[error("the transcoder can't make streams now")]
    TranscoderBusy,
    /// The profile's limits can't be read to check the play against
    /// (accounts.md#limits): refused, not played past them.
    #[error("the profile's limits can't be read")]
    LimitsUnreadable,
}

impl Unplayable {
    /// Its stable name, for clients to decide by.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::SourceUnreadable => "source_unreadable",
            Self::NoFile => "no_file",
            Self::ConnectionClosed => "connection_closed",
            Self::NotASource => "not_a_source",
            Self::LocationUnopenable => "location_unopenable",
            Self::FileMissing => "file_missing",
            Self::FileUnreadable => "file_unreadable",
            Self::PartPlaysAsItIs => "part_plays_as_it_is",
            Self::TranscoderCantRead => "transcoder_cant_read",
            Self::SubtitlesUnreadable => "subtitles_unreadable",
            Self::StreamFailed => "stream_failed",
            Self::TranscoderDown => "transcoder_down",
            Self::PartStreamFailed => "part_stream_failed",
            Self::TranscoderBusy => "transcoder_busy",
            Self::LimitsUnreadable => "limits_unreadable",
        }
    }

    /// Why, for people: a key of the server's catalogs
    /// (`crates/i18n/locales`), which the API and the Jellyfin-compatible
    /// API write in the request's language.
    pub fn words(self) -> &'static str {
        match self {
            Self::Offline => "play.why.offline",
            Self::SourceUnreadable => "play.why.sourceUnreadable",
            Self::NoFile => "play.why.noFile",
            Self::ConnectionClosed => "play.why.connectionClosed",
            Self::NotASource => "play.why.notASource",
            Self::LocationUnopenable => "play.why.locationUnopenable",
            Self::FileMissing => "play.why.fileMissing",
            Self::FileUnreadable => "play.why.fileUnreadable",
            Self::PartPlaysAsItIs => "play.why.partPlaysAsItIs",
            Self::TranscoderCantRead => "play.why.transcoderCantRead",
            Self::SubtitlesUnreadable => "play.why.subtitlesUnreadable",
            Self::StreamFailed => "play.why.streamFailed",
            Self::TranscoderDown => "play.why.transcoderDown",
            Self::PartStreamFailed => "play.why.partStreamFailed",
            Self::TranscoderBusy => "play.why.transcoderBusy",
            Self::LimitsUnreadable => "play.why.limitsUnreadable",
        }
    }
}

/// What a stream's address answers.
pub enum StreamAnswer {
    /// The file, from its source: the caller reads the range asked for.
    File { source: Arc<dyn Source>, path: SourcePath, size: u64, content_type: &'static str, cut: Cut },
    /// A playlist or segment from the transcoder.
    Hls { content_type: String, length: Option<u64>, body: BoxStream<'static, Result<Bytes, io::Error>> },
    /// Text subtitles as WebVTT, from the transcoder: all of them, or
    /// those read so far (`complete` false), which the player asks for
    /// again.
    Subtitles { length: Option<u64>, complete: bool, body: BoxStream<'static, Result<Bytes, io::Error>> },
    /// A sheet of the copy's seek previews, as JPEG.
    Picture { body: Bytes },
}

/// How far a session's subtitles beside its stream have been read
/// ([`super::Playback::subtitles_on`]): the part, and the bytes of its track's
/// WebVTT read. The default is the start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SubtitlesAt {
    pub part: usize,
    pub bytes: u64,
}

/// Subtitles read on ([`super::Playback::subtitles_on`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitlesRead {
    /// WebVTT: from the start, with its header; else cues alone.
    pub text: String,
    /// Where to read on from.
    pub next: SubtitlesAt,
    /// Whether every part's are read: there are no more.
    pub complete: bool,
    /// Whether reading stopped at a part of several whose subtitles can't
    /// be read now: read on from `next` later, or past that part
    /// (`SubtitlesAt { part: next.part + 1, bytes: 0 }`) once they're no
    /// longer wanted (`passed`).
    pub failed: bool,
    /// Whether the play has passed that part: its position is in a later
    /// one, so the part's subtitles would show no more.
    pub passed: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    #[error("there's no such stream")]
    NotFound,
    #[error("the session ended")]
    Gone,
    #[error("the stream can't be made now: {0}")]
    Unavailable(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tracks_language_is_listed_as_the_file_names_it_in_a_form_browsers_read() {
        let track = |language: &str| MediaStream {
            kind: transcoder_api::StreamKind::Subtitle,
            language: Some(language.into()),
            ..MediaStream::default()
        };
        assert_eq!(SubtitleTrack::of(&track(" pt_BR")).language.as_deref(), Some("pt-BR"));
        assert_eq!(SubtitleTrack::of(&track("fre")).language.as_deref(), Some("fre"));
        assert_eq!(SubtitleTrack::of(&track("und")).language, None);
    }
}
