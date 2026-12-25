//! Playback sessions (playback.md#sessions): asking to play a work, the
//! copy chosen and how it plays, the session the server holds for it, its
//! streams (playback.md#streams), and the progress its reports carry
//! (playback.md#progress-and-markers).
//!
//! Sessions live in memory: a restart ends them, and players ask again.
//! Progress is held with them and written every 10 seconds, and at once on
//! a pause, a seek, a stop and the session's end (overview.md#data).
//!
//! A session's stream is reached by a key in its address, made for the
//! session alone: anyone holding the address gets that session's media,
//! nothing else, until the session ends; then it answers `gone`.
//!
//! A session plays at a quality (playback.md#quality): the one asked for,
//! else the one the profile chose on the device, else Automatic. In
//! Automatic, its reports' measurements step it (playback.md#automatic):
//! the answer to a report names the quality to play, and the player asks
//! to play again, replacing the session; the new one carries the title's
//! Automatic on.
//!
//! Its subtitles (playback.md#subtitles) are the ones asked for, else the
//! profile's choice for the show or movie, else its subtitle setting,
//! else what the file's flags show; a choice asked for is kept as the
//! profile's. A session that replaces another on the same copy keeps a
//! track asked for or chosen exactly, unless the profile chose Off; one
//! the setting or the flags found is found again. Text subtitles beside the stream come from the
//! transcoder as WebVTT, at the session's address too (`subtitles.vtt`).

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use catalog::{
    Catalog, CatalogError, CopyToPlay, Kept, PlayedTo, SubtitleChoice, SubtitlesWanted, TrackLike, WorkToPlay,
};
use context::Context;
use futures_util::stream::BoxStream;
use integrations::Connections;
use sources_api::{Locator, Reader, Source, SourceError, SourcePath};
use tokio::sync::watch;
use transcoder_api::{
    AudioCodec, AudioMode, AudioRequest, JobRequest, MediaInfo, MediaStream, OutputRange, SUBTITLES_AFTER_HEADER,
    SUBTITLES_COMPLETE_HEADER, SegmentFormat, SubtitleRequest, VideoMode,
};
use uuid::Uuid;

use crate::automatic::{self, Automatic, Lowered, Measures, Observed};
use crate::choices;
use crate::decide::{
    Asked, Converter, Decision, Delivery, Input, Method, NoCopy, NotPlayable, Reason, Subtitles, decide,
};
use crate::history::{PlayRow, Record};
use crate::limits_changes::{LimitsChange, LimitsChanges, LimitsChanging};
use crate::live::{Client, Live, LiveChange, StopNote};
use crate::network::{NetworkId, NetworkMemory};
use crate::output::StreamOut;
use crate::parts;
use crate::profile::DeviceProfile;
use crate::quality::{self, CopySize, Offered, Quality, QualityId};
use crate::queue::{Autoplay, EntryKind, QueueKind, QueueListener, Queued, Queues, Takeover, WhatsNext};
use crate::settings::{PictureSubtitles, Settings, SettingsError};
use crate::sidecars;
use crate::subtitles::{self, Wanted};
use crate::transcoder::{Transcoder, TranscoderError, Transcoders};

/// Streams a profile plays at once (accounts.md#limits); per profile with
/// profiles' limits.
pub const PROFILE_STREAMS: usize = 3;
/// How often held progress is written, and ended sessions looked at.
pub const WRITE_EVERY: Duration = Duration::from_secs(10);
/// A session with no report for this long ends.
pub const QUIET_FOR: Duration = Duration::from_secs(90);
/// An ended session's addresses answer `gone` for this long, then it's
/// forgotten.
pub const FORGOTTEN_AFTER: Duration = Duration::from_secs(15 * 60);
/// Reports a session sends a second at most; more are answered as the last
/// was, unless they change its state. Nor is a position written at once
/// more often: a change of state sooner is written with the next tick.
const REPORT_EVERY: Duration = Duration::from_secs(1);
/// Play requests a profile sends a second at most. Counted by profile, not
/// by the device the request names: a client chooses that.
const PLAYS_A_SECOND: usize = 10;
/// Profiles whose play requests are counted at most.
const PROFILES_AT_MOST: usize = 4096;
/// A position this far from where the last report and the time since put
/// it is a seek, written at once.
const SEEK_AT_LEAST_MS: i64 = 30_000;
/// HLS segments' length the transcoder is asked for (playback.md#streams):
/// the first picture waits for a whole segment, converted or read from a
/// waking disk, and players buffer one or two before they play. Copied
/// video is cut at the file's keyframes, so its segments are at least this
/// long.
const SEGMENT_SECONDS: f64 = 4.0;
/// A file read ahead for a profile ([`Playback::read_ahead`]) isn't read
/// ahead again for it, from the same place, this soon: it's in the cache.
const READ_AHEAD_AGAIN: Duration = Duration::from_secs(60);
/// Reads ahead remembered at most, for every profile.
const READS_AHEAD_KEPT: usize = 4096;
/// Reads ahead under way at once, for every profile.
const READING_AHEAD_AT_MOST: usize = 4;
/// How long a direct play holds the transcoder's background work, renewed
/// with each report while it plays.
const HOLD_MS: u64 = 60_000;
/// Bytes of a stream key: 256 bits.
const KEY_BYTES: usize = 32;
/// A session kept while its replacement gets ready ends when that first
/// plays, or after this long.
const KEPT_FOR: Duration = Duration::from_secs(30);
/// Changes to the sessions kept for a listener that falls behind.
const CHANGES_KEPT: usize = 256;
/// The most of a part's subtitles read at once: the rest are read next
/// time.
const SUBTITLES_READ_AT_MOST: usize = 16 * 1024 * 1024;
/// The name of a session's text subtitles beside its stream.
pub const SUBTITLES_FILE: &str = "subtitles.vtt";

/// Plays works and holds their sessions. Cheap to clone.
#[derive(Clone)]
pub struct Playback {
    inner: Arc<Inner>,
}

/// What a profile's limits let it reach now, read again as each session
/// starts: the limits a play request carries were read before it, and may
/// have changed since (accounts.md#limits). The API gives it from the
/// limits part as it's given playback (`Api::with_playback`); without it, a
/// request's limits are all there is.
pub trait LimitsNow: Send + Sync + 'static {
    /// `profile`'s access now; an error when it can't be read, which ends
    /// the session rather than let it play past its limits.
    fn access<'a>(
        &'a self,
        profile: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<catalog::Access, String>> + Send + 'a>>;
}

/// A profile's streams that playback doesn't hold, counted with its plays
/// against its streams limit: its Live TV sessions. Given as the server
/// starts (`Api::with_tuning`); without it, plays alone count.
pub trait OtherStreams: Send + Sync + 'static {
    /// `profile`'s streams but the one on `device`, which a play starting
    /// there ends.
    fn streams_of(&self, profile: Uuid, device: Uuid) -> Vec<Uuid>;

    /// The count both sides hold while they count a profile's streams and
    /// start one, so a film and a channel starting at the same moment
    /// can't both get past the limit: playback's own. `None` where there's
    /// none to share.
    fn counting(&self) -> Option<StreamsCount> {
        None
    }

    /// Ends what plays for `profile` on `device` (its film), for a channel
    /// that plays there now and needs the film's transcoder. Nothing where
    /// there's none to end.
    fn end_device<'a>(
        &'a self,
        profile: Uuid,
        device: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        let _ = (profile, device);
        Box::pin(async {})
    }
}

/// Plays count with Live TV's sessions against a profile's streams.
impl OtherStreams for Playback {
    fn streams_of(&self, profile: Uuid, device: Uuid) -> Vec<Uuid> {
        Playback::streams_of(self, profile, device)
    }

    fn counting(&self) -> Option<StreamsCount> {
        Some(self.inner.counting.clone())
    }

    fn end_device<'a>(
        &'a self,
        profile: Uuid,
        device: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            Playback::end_device(self, profile, device).await;
        })
    }
}

/// One count of a profile's streams, plays and Live TV's sessions
/// together: held while a stream is counted and started, by whichever
/// starts it. Always taken before either side's own state. Cheap to clone.
#[derive(Clone, Default)]
pub struct StreamsCount(Arc<Mutex<()>>);

impl StreamsCount {
    /// Holds the count until the guard drops: never across an await.
    pub fn hold(&self) -> std::sync::MutexGuard<'_, ()> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whether a file being sent was cut off: its session ended because the
/// profile's limits no longer let it through (accounts.md#limits). Other
/// ends leave a response already being sent to run on.
#[derive(Clone)]
pub struct Cut(watch::Receiver<bool>);

impl Cut {
    /// One never cut off.
    pub fn never() -> Self {
        Self(watch::channel(false).1)
    }

    /// `body`, ending in an error once its session is cut off, so a
    /// response being sent stops short rather than run to its end.
    pub fn guard<S>(self, body: S) -> BoxStream<'static, Result<Bytes, io::Error>>
    where
        S: futures_util::Stream<Item = Result<Bytes, io::Error>> + Send + 'static,
    {
        use futures_util::StreamExt;
        let body = body.boxed();
        Box::pin(futures_util::stream::unfold((body, Some(self.0)), |(mut body, cut)| async move {
            let Some(mut cut) = cut else {
                return body.next().await.map(|item| (item, (body, None)));
            };
            // `Ok`: the body's next; `Err`: the watch ended, cut off or not.
            let next = tokio::select! {
                biased;
                ended = cut.wait_for(|cut| *cut) => Err(ended.is_ok()),
                item = body.next() => Ok(item),
            };
            let ended = match next {
                Ok(item) => return item.map(|item| (item, (body, Some(cut)))),
                Err(ended) => ended,
            };
            if ended {
                let rest: BoxStream<'static, Result<Bytes, io::Error>> = Box::pin(futures_util::stream::empty());
                return Some((Err(cut_off()), (rest, None)));
            }
            // The session is forgotten without being cut off: it runs on.
            body.next().await.map(|item| (item, (body, None)))
        }))
    }
}

fn cut_off() -> io::Error {
    io::Error::other("the session was ended: the profile's limits no longer let it through")
}

struct Inner {
    context: Context,
    db: db::Db,
    catalog: Catalog,
    connections: Connections,
    transcoders: Transcoders,
    /// The server's playback settings, as last saved.
    settings: Mutex<Settings>,
    /// One change of the settings at a time, read, changed and saved
    /// whole, so two changes close together both hold.
    changing: tokio::sync::Mutex<()>,
    state: Mutex<State>,
    /// One write of progress at a time, each taken as it is then, so a
    /// later position is never overwritten by an earlier one.
    writing: tokio::sync::Mutex<()>,
    /// Profiles' limits now, read again as each session starts.
    limits: std::sync::OnceLock<Arc<dyn LimitsNow>>,
    /// Profiles' streams outside playback, counted with their plays.
    other_streams: std::sync::OnceLock<Arc<dyn OtherStreams>>,
    /// Held while a play's streams are counted and it starts, as Live TV
    /// holds it for its sessions ([`OtherStreams::counting`]).
    counting: StreamsCount,
    /// Sessions starting, changing, ending and stopped, for Activity.
    changes: tokio::sync::broadcast::Sender<LiveChange>,
    /// Profiles' autoplay, read as what plays next is named.
    autoplay: std::sync::OnceLock<Arc<dyn Autoplay>>,
    /// Told of each change to a queue.
    queue_listener: std::sync::OnceLock<QueueListener>,
    /// Seek previews' sheets, served at sessions' keys.
    previews: std::sync::OnceLock<Arc<crate::previews::Previews>>,
    /// The server's places, which tell home from away once set.
    places: std::sync::OnceLock<places::Places>,
    /// Told as each change to limits or ratings ends, for plays waiting on
    /// one being made.
    limits_settled: tokio::sync::Notify,
}

#[derive(Default)]
pub(crate) struct State {
    sessions: HashMap<Uuid, Session>,
    /// Stream keys to their sessions.
    keys: HashMap<String, Uuid>,
    /// Each profile's play requests in the last second.
    plays: HashMap<Uuid, VecDeque<Duration>>,
    /// What each profile had read ahead lately ([`Playback::read_ahead`]),
    /// and when.
    read_ahead: HashMap<(Uuid, String), Duration>,
    /// Reads ahead under way.
    reading_ahead: usize,
    networks: Option<NetworkMemory>,
    /// The sessions' queues (playback.md#the-queue).
    pub(crate) queues: Queues,
    /// Changes to limits and ratings, being made and made lately
    /// ([`Playback::limits_changing`]): a play that read its limits before
    /// one that may touch it reads them again before its session replaces
    /// the device's.
    limits_changes: LimitsChanges,
    /// Files still being sent of sessions forgotten: what limits changed
    /// cut off, as they do a session's not yet forgotten.
    sending: Vec<Sending>,
}

impl State {
    /// The sessions Activity shows: not one kept playing while the one
    /// replacing it gets ready, nor one being registered, not yet shown.
    fn live(&self) -> impl Iterator<Item = &Session> {
        self.sessions.values().filter(|s| s.ended.is_none() && s.kept.is_none() && s.shown.ready)
    }
}

/// A file response still being sent of a session forgotten
/// ([`FORGOTTEN_AFTER`] after it ended), for as long as it's sent.
struct Sending {
    /// Its session's.
    id: Uuid,
    profile: Uuid,
    work: Uuid,
    copy: Uuid,
    cut: watch::Sender<bool>,
}

impl Sending {
    /// Whether it's still being sent and not cut off.
    fn running(&self) -> bool {
        self.cut.receiver_count() > 0 && !*self.cut.borrow()
    }
}

struct Session {
    id: Uuid,
    key: String,
    profile: Uuid,
    device: Uuid,
    work: Uuid,
    copy: Uuid,
    edition_key: String,
    /// The work's title and kind, for its queue.
    title: String,
    entry_kind: EntryKind,
    queue_kind: QueueKind,
    /// An extra or a trailer, after which nothing plays on its own.
    extra: bool,
    duration: Option<i64>,
    /// The copy's intro and credits, and its chapters, in the stream's
    /// timeline (playback.md#progress-and-markers).
    timeline: catalog::Timeline,
    /// Where the credits start: watched from there, and Up next.
    credits: Option<i64>,
    method: Method,
    stream: Stream,
    position: i64,
    state: PlayState,
    /// A position not yet written.
    dirty: bool,
    /// Marked watched in this session.
    watched: bool,
    /// Where it was written to be since then, having gone back.
    back: Option<i64>,
    last_report: Duration,
    ended: Option<Duration>,
    /// The quality chosen.
    chosen: Quality,
    /// The title's Automatic, when chosen; carried to the session that
    /// replaces this one.
    auto: Option<Automatic>,
    /// A step Automatic decided on, which the player is told until it
    /// replaces the session.
    change: Option<Change>,
    /// The network it plays on, for the network's memory.
    network: Option<NetworkId>,
    /// Kept playing while the session that replaces it, named, gets ready,
    /// until this time.
    kept: Option<(Uuid, Duration)>,
    /// It has played since it started.
    played: bool,
    /// The subtitles it shows.
    subtitles: Option<Subtitles>,
    /// The subtitles asked for by name on its copy (a track, or `None`:
    /// off), not by the profile's choice: a retry on the copy asks again.
    subtitles_asked: Option<Option<i64>>,
    /// The profile's choice its subtitles were found for, if they were:
    /// one that replaces it shows the same track again only for the same
    /// choice, not a track the file's flags or the setting found.
    subtitles_for: Option<TrackLike>,
    /// The copy's parts, in order: one for a copy of one file.
    parts: Vec<SessionPart>,
    /// Set once the profile's limits end it: its files being sent stop.
    cut: watch::Sender<bool>,
    /// Its play, as History keeps it.
    record: Record,
    /// What Activity shows of it: set as it starts.
    shown: Shown,
    /// Who stopped it, and their message, once an administrator did.
    stopped: Option<StopNote>,
    /// Ended to make room for a session of its device's that carries its
    /// play on (a cast sent again, on a server with no room for both).
    gave_way: bool,
}

/// What Activity shows of a session besides what playing it keeps.
#[derive(Debug, Clone, Default)]
struct Shown {
    /// Set once it's shown: a session being registered isn't yet.
    ready: bool,
    client: Client,
    started_ms: i64,
    address: Option<IpAddr>,
    reasons: Vec<Reason>,
    output: Option<StreamOut>,
    playing: Option<QualityId>,
    /// The copy's own bitrate.
    original_kbps: Option<u32>,
}

/// A part of the copy a session plays.
#[derive(Debug, Clone, Default)]
struct SessionPart {
    /// Its file, for its seek previews; `None` for a part that isn't one
    /// of the catalog's files.
    file: Option<Uuid>,
    /// Where it starts in the copy's timeline, and how long it is, in
    /// milliseconds.
    start: i64,
    length: Option<i64>,
    /// The file as the transcoder reads it, for subtitles beside the
    /// stream; `None` where it can't.
    input: Option<String>,
    /// The subtitle file beside it that shows, as the transcoder reads it;
    /// `None` for a track of the file's own, or where it can't.
    subtitle_file: Option<String>,
    /// Its own track of the subtitles that show, by its stream index.
    subtitle_track: Option<i64>,
    /// The text tracks it sends beside the stream when asked, shown or
    /// not (playback.md#subtitles).
    texts: Vec<PartText>,
    /// What its stream sends, joined with the others'.
    output: Option<StreamOut>,
    /// Its file as it is, where it was read.
    source: Option<crate::live::Source>,
}

impl Session {
    /// The part at `position` in the copy. Where one after a part of
    /// unknown length starts isn't known, so none of those is taken to be
    /// there.
    fn part_at(&self, position: i64) -> Option<&SessionPart> {
        let known = parts::known(self.parts.iter().map(|p| p.length));
        let starts: Vec<i64> = self.parts.iter().take(known).map(|p| p.start).collect();
        self.parts.get(parts::at(&starts, position).0)
    }
}

/// A text track a part sends beside the stream when asked.
#[derive(Debug, Clone)]
struct PartText {
    /// The copy's track, by the first part's stream index.
    track: i64,
    /// The part's own track like it, by its stream index.
    own: i64,
    /// The subtitle file it is, as the transcoder reads it; `None` for a
    /// track of the file's own.
    file: Option<String>,
}

/// What a session sends.
#[derive(Clone)]
enum Stream {
    /// The files, read from their source: one per part, played one after
    /// the other.
    Files(Vec<FilePart>),
    /// HLS jobs of the transcoder's, one per part: a copy of several parts
    /// joins them (`parts`), each part's lower renditions past `variants`
    /// left out.
    Hls { transcoder: Transcoder, jobs: Vec<String>, variants: u32, remake: Arc<Remake> },
}

/// A stream that joins its parts' jobs, as a request for one of its files
/// finds it.
struct Joined<'a> {
    key: &'a str,
    transcoder: &'a Transcoder,
    jobs: &'a [String],
    remake: &'a Remake,
}

/// What makes a copy of several parts' jobs again, one the transcoder let
/// expire (a part played long before, sought back to): each part's request,
/// to start when asked, and what its first job was, which the one made
/// again must be; the playlists read of each part's job, which name the
/// same files; and one remaking at a time.
#[derive(Default)]
struct Remake {
    /// `None` for a part that can't be made again as it was: one converted
    /// in fMP4, whose init the player has is the encoder's of the time.
    parts: Vec<Option<(JobRequest, Made)>>,
    playlists: std::sync::Mutex<HashMap<(usize, String), String>>,
    /// Parts made again otherwise than before: not made again after.
    refused: std::sync::Mutex<Vec<usize>>,
    one_at_a_time: tokio::sync::Mutex<()>,
}

/// What a job was made as: what a player of its playlists takes it to be.
#[derive(Debug, Clone, PartialEq)]
struct Made {
    duration_ms: i64,
    segment_count: u32,
    segment_format: SegmentFormat,
    variants: u32,
    video: Option<VideoMode>,
}

impl Made {
    fn of(created: &transcoder_api::JobCreated) -> Self {
        Self {
            duration_ms: created.duration_ms,
            segment_count: created.segment_count,
            segment_format: created.segment_format,
            variants: created.variants,
            video: created.video.as_ref().map(|v| v.mode),
        }
    }
}

impl Remake {
    /// What part `index`'s first job was made of and as, if it can be made
    /// again: as it was made (a copy that fell back to converting, say,
    /// converts again).
    fn of(mut request: JobRequest, created: &transcoder_api::JobCreated) -> Option<(JobRequest, Made)> {
        let made = Made::of(created);
        if let (Some(video), Some(mode)) = (request.video.as_mut(), made.video) {
            video.mode = mode;
        }
        let converted = made.video == Some(VideoMode::Transcode);
        (!(converted && made.segment_format == SegmentFormat::Fmp4)).then_some((request, made))
    }
}

/// A part's file, played as it is.
#[derive(Clone)]
struct FilePart {
    source: Arc<dyn Source>,
    path: SourcePath,
    size: u64,
    content_type: &'static str,
    /// Its name at the session's key.
    name: String,
}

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
    /// Left out: the resume point.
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
    /// WebVTT when asked ([`Playback::track_subtitles_on`]), shown or not,
    /// by stream index.
    pub beside: Vec<i64>,
    /// What the stream sends, of several parts joined the one it starts
    /// in; `None` played as it is.
    pub output: Option<StreamOut>,
    /// Up next's count, when the session picked up the queue its device
    /// left earlier: said once ("Your queue from earlier is still here").
    pub queue_kept: Option<usize>,
    /// The copy's seek previews, once made; served at the stream's key as
    /// [`preview_sheet`]s.
    pub previews: Option<catalog::PreviewSet>,
    /// The copy's intro and credits, in order, in its timeline.
    pub markers: Vec<catalog::Marker>,
    /// The copy's chapters, in order, in its timeline.
    pub chapters: Vec<catalog::Chapter>,
}

/// The name, at a session's stream key, of sheet `n` of its seek previews.
pub fn preview_sheet(n: i64) -> String {
    format!("preview-{n}.jpg")
}

/// The sheet a name at a stream key is, if it's one.
fn sheet_named(file: &str) -> Option<i64> {
    let n = file.strip_prefix("preview-")?.strip_suffix(".jpg")?;
    if n.is_empty() || n.len() > 6 || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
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
/// ([`Playback::subtitles_on`]): the part, and the bytes of its track's
/// WebVTT read. The default is the start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SubtitlesAt {
    pub part: usize,
    pub bytes: u64,
}

/// Subtitles read on ([`Playback::subtitles_on`]).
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

/// The quality a play request plays at.
struct Asking {
    chosen: Quality,
    /// The person chose it: it's kept for the device once its session
    /// starts.
    save: bool,
    /// The Automatic it carries on, from the session it replaces.
    carried: Option<Automatic>,
    /// The network's memory where Automatic starts afresh: what it carries,
    /// and how long ago that was set.
    remembered: Option<(u32, Duration)>,
    /// The network whose memory goes once it plays: Automatic picked over
    /// another quality.
    forget: Option<NetworkId>,
}

impl Asking {
    /// What plays on a copy offering `offered`, the Original's bitrate
    /// `original_kbps`: `None`, the Original.
    fn on(&self, offered: &[Offered], original_kbps: Option<u32>) -> Option<QualityId> {
        match self.chosen {
            Quality::Original => None,
            // One it doesn't offer plays the Original (playback.md#quality).
            Quality::Fixed(id) => offered.iter().any(|o| o.id == id).then_some(id),
            Quality::Auto => match &self.carried {
                Some(auto) => auto.on(offered),
                None => automatic::start_at(offered, original_kbps, self.remembered.map(|r| r.0)),
            },
        }
    }
}

/// What ending a session leaves to do once the lock is let go.
struct Ended {
    id: Uuid,
    profile: Uuid,
    /// Its jobs, to end.
    jobs: Option<(Transcoder, Vec<String>)>,
}

/// The profile's limits couldn't be read, and why.
pub(crate) struct LimitsUnread(pub(crate) String);

impl LimitsUnread {
    /// A play refused for it: its own reason, not the catalog's.
    fn refused(self) -> PlayError {
        PlayError::Unavailable(Unplayable::LimitsUnreadable)
    }
}

/// Why a started session wasn't held.
enum NotHeld {
    /// Refused: the streams or conversions limit.
    Refused(PlayError),
    /// The profile's limits changed after they were read: the session, to
    /// check against them again.
    LimitsChanged(Box<Session>),
}

/// How long a play still waits for changes to limits being made: until
/// [`LIMITS_WAIT`] after it first waits.
#[derive(Default)]
struct LimitsWait(std::sync::Mutex<Option<tokio::time::Instant>>);

impl LimitsWait {
    fn until(&self) -> tokio::time::Instant {
        *self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(|| tokio::time::sleep(LIMITS_WAIT).deadline())
    }
}

/// When a play read its profile's limits, and its work's libraries: a
/// change since that may touch it has them read again.
#[derive(Clone, Copy)]
struct Mark<'a> {
    at: u64,
    libraries: Option<&'a [Uuid]>,
}

/// Why a started session wasn't held within its profile's limits.
enum NotWithin {
    /// The limits read again don't reach its copy: the copies of its work
    /// they do reach, to try instead.
    Refused(Vec<Uuid>),
    Fail(PlayError),
}

impl From<PlayError> for NotWithin {
    fn from(err: PlayError) -> Self {
        Self::Fail(err)
    }
}

/// Times a play reads its profile's limits while they keep changing,
/// before its session is held as it is and checked once it runs.
const LIMITS_READ_AT_MOST: usize = 3;

/// How long a play waits for a change to limits or ratings being made,
/// one that may touch it, to be made before it reads its limits.
const LIMITS_WAIT: Duration = Duration::from_secs(5);

/// Ends a started session's jobs when it's dropped before it's held: a
/// play its limits refuse, or one whose caller went meanwhile. In a task
/// of its own, as `discard`'s, so a caller gone doesn't leave them
/// running.
struct Unheld(Option<(Transcoder, Vec<String>)>);

impl Unheld {
    fn of(session: &Session) -> Self {
        match &session.stream {
            Stream::Hls { transcoder, jobs, .. } => Self(Some((transcoder.clone(), jobs.clone()))),
            Stream::Files(_) => Self(None),
        }
    }

    /// Held, or its jobs ended otherwise: nothing to do.
    fn held(&mut self) {
        self.0 = None;
    }
}

impl Drop for Unheld {
    fn drop(&mut self) {
        if let Some((transcoder, jobs)) = self.0.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move { end_jobs(&transcoder, &jobs).await });
        }
    }
}

/// Why trying a copy didn't start it.
enum NotStarted {
    /// This copy can't start: the next is tried.
    NextCopy(Unplayable),
    /// No stream can start now: the next copy is tried, as one played as
    /// it is may, and this is the answer if none does.
    NoStream(PlayError),
    /// None will.
    Fail(PlayError),
}

impl Playback {
    pub fn new(
        context: Context,
        db: db::Db,
        catalog: Catalog,
        connections: Connections,
        transcoders: Transcoders,
    ) -> Self {
        // The network's memory's key, made for this run: the memory goes
        // with it.
        let mut key = [0u8; 32];
        context.random().fill(&mut key);
        let state = State { networks: Some(NetworkMemory::new(key)), ..State::default() };
        Self {
            inner: Arc::new(Inner {
                context,
                db,
                catalog,
                connections,
                transcoders,
                settings: Mutex::new(Settings::default()),
                changing: tokio::sync::Mutex::new(()),
                state: Mutex::new(state),
                writing: tokio::sync::Mutex::new(()),
                limits: std::sync::OnceLock::new(),
                other_streams: std::sync::OnceLock::new(),
                counting: StreamsCount::default(),
                changes: tokio::sync::broadcast::channel(CHANGES_KEPT).0,
                autoplay: std::sync::OnceLock::new(),
                queue_listener: std::sync::OnceLock::new(),
                previews: std::sync::OnceLock::new(),
                places: std::sync::OnceLock::new(),
                limits_settled: tokio::sync::Notify::new(),
            }),
        }
    }

    /// Tells home from away by `places` from now on: the server's own
    /// networks count as home (`places::network::at_home`). Set once; a second is
    /// ignored.
    pub fn set_places(&self, places: places::Places) {
        let _ = self.inner.places.set(places);
    }

    /// Whether a player's request counts as at home; `None` when neither
    /// how it reached the server nor its address says.
    pub fn at_home(&self, path_home: Option<bool>, address: Option<IpAddr>) -> Option<bool> {
        crate::network::home(self.inner.places.get(), path_home, address)
    }

    /// Reads profiles' limits again from `limits` as each session starts,
    /// from now on. Set once, before anything plays; a second is ignored.
    pub fn set_limits(&self, limits: Arc<dyn LimitsNow>) {
        if self.inner.limits.set(limits).is_err() {
            tracing::warn!("playback's limits were set twice: the first stay");
        }
    }

    /// Counts `other` streams of each profile with its plays against its
    /// streams limit, from now on: its Live TV sessions. Set once.
    pub fn set_other_streams(&self, other: Arc<dyn OtherStreams>) {
        if self.inner.other_streams.set(other).is_err() {
            tracing::warn!("playback's other streams were set twice: the first stay");
        }
    }

    /// `who`'s streams outside playback, but the one on its device.
    fn other_streams(&self, who: Who) -> Vec<Uuid> {
        self.inner.other_streams.get().map(|o| o.streams_of(who.profile, who.device)).unwrap_or_default()
    }

    /// What the network at `address` carried lately for `profile`'s
    /// `device`, kbit/s, as Automatic would start a title there
    /// (playback.md#automatic): `None` at home, where it isn't read, and
    /// where it isn't known. For Live TV's choice of feed (live.md#tuning).
    pub fn network_carries(
        &self,
        profile: Uuid,
        device: Uuid,
        address: IpAddr,
        path_home: Option<bool>,
    ) -> Option<u32> {
        if self.at_home(path_home, Some(address)) == Some(true) {
            return None;
        }
        let now = self.now();
        let state = self.state();
        let networks = state.networks.as_ref()?;
        networks.get(now, networks.id(profile, device, address)).map(|(kbps, _)| kbps)
    }

    /// `profile`'s plays but the one on `device`, which a channel starting
    /// there ends: its streams, as Live TV counts them with its sessions.
    pub fn streams_of(&self, profile: Uuid, device: Uuid) -> Vec<Uuid> {
        let state = self.state();
        others(&state, Who { profile, device }, None).filter(|s| s.profile == profile).map(|s| s.id).collect()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> Duration {
        self.inner.context.clock().elapsed()
    }

    /// Reads profiles' autoplay from `autoplay` (playback.md#the-queue),
    /// from now on; without it, every profile autoplays. Set once.
    pub fn set_autoplay(&self, autoplay: Arc<dyn Autoplay>) {
        if self.inner.autoplay.set(autoplay).is_err() {
            tracing::warn!("playback's autoplay was set twice: the first stays");
        }
    }

    /// Tells `listener` of each change to a queue, by its session: the API
    /// sends the targets' state again. Set once.
    pub fn set_queue_listener(&self, listener: QueueListener) {
        if self.inner.queue_listener.set(listener).is_err() {
            tracing::warn!("playback's queue listener was set twice: the first stays");
        }
    }

    /// Serves seek previews' sheets from `previews` at sessions' keys, and
    /// gives them in the play answer. Set once.
    pub fn set_previews(&self, previews: Arc<crate::previews::Previews>) {
        if self.inner.previews.set(previews).is_err() {
            tracing::warn!("playback's seek previews were set twice: the first stay");
        }
    }

    /// Seek previews, where the server makes them.
    pub fn previews(&self) -> Option<Arc<crate::previews::Previews>> {
        self.inner.previews.get().cloned()
    }

    /// The seek previews of a copy's parts: those of its one file, as a
    /// copy of several gets none yet (playback.md#progress-and-markers).
    async fn previews_of(&self, parts: &[SessionPart]) -> Option<catalog::PreviewSet> {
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

    pub(crate) fn state_lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state()
    }

    pub(crate) fn inner_queue_listener(&self) -> Option<&QueueListener> {
        self.inner.queue_listener.get()
    }

    pub(crate) fn autoplay_reader(&self) -> Option<&Arc<dyn Autoplay>> {
        self.inner.autoplay.get()
    }

    pub(crate) fn inner_catalog(&self) -> &Catalog {
        &self.inner.catalog
    }

    pub(crate) fn inner_context(&self) -> &Context {
        &self.inner.context
    }

    pub(crate) fn new_id(&self) -> Uuid {
        self.inner.context.new_id()
    }

    pub(crate) fn now_elapsed(&self) -> Duration {
        self.now()
    }

    pub(crate) fn limits_are_read(&self) -> bool {
        self.inner.limits.get().is_some()
    }

    pub(crate) async fn limits_now_of(&self, profile: Uuid) -> Result<Option<catalog::Access>, LimitsUnread> {
        self.limits_now(profile).await
    }

    /// The live session `device` plays for `profile`, the newest when two
    /// are (one kept while its replacement gets ready).
    pub(crate) fn live_session_of(&self, profile: Uuid, device: Uuid) -> Option<Uuid> {
        let state = self.state();
        state
            .sessions
            .values()
            .filter(|s| s.profile == profile && s.device == device && s.ended.is_none())
            .filter(|s| s.kept.is_none_or(|(by, _)| !is_live(&state, by)))
            .max_by_key(|s| s.id)
            .map(|s| s.id)
    }

    /// Tells the listener a session started, with its queue.
    fn queue_changed_of(&self, session: Uuid) {
        if let Some(listener) = self.inner.queue_listener.get() {
            listener(session);
        }
    }

    /// What a session was started from, with its title as `profile` sees
    /// it; `None` for one it doesn't see, which then starts nothing.
    async fn source_title(
        &self,
        profile: Uuid,
        access: &catalog::Access,
        from: crate::queue::SourceRef,
    ) -> Option<(crate::queue::SourceRef, String)> {
        use crate::queue::SourceKind;
        let catalog = &self.inner.catalog;
        let title = match from.kind {
            SourceKind::Show => catalog
                .queue_titles(access, &[from.id])
                .await
                .ok()
                .and_then(|t| t.into_iter().find(|t| t.kind == "show"))
                .map(|t| t.title),
            SourceKind::Playlist => catalog
                .list_items(access, profile, catalog::ListKind::Playlist, from.id)
                .await
                .ok()
                .flatten()
                .map(|l| l.title),
            SourceKind::BoxSet => catalog
                .list_items(access, profile, catalog::ListKind::BoxSet, from.id)
                .await
                .ok()
                .flatten()
                .map(|l| l.title),
            SourceKind::Collection => catalog
                .list_items(access, profile, catalog::ListKind::Collection, from.id)
                .await
                .ok()
                .flatten()
                .map(|l| l.title),
        };
        title.map(|title| (from, title))
    }

    /// Asks to play a work (playback.md#asking-to-play): chooses the copy,
    /// decides how it plays on the device, checks the limits, and starts
    /// its session, ending the device's previous one.
    pub async fn play(&self, who: Who, request: PlayRequest) -> Result<Played, PlayError> {
        self.count_play(who.profile)?;
        self.play_counted(who, request, false, &LimitsWait::default()).await
    }

    /// Has the transcoder read ahead what playing `request` would read
    /// first (playback.md#reading-ahead): the file of the copy the server
    /// would choose, from where it would start (the resume point, unless
    /// asked), so that it comes from a cache, and the disk is awake, when
    /// it plays. Asked as a work's page opens and as its Play is pointed
    /// at. It starts no session, so the device's own plays on. The same
    /// file from the same place isn't read again for the profile within
    /// [`READ_AHEAD_AGAIN`]. Whether a read was asked for; it goes on in
    /// the background.
    pub async fn read_ahead(&self, who: Who, mut request: PlayRequest) -> Result<bool, PlayError> {
        let Some(transcoder) = self.inner.transcoders.current() else { return Ok(false) };
        // Counted with the profile's plays: each reads the catalog.
        self.count_play(who.profile)?;
        let profile = request.profile.clone().bounded();
        let work =
            self.inner.catalog.work_to_play(&request.limits.access, request.work).await?.ok_or(PlayError::NotFound)?;
        // As `play_counted` chooses: a copy named that can't be reached
        // leaves the choice to the server, and limits that allow no
        // conversion keep to the copies played as they are.
        if request.copy.is_some_and(|copy| !work.copies.iter().any(|c| c.id == copy && c.reachable())) {
            request.copy = None;
        }
        let asking = self.asking(who, &request).await;
        // The profile's audio and subtitle settings, read at once.
        let settings = self.inner.catalog.tracks_wanted(who.profile).await;
        let wanted = self.subtitles_wanted(who, &request, settings.subtitles).await;
        let wanted = Subtitled { replaced: self.replaced_subtitles(who, &request, &wanted), wanted };
        let can_convert = request.limits.conversion && self.settings().convert_video;
        // Read even with a track asked for: a copy without it goes by them.
        let audio_languages = settings.audio.languages(work.original_language.as_deref());
        let candidates =
            candidates(&work, &request, &profile, self.converter(), can_convert, &asking, &wanted, &audio_languages)?;
        // The copy that would play: the first, as `play_counted` tries them.
        let Some(candidate) =
            candidates.iter().find(|c| request.limits.conversion || c.decision.method == Method::Direct)
        else {
            return Ok(false);
        };
        let copy = candidate.copy;
        let lengths: Option<Vec<i64>> = std::iter::once(candidate.media.as_ref())
            .chain(candidate.others.iter().map(|p| p.media.as_ref()))
            .map(|media| media.and_then(|m| m.duration_ms).filter(|d| *d > 0))
            .collect();
        let duration = copy.duration.or_else(|| lengths.as_ref().map(|l| l.iter().sum())).filter(|d| *d > 0);
        let start = self.start_at(who, &work, copy, duration, request.start_ms).await?;
        // The part it starts in, and where in it.
        let (index, offset) = match &lengths {
            _ if copy.parts.len() == 1 => (0, start),
            Some(lengths) => parts::at(&parts::starts(lengths), start),
            None => (0, 0),
        };
        let Some(part) = copy.parts.get(index) else { return Ok(false) };
        // A file on the transcoder's disks only: an address is read as it
        // plays.
        let located = crate::transcoder::locate(&self.inner.connections, part.connection, &part.root, &part.path).await;
        let Ok(Locator::Path(path)) = located else { return Ok(false) };
        let Ok(path) = path.into_os_string().into_string() else { return Ok(false) };
        // Within ten seconds is the same place: a read covers more.
        let what = format!("{}@{}", path, offset / 10_000);
        let key = (who.profile, what);
        {
            let now = self.now();
            let mut state = self.state();
            if state.read_ahead.get(&key).is_some_and(|at| now.saturating_sub(*at) < READ_AHEAD_AGAIN) {
                return Ok(false);
            }
            // A few at a time: each holds a request to the transcoder, which
            // reads one file at a time on each drive, two in all. Refused as
            // too many, it may be asked again at once.
            if state.reading_ahead >= READING_AHEAD_AT_MOST {
                return Err(PlayError::TooMany);
            }
            if state.read_ahead.len() >= READS_AHEAD_KEPT {
                state.read_ahead.retain(|_, at| now.saturating_sub(*at) < READ_AHEAD_AGAIN);
                if state.read_ahead.len() >= READS_AHEAD_KEPT {
                    return Err(PlayError::TooMany);
                }
            }
            state.read_ahead.insert(key.clone(), now);
            state.reading_ahead += 1;
        }
        // Its video copied: cut at the file's keyframes, which a file without
        // an index of its own has read in the background meanwhile.
        let copied = candidate
            .decision
            .stream
            .as_ref()
            .and_then(|s| s.video.as_ref())
            .is_some_and(|v| v.mode == VideoMode::Copy);
        let this = self.clone();
        tokio::spawn(async move {
            let put_off = match transcoder.prefetch(&path, offset).await {
                Ok(read) => {
                    tracing::debug!(
                        "read ahead at {offset} ms: {} bytes in {} ms{}",
                        read.bytes,
                        read.elapsed_ms,
                        read.skipped.as_ref().map(|why| format!(" (skipped: {why})")).unwrap_or_default()
                    );
                    read.skipped.is_some() || read.stopped
                }
                Err(err) => {
                    tracing::debug!("the transcoder can't read ahead now: {err}");
                    true
                }
            };
            if copied && let Err(err) = transcoder.keyframes(&path).await {
                tracing::debug!("the transcoder can't index keyframes: {err}");
            }
            let mut state = this.state();
            state.reading_ahead = state.reading_ahead.saturating_sub(1);
            // Put off or cut short (a playback was starting, the
            // transcoder unreachable): it may be asked again.
            if put_off {
                state.read_ahead.remove(&key);
            }
        });
        Ok(true)
    }

    /// [`Playback::play`], counted; `fell_back` when a copy it named was
    /// refused already, and the server chooses. It waits for changes to
    /// limits being made as `waits` lets it.
    async fn play_counted(
        &self,
        who: Who,
        mut request: PlayRequest,
        fell_back: bool,
        waits: &LimitsWait,
    ) -> Result<Played, PlayError> {
        let profile = request.profile.clone().bounded();
        let mut work =
            self.inner.catalog.work_to_play(&request.limits.access, request.work).await?.ok_or(PlayError::NotFound)?;
        // The request's limits were read before it; read again now, the
        // copies both reach are the ones it may play, so a change made
        // meanwhile refuses it before the device's session is ended.
        if let Some(now) = self.limits_now(who.profile).await.map_err(LimitsUnread::refused)? {
            let reached = self.inner.catalog.work_to_play(&now, request.work).await?.ok_or(PlayError::NotFound)?;
            let had = !work.copies.is_empty();
            work.copies.retain(|c| reached.copies.iter().any(|r| r.id == c.id));
            // A work with no copy at all answers as it would without
            // limits.
            if had && work.copies.is_empty() {
                return Err(PlayError::NotFound);
            }
        }
        // A copy asked for that's offline, or that the profile doesn't
        // reach (or that isn't one), leaves the copy to the server, which
        // says so: Play plays what it can. One out of reach answers as one
        // that isn't there, so nothing tells it apart. Only a file played
        // as it is keeps to the copy named, as an app fetches that copy's
        // file by its address: one that isn't there is `NotFound`, and one
        // offline can't play now.
        let mut fell_back = fell_back;
        if let Some(copy) = request.copy {
            let named = work.copies.iter().find(|c| c.id == copy);
            if request.direct_only {
                if named.is_none() {
                    return Err(PlayError::NotFound);
                }
            } else if !named.is_some_and(CopyToPlay::reachable) {
                request.copy = None;
                fell_back = true;
            }
        }
        let converter = self.converter();
        let asking = self.asking(who, &request).await;
        // The profile's audio and subtitle settings, read at once.
        let settings = self.inner.catalog.tracks_wanted(who.profile).await;
        let wanted = self.subtitles_wanted(who, &request, settings.subtitles).await;
        let wanted = Subtitled { replaced: self.replaced_subtitles(who, &request, &wanted), wanted };
        // Qualities below a copy convert its video; a profile whose limits
        // allow no conversion is offered none, so a quality the device
        // keeps doesn't take the Original from it.
        let can_convert =
            request.limits.conversion && self.inner.transcoders.current().is_some() && self.settings().convert_video;
        // Read even with a track asked for: a copy without it goes by them.
        let audio_languages = settings.audio.languages(work.original_language.as_deref());
        let mut candidates =
            candidates(&work, &request, &profile, converter, can_convert, &asking, &wanted, &audio_languages)?;
        if request.direct_only {
            let (direct, streamed): (Vec<_>, Vec<_>) =
                candidates.into_iter().partition(|c| c.decision.method == Method::Direct);
            if direct.is_empty() {
                let mut why: Vec<Reason> = Vec::new();
                for reason in streamed.iter().flat_map(|c| &c.decision.reasons) {
                    if !why.contains(reason) {
                        why.push(*reason);
                    }
                }
                return Err(PlayError::NotPlayable(why));
            }
            candidates = direct;
        }
        if !request.limits.conversion {
            let (direct, _): (Vec<_>, Vec<_>) =
                candidates.into_iter().partition(|c| c.decision.method == Method::Direct);
            if direct.is_empty() {
                return Err(PlayError::LimitReached { limit: Limit::NoConversion, sessions: Vec::new() });
            }
            candidates = direct;
        }
        self.check_streams(who, request.replaces, request.limits.streams)?;
        let from = match request.queued.from {
            Some(from) => self.source_title(who.profile, &request.limits.access, from).await,
            None => None,
        };
        let mut why = Unplayable::SourceUnreadable;
        let mut no_stream = None;
        // Once the limits read again refuse a copy: the copies they reach,
        // the only ones tried after it, and those started.
        let mut reached: Option<Vec<Uuid>> = None;
        let mut tried: Vec<Uuid> = Vec::new();
        // Once the transcoder can't start a stream, no other copy's stream
        // is asked of it: each may wait a minute. Copies played as they
        // are still are.
        let mut transcoder_failed = false;
        for candidate in candidates {
            if candidate.decision.method.is_stream() && transcoder_failed {
                continue;
            }
            if reached.as_ref().is_some_and(|r| !r.contains(&candidate.copy.id)) {
                continue;
            }
            // Considered, whether or not it starts.
            tried.push(candidate.copy.id);
            if candidate.decision.method.is_stream()
                && let Err(err) = self.check_conversions(who, request.replaces, candidate.decision.method)
            {
                keep_first_limit(&mut no_stream, err);
                continue;
            }
            match self.start(who, &work, &candidate, request.start_ms).await {
                Ok((mut started, adaptive, output)) => {
                    let (quality, mut reasons) = self.quality_of(&mut started, &candidate, &asking, &profile, adaptive);
                    if candidate.decision.subtitles.is_some() && started.subtitles.is_none() {
                        reasons.push(Reason::SubtitlesLeftOut);
                    }
                    if fell_back {
                        reasons.insert(0, Reason::CopyUnreachable);
                    }
                    started.network = request.address.and_then(|address| {
                        self.state().networks.as_ref().map(|n| n.id(who.profile, who.device, address))
                    });
                    let mut played = match self
                        .register_within_limits(who, &request, work.id, started, &from, waits)
                        .await
                    {
                        Ok(played) => played,
                        // Another copy the limits reach may still play.
                        Err(NotWithin::Refused(others)) if !others.is_empty() => {
                            tracing::debug!(copy = %candidate.copy.id, "a copy the limits no longer reach didn't start");
                            // A copy named was the only one asked: the
                            // server chooses among those they reach, as it
                            // does for one out of reach from the start.
                            if request.copy.is_some() && !request.direct_only {
                                let mut again = request.clone();
                                again.copy = None;
                                return Box::pin(self.play_counted(who, again, true, waits)).await;
                            }
                            reached = Some(others);
                            continue;
                        }
                        Err(NotWithin::Refused(_)) => return Err(PlayError::NotFound),
                        Err(NotWithin::Fail(err)) => return Err(err),
                    };
                    self.asked(who, &asking).await;
                    self.subtitles_asked(who, &work, &request, &candidate).await;
                    played.audio = candidate.decision.audio;
                    played.reasons = reasons;
                    played.quality = quality;
                    played.adaptive = adaptive;
                    played.output = output;
                    played.subtitle_tracks = candidate
                        .media
                        .as_ref()
                        .map(|m| subtitles::tracks(m).map(SubtitleTrack::of).collect())
                        .unwrap_or_default();
                    self.shown(who, &request, &played, candidate.original_kbps);
                    return Ok(played);
                }
                Err(NotStarted::NextCopy(reason)) => {
                    tracing::debug!(copy = %candidate.copy.id, "a copy didn't start: {reason}");
                    why = reason;
                }
                Err(NotStarted::NoStream(err)) => {
                    transcoder_failed = true;
                    keep_first_limit(&mut no_stream, err);
                }
                Err(NotStarted::Fail(err)) => return Err(err),
            }
        }
        // A copy refused, and none of those the limits reach tried nor
        // held back by a limit: the work, as they read it now, has no copy
        // to play.
        if no_stream.is_none() && reached.is_some_and(|r| !tried.iter().any(|c| r.contains(c))) {
            return Err(PlayError::NotFound);
        }
        Err(no_stream.unwrap_or(PlayError::Unavailable(why)))
    }

    /// Holds the started session once the profile's limits, read again
    /// now, still let it play: they may have changed since the request's
    /// were read (accounts.md#limits). They're read before the session
    /// replaces the device's, so a play they refuse ends nothing. A change
    /// that may touch it ([`Playback::limits_changing`]), being made as
    /// they're read or made after and before the session is held, has them
    /// read again, once one being made is made (waiting at most
    /// [`LIMITS_WAIT`]); one made after finds the session running and ends
    /// it, as limits changed do. So no play slips through a change. A copy
    /// they no longer reach is refused, with the copies they do, which are
    /// tried instead; with none, it answers as a work that isn't there.
    /// Limits that keep changing as it starts ([`LIMITS_READ_AT_MOST`]
    /// times) are read once more, and the session held as it is and
    /// checked again once it runs: only a change in that last moment then
    /// ends the device's session for a play refused.
    async fn register_within_limits(
        &self,
        who: Who,
        request: &PlayRequest,
        work: Uuid,
        mut session: Session,
        from: &Option<(crate::queue::SourceRef, String)>,
        waits: &LimitsWait,
    ) -> Result<Played, NotWithin> {
        // Until it's held, its jobs end if it's dropped.
        let mut unheld = Unheld::of(&session);
        // The work's libraries, which ratings written there may touch;
        // `None`, any library's may.
        let mut libraries = self.libraries_of(work).await;
        let mut read = 0;
        loop {
            self.limits_settle(who.profile, libraries.as_deref(), waits).await;
            let seen = self.state().limits_changes.mark();
            // Read again after the mark: a change since that adds the work
            // to a library is then either seen here or told after it.
            libraries = self.libraries_of(work).await;
            // Unreadable, they refuse it; dropped, `unheld` ends its jobs.
            let access = self.limits_now(who.profile).await.map_err(LimitsUnread::refused)?;
            // As the copy's work now: the work asked for may have been
            // merged into another meanwhile. A catalog that can't be read
            // leaves it to play, as for sessions already running.
            if let Some(access) = access {
                match self.reaches_else(&access, work, session.copy).await {
                    Ok(None) => {}
                    Ok(Some(others)) => return Err(NotWithin::Refused(others)),
                    Err(err) => {
                        tracing::warn!(%work, "a session can't be checked against its limits: {err}");
                    }
                }
            }
            // Limits that keep changing as it starts: the last time, it's
            // held as it is, then checked once it runs.
            let last = read == LIMITS_READ_AT_MOST;
            let mark = (!last).then_some(Mark { at: seen, libraries: libraries.as_deref() });
            match self.register(who, request, session, from.clone(), mark, &mut unheld).await {
                Ok(played) => {
                    if last {
                        self.still_allowed(who, work, &played).await?;
                    }
                    return Ok(played);
                }
                // Its jobs were ended.
                Err(NotHeld::Refused(err)) => return Err(err.into()),
                Err(NotHeld::LimitsChanged(again)) => session = *again,
            }
            read += 1;
        }
    }

    /// The libraries `work` is in, with its season's and show's, for which
    /// changes to ratings and labels touch its play; `None` where they
    /// can't be read.
    async fn libraries_of(&self, work: Uuid) -> Option<Vec<Uuid>> {
        match self.inner.catalog.libraries_seen_by(work).await {
            Ok(libraries) if !libraries.is_empty() => Some(libraries),
            Ok(_) => None,
            Err(err) => {
                tracing::debug!(%work, "a work's libraries can't be read: {err}");
                None
            }
        }
    }

    /// Waits, as `waits` lets it ([`LIMITS_WAIT`] in all for a play), for
    /// the changes being made that may touch `profile`'s play of a work in
    /// `libraries` to be made, so its limits are read as they'll be.
    async fn limits_settle(&self, profile: Uuid, libraries: Option<&[Uuid]>, waits: &LimitsWait) {
        if !self.state().limits_changes.changing(profile, libraries) {
            return;
        }
        let until = waits.until();
        let settled = async {
            loop {
                let settled = self.inner.limits_settled.notified();
                if !self.state().limits_changes.changing(profile, libraries) {
                    return;
                }
                settled.await;
            }
        };
        // Not made in time: read as they are, then held and checked again.
        let _ = tokio::time::timeout_at(until, settled).await;
    }

    /// Whether the session just started still plays within the profile's
    /// limits as they are now; one that no longer may is ended. For limits
    /// that kept changing as it started ([`Self::register_within_limits`]).
    async fn still_allowed(&self, who: Who, work: Uuid, played: &Played) -> Result<(), PlayError> {
        let access = match self.limits_now(who.profile).await {
            Ok(Some(access)) => access,
            Ok(None) => return Ok(()),
            Err(unread) => {
                self.discard(who.profile, played.session).await;
                return Err(unread.refused());
            }
        };
        match self.reaches(&access, work, played.copy).await {
            Ok(false) => {
                self.discard(who.profile, played.session).await;
                Err(PlayError::NotFound)
            }
            Ok(true) => Ok(()),
            Err(err) => {
                tracing::warn!(session = %played.session, %work, "a session can't be checked against its limits: {err}");
                Ok(())
            }
        }
    }

    /// The profile's access as its limits are now, where the limits are
    /// read again ([`Playback::set_limits`]) and hold it to anything; an
    /// error when they can't be read, which refuses the play.
    async fn limits_now(&self, profile: Uuid) -> Result<Option<catalog::Access>, LimitsUnread> {
        let Some(limits) = self.inner.limits.get() else { return Ok(None) };
        match limits.access(profile).await {
            Ok(access) if access.is_everything() => Ok(None),
            Ok(access) => Ok(Some(access)),
            Err(err) => {
                tracing::warn!(%profile, "a profile's limits can't be read to play: {err}");
                Err(LimitsUnread(err))
            }
        }
    }

    /// The quality a request plays at: the one asked for (kept as the
    /// device's choice when the person chose it), else the device's
    /// choice, else Automatic; in Automatic, the title's carried on from the
    /// session it replaces, or else where the network's memory puts it.
    async fn asking(&self, who: Who, request: &PlayRequest) -> Asking {
        let chosen = match request.quality {
            Some(quality) => quality,
            None => match choices::chosen(&self.inner.db, who.profile, who.device).await {
                Ok(chosen) => chosen.unwrap_or(Quality::Auto),
                Err(err) => {
                    tracing::warn!("the quality chosen can't be read: {err}");
                    Quality::Auto
                }
            },
        };
        let save = request.choose_quality && request.quality.is_some();
        if chosen != Quality::Auto {
            return Asking { chosen, save, carried: None, remembered: None, forget: None };
        }
        let now = self.now();
        // At home, Automatic starts at the Original: a step down there is
        // the server or the device falling behind more than the network.
        // Told before the state is locked, as the server's networks may be
        // read again.
        let home = self.at_home(request.client.path_home, request.address) == Some(true);
        let state = self.state();
        let replaced = request.replaces.and_then(|id| state.sessions.get(&id)).filter(|s| s.profile == who.profile);
        // A session kept while another gets ready gave its Automatic to
        // that one.
        let carrying = replaced
            .and_then(|s| s.kept.and_then(|(by, _)| state.sessions.get(&by)).filter(|by| by.ended.is_none()))
            .or(replaced);
        let carried =
            carrying.filter(|s| s.work == request.work && s.chosen == Quality::Auto).and_then(|s| s.auto.clone());
        // Automatic picked over another quality starts afresh, and forgets
        // what the network carried (playback.md#automatic).
        let picked = carrying.is_some_and(|s| s.chosen != Quality::Auto);
        let network = request.address.and_then(|address| {
            let networks = state.networks.as_ref()?;
            Some(networks.id(who.profile, who.device, address))
        });
        let (remembered, forget) = match (&carried, network, state.networks.as_ref()) {
            (None, Some(id), Some(_)) if picked => (None, Some(id)),
            (None, Some(_), Some(_)) if home => (None, None),
            (None, Some(id), Some(networks)) => (networks.get(now, id), None),
            _ => (None, None),
        };
        Asking { chosen, save, carried, remembered, forget }
    }

    /// The subtitles a request wants: those asked for, else the profile's
    /// choice for the show or movie, else its `setting`.
    async fn subtitles_wanted(&self, who: Who, request: &PlayRequest, setting: Option<SubtitlesWanted>) -> Wanted {
        match request.subtitles {
            SubtitlesAsked::Off => Wanted::Off,
            SubtitlesAsked::Track(index) => Wanted::Track(index),
            SubtitlesAsked::Unasked => subtitles::wanted(&self.inner.catalog, who.profile, request.work, setting).await,
        }
    }

    /// What the session a request replaces had on its copy, when the
    /// request names no subtitles and the profile hasn't chosen Off: the
    /// subtitles it was asked for by name, else the track it showed for
    /// the profile's choice. On that copy they show again, rather than
    /// another track as like the choice (two untitled English SubRip
    /// tracks); another copy gets the one most like the choice. A track
    /// the setting or the file's flags found is found again, over the
    /// audio now asked for. A session kept while another of the work
    /// gets ready gave its place to that one, whose track it is (the person
    /// may just have picked it).
    fn replaced_subtitles(&self, who: Who, request: &PlayRequest, wanted: &Wanted) -> Option<Replaced> {
        if matches!(wanted, Wanted::Off | Wanted::Track(_)) {
            return None;
        }
        let state = self.state();
        let ours = |s: &&Session| s.profile == who.profile && s.work == request.work;
        let replaced = state.sessions.get(&request.replaces?).filter(ours)?;
        let replaced = replaced
            .kept
            .and_then(|(by, _)| state.sessions.get(&by))
            .filter(|by| by.ended.is_none() && ours(by))
            .unwrap_or(replaced);
        let (had, liked) = match (replaced.subtitles_asked, wanted) {
            (Some(Some(track)), _) => (Wanted::Track(track), None),
            (Some(None), _) => (Wanted::Off, None),
            // Its track was found for the choice still made.
            (None, Wanted::Like(like)) if replaced.subtitles_for.as_ref() == Some(like) => {
                (Wanted::Track(replaced.subtitles.as_ref()?.track), Some(like.clone()))
            }
            (None, _) => return None,
        };
        Some(Replaced { copy: replaced.copy, had, asked: replaced.subtitles_asked, liked })
    }

    /// Once its session starts: subtitles the person asked for are kept as
    /// the profile's choice for the show or movie, by what the track is
    /// like. A track the copy hasn't keeps nothing.
    /// A track's index is its copy's: one asked for without naming the
    /// copy may be another track in the copy that played, and isn't kept.
    async fn subtitles_asked(&self, who: Who, work: &WorkToPlay, request: &PlayRequest, candidate: &Candidate<'_>) {
        if !request.choose_subtitles {
            return;
        }
        if matches!(request.subtitles, SubtitlesAsked::Track(_)) && request.copy.is_none() {
            return;
        }
        let choice = match request.subtitles {
            SubtitlesAsked::Unasked => return,
            SubtitlesAsked::Off => SubtitleChoice::Off,
            SubtitlesAsked::Track(index) => {
                let Some(track) =
                    candidate.media.as_ref().and_then(|m| subtitles::tracks(m).find(|t| t.index == index))
                else {
                    return;
                };
                SubtitleChoice::Like(subtitles::like(track))
            }
        };
        if let Err(err) = self.inner.catalog.choose_subtitles(who.profile, work.id, &choice).await {
            tracing::warn!("the subtitles chosen can't be kept: {err}");
        }
    }

    /// Once its session starts: the quality asked for is kept as the
    /// device's choice, and the network's memory forgotten for Automatic
    /// picked anew.
    async fn asked(&self, who: Who, asking: &Asking) {
        if let Some(id) = asking.forget {
            let now = self.now();
            if let Some(networks) = self.state().networks.as_mut() {
                networks.set(now, id, None);
            }
        }
        if asking.save
            && let Err(err) = choices::choose(
                &self.inner.db,
                self.inner.context.clock().now(),
                who.profile,
                who.device,
                asking.chosen,
            )
            .await
        {
            tracing::warn!("a quality chosen can't be kept: {err}");
        }
    }

    /// The session's quality, and its Automatic begun at it: what it plays,
    /// what the copy offers, and the reasons with Automatic's.
    fn quality_of(
        &self,
        session: &mut Session,
        candidate: &Candidate<'_>,
        asking: &Asking,
        profile: &DeviceProfile,
        adaptive: bool,
    ) -> (PlayedQuality, Vec<Reason>) {
        let decision = &candidate.decision;
        let playing = candidate.quality;
        let server_choice = candidate.original_at;
        let mut reasons = decision.reasons.clone();
        session.chosen = asking.chosen;
        if asking.chosen == Quality::Auto {
            let mut auto = asking
                .carried
                .clone()
                .unwrap_or_else(|| Automatic::new(self.now(), playing, playing.and(asking.remembered.map(|r| r.1))));
            auto.began(
                playing,
                &candidate.offered,
                candidate.original_kbps,
                server_choice.is_some(),
                adaptive,
                profile.seamless_switch,
            );
            if playing.is_some() {
                // A reason of Automatic's rather than the choice's.
                reasons.retain(|r| *r != Reason::Quality);
                reasons.push(match auto.lowered() {
                    _ if auto.from_memory() => Reason::StartedNetwork,
                    Some(Lowered::Device) => Reason::LoweredDevice,
                    _ => Reason::LoweredNetwork,
                });
            }
            session.auto = Some(auto);
        }
        let quality =
            PlayedQuality { chosen: asking.chosen, playing, offered: candidate.offered.clone(), server_choice };
        (quality, reasons)
    }

    /// Counts a play request from `profile`: ten a second at most.
    fn count_play(&self, profile: Uuid) -> Result<(), PlayError> {
        let now = self.now();
        let mut state = self.state();
        if state.plays.len() >= PROFILES_AT_MOST && !state.plays.contains_key(&profile) {
            state.plays.retain(|_, times| times.back().is_some_and(|t| now.saturating_sub(*t) < REPORT_EVERY));
            if state.plays.len() >= PROFILES_AT_MOST {
                return Err(PlayError::TooMany);
            }
        }
        let times = state.plays.entry(profile).or_default();
        while times.front().is_some_and(|t| now.saturating_sub(*t) >= Duration::from_secs(1)) {
            times.pop_front();
        }
        if times.len() >= PLAYS_A_SECOND {
            return Err(PlayError::TooMany);
        }
        times.push_back(now);
        Ok(())
    }

    /// What the transcoder now running can do, for the decision.
    fn converter(&self) -> Converter {
        self.inner.transcoders.current().map_or_else(Converter::default, |t| {
            let caps = &t.info().capabilities;
            let hevc = || caps.encoders.iter().filter(|e| e.hardware && e.codec == transcoder_api::VideoCodec::Hevc);
            Converter {
                hevc_hardware: hevc().next().is_some(),
                fmp4_segments: true,
                hdr_hevc: caps.hdr_transcode && hevc().any(|e| e.main10),
                burn_pictures: caps.subtitle_burn_image && self.settings().picture_subtitles == PictureSubtitles::Burn,
                burn_text: caps.subtitle_burn_text,
                text_subtitles: true,
            }
        })
    }

    fn check_streams(&self, who: Who, replaces: Option<Uuid>, streams: usize) -> Result<(), PlayError> {
        let other = self.other_streams(who);
        streams_limit(&self.state(), who, replaces, streams, &other)
    }

    /// The server's conversions; none to check without a transcoder, which
    /// starting the stream then says.
    fn check_conversions(&self, who: Who, replaces: Option<Uuid>, method: Method) -> Result<(), PlayError> {
        if method.converts_video() && !self.settings().convert_video {
            return Err(PlayError::LimitReached { limit: Limit::NoVideoConversion, sessions: Vec::new() });
        }
        match self.conversion_limits() {
            Some(limits) => conversions_limit(&self.state(), who, replaces, method, limits),
            None => Ok(()),
        }
    }

    /// The server's conversions, `(streams, video conversions)`: what an
    /// administrator set, else the [defaults](Self::default_limits), within
    /// the transcoder's own limit.
    pub fn conversion_limits(&self) -> Option<(usize, usize)> {
        self.conversion_limits_with(self.settings())
    }

    /// The conversions `settings` would give, as [`Self::conversion_limits`].
    pub fn conversion_limits_with(&self, settings: Settings) -> Option<(usize, usize)> {
        let transcoder = self.inner.transcoders.current()?;
        let (streams, videos) = self.default_limits()?;
        let set = |n: Option<u32>, default: usize| n.map_or(default, |n| usize::try_from(n).unwrap_or(usize::MAX));
        let jobs = usize::try_from(transcoder.info().limits.max_jobs).unwrap_or(usize::MAX).max(1);
        Some((set(settings.streams, streams).min(jobs), set(settings.video_conversions, videos).min(jobs)))
    }

    /// The conversions' defaults (playback.md#the-transcoder),
    /// `(streams, video conversions)`: with a hardware video encoder 4
    /// video conversions, else 1 for every 4 cores, at least 1; all streams
    /// twice that, within the transcoder's own limit. The cores are this
    /// computer's: the managed transcoder runs beside the server. `None`
    /// without a transcoder.
    pub fn default_limits(&self) -> Option<(usize, usize)> {
        let transcoder = self.inner.transcoders.current()?;
        let info = transcoder.info();
        let videos = if info.capabilities.encoders.iter().any(|e| e.hardware) {
            4
        } else {
            std::thread::available_parallelism().map_or(1, |n| (n.get() / 4).max(1))
        };
        let jobs = usize::try_from(info.limits.max_jobs).unwrap_or(usize::MAX).max(1);
        Some(((videos * 2).min(jobs), videos.min(jobs)))
    }

    /// The transcoder running now, if one is.
    pub fn transcoder(&self) -> Option<Transcoder> {
        self.inner.transcoders.current()
    }

    /// The server's playback settings.
    pub fn settings(&self) -> Settings {
        *self.inner.settings.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the settings as saved: at start, before anything plays.
    pub async fn load_settings(&self) -> Result<Settings, SettingsError> {
        let settings = Settings::read(&self.inner.db).await?;
        *self.inner.settings.lock().unwrap_or_else(PoisonError::into_inner) = settings;
        Ok(settings)
    }

    /// Saves new settings, which the next play follows; sessions already
    /// playing go on as they are.
    pub async fn set_settings(&self, settings: Settings) -> Result<(), SettingsError> {
        self.change_settings(|now| *now = settings).await.map(|_| ())
    }

    /// Changes the settings as they are now and saves them, one change at
    /// a time; the answer is the settings saved.
    pub async fn change_settings(&self, change: impl FnOnce(&mut Settings)) -> Result<Settings, SettingsError> {
        let _one = self.inner.changing.lock().await;
        let mut settings = self.settings();
        change(&mut settings);
        settings.write(&self.inner.db).await?;
        *self.inner.settings.lock().unwrap_or_else(PoisonError::into_inner) = settings;
        Ok(settings)
    }

    /// Starts a copy: opens its files for a direct play, or makes its
    /// transcoder jobs, one per part.
    async fn start(
        &self,
        who: Who,
        work: &WorkToPlay,
        candidate: &Candidate<'_>,
        start_ms: Option<i64>,
    ) -> Result<(Session, bool, Option<StreamOut>), NotStarted> {
        let copy = candidate.copy;
        if copy.parts.is_empty() {
            return Err(NotStarted::NextCopy(Unplayable::NoFile));
        }
        let decision = &candidate.decision;
        // Each part's own decision and probe: the first part's are the copy's.
        let plans: Vec<(Option<&MediaInfo>, &Decision)> = std::iter::once((candidate.media.as_ref(), decision))
            .chain(candidate.others.iter().map(|p| (p.media.as_ref(), &p.decision)))
            .collect();
        let mut opened = Vec::with_capacity(copy.parts.len());
        for part in &copy.parts {
            let Some(open) = self.inner.connections.get(part.connection) else {
                return Err(NotStarted::NextCopy(Unplayable::ConnectionClosed));
            };
            let Some(backend) = sources_api::source_of(open.as_ref()) else {
                return Err(NotStarted::NextCopy(Unplayable::NotASource));
            };
            let (Ok(source), Ok(path)) = (backend.at(&part.root), SourcePath::new(&part.path)) else {
                return Err(NotStarted::NextCopy(Unplayable::LocationUnopenable));
            };
            opened.push((source, path));
        }
        // Each part's length as probed; the copy's is theirs together.
        let probed: Option<Vec<i64>> =
            plans.iter().map(|(media, _)| media.and_then(|m| m.duration_ms).filter(|d| *d > 0)).collect();
        let duration = copy.duration.or_else(|| probed.as_ref().map(|lengths| lengths.iter().sum())).filter(|d| *d > 0);
        let start = self.start_at(who, work, copy, duration, start_ms).await.map_err(NotStarted::Fail)?;
        let beside = decision.subtitles.is_some_and(|s| s.delivery == Delivery::Beside);
        // The copy's text tracks, any of which is sent beside the stream
        // when asked.
        let first = plans.first().and_then(|(media, _)| *media);
        // Without a transcoder to read them out, none: a session started
        // while it restarts offers no other tracks, even once it's back.
        let texts: Vec<&MediaStream> = first
            .filter(|_| self.inner.transcoders.current().is_some())
            .map(|m| subtitles::tracks(m).filter(|t| subtitles::is_text(t)).collect())
            .unwrap_or_default();
        // Where the transcoder reads each file: for its stream, or the
        // subtitles beside one; and the subtitle file beside it that shows,
        // to read it out or draw it in.
        let mut parts = Vec::with_capacity(copy.parts.len());
        let mut sidecars = Vec::with_capacity(copy.parts.len());
        for (index, ((part, (source, path)), (media, plan))) in copy.parts.iter().zip(&opened).zip(&plans).enumerate() {
            // Each text track's own in this part: the first part's are
            // its own, another's those like them.
            let owns: Vec<(i64, i64)> = texts
                .iter()
                .filter_map(|track| {
                    let own = if index == 0 {
                        track.index
                    } else {
                        let (first, media) = (first?, (*media)?);
                        let wanted = parts::subtitles_of_part(first, Some(track.index), media);
                        let own = subtitles::chosen(media, &wanted, None)?.track;
                        if !subtitles::is_text(own) {
                            return None;
                        }
                        own.index
                    };
                    Some((track.index, own))
                })
                .collect();
            let input = if decision.stream.is_some() || beside {
                match source.locate(path, Reader::Transcoder).await {
                    Ok(locator) => for_transcoder(locator),
                    Err(SourceError::NotFound | SourceError::Offline(_)) => {
                        return Err(NotStarted::NextCopy(Unplayable::FileMissing));
                    }
                    Err(err) => {
                        tracing::warn!(copy = %copy.id, "a copy can't be located for the transcoder: {err}");
                        None
                    }
                }
            } else if owns.iter().any(|(_, own)| *own < sidecars::FIRST_INDEX) {
                // Only for tracks that may never be asked for: the play
                // goes on without them.
                source.locate(path, Reader::Transcoder).await.ok().and_then(for_transcoder)
            } else {
                None
            };
            let track = plan.subtitles.map(|s| s.track);
            let sidecar = track.and_then(|t| sidecars::path_of(&part.subtitles, t));
            let subtitle_file = match sidecar {
                Some(sidecar) => subtitle_file_for_transcoder(source.as_ref(), sidecar, copy.id).await,
                None => None,
            };
            // A stream made for a subtitle file beside it that can't be
            // read: the copy plays without it as it is, tried after.
            if beside && sidecar.is_some() && subtitle_file.is_none() && candidate.unburned_follows {
                return Err(NotStarted::NextCopy(Unplayable::SubtitlesUnreadable));
            }
            // The subtitle files beside it located at once, not one by one.
            let files = futures_util::future::join_all(owns.iter().map(|(_, own)| {
                let (own, shown_file) = (*own, subtitle_file.clone());
                let source = source.as_ref();
                async move {
                    match sidecars::path_of(&part.subtitles, own) {
                        Some(_) if Some(own) == track => shown_file,
                        Some(sidecar) => subtitle_file_for_transcoder(source, sidecar, copy.id).await,
                        None => None,
                    }
                }
            }))
            .await;
            let part_texts: Vec<PartText> = owns
                .into_iter()
                .zip(files)
                .filter(|((_, own), file)| if *own >= sidecars::FIRST_INDEX { file.is_some() } else { input.is_some() })
                .map(|((copy_track, own), file)| PartText { track: copy_track, own, file })
                .collect();
            sidecars.push(sidecar.is_some());
            parts.push(SessionPart {
                file: Some(part.file),
                start: 0,
                length: None,
                input,
                subtitle_file,
                subtitle_track: track,
                texts: part_texts,
                output: None,
                source: media.map(|m| crate::live::Source::of(m, plan.audio)),
            });
        }
        let several = copy.parts.len() > 1;
        let (stream, lengths, adaptive, output) = match &decision.stream {
            None => {
                // Played as it is, every part's length is known: the
                // candidate is one only then.
                let mut files = Vec::with_capacity(opened.len());
                for (index, (source, path)) in opened.into_iter().enumerate() {
                    let size = match source.stat(&path).await {
                        Ok(Some(entry)) => entry.size,
                        Ok(None) | Err(SourceError::NotFound | SourceError::Offline(_)) => {
                            return Err(NotStarted::NextCopy(Unplayable::FileMissing));
                        }
                        Err(err) => {
                            tracing::warn!(copy = %copy.id, "a copy's file can't be read: {err}");
                            return Err(NotStarted::NextCopy(Unplayable::FileUnreadable));
                        }
                    };
                    let (extension, content_type) = file_type(copy.parts[index].container.as_deref());
                    let name =
                        if several { format!("part{}.{extension}", index + 1) } else { format!("file.{extension}") };
                    files.push(FilePart { source, path, size, content_type, name });
                }
                let lengths = match (&probed, several) {
                    (Some(lengths), true) => lengths.iter().map(|l| Some(*l)).collect(),
                    _ => vec![duration],
                };
                (Stream::Files(files), lengths, false, None)
            }
            Some(_) => {
                let Some(transcoder) = self.inner.transcoders.current() else {
                    return Err(NotStarted::NoStream(PlayError::Unavailable(Unplayable::TranscoderDown)));
                };
                // The part it starts in, where every part's length is
                // known: that part's job starts there, the others when the
                // player gets to them. Otherwise every part's waits.
                let starting = match &probed {
                    _ if !several => Some((0, start)),
                    Some(lengths) => Some(parts::at(&parts::starts(lengths), start)),
                    None => None,
                };
                // The part it starts in first: its stream comes before the
                // others, which wait, take anything of the transcoder's.
                let first = starting.map_or(0, |(at, _)| at);
                let order = std::iter::once(first).chain((0..parts.len()).filter(|i| *i != first));
                let mut made_parts: Vec<Option<(transcoder_api::JobCreated, JobRequest)>> = vec![None; parts.len()];
                for index in order {
                    let (media, plan) = plans[index];
                    let made = match &plan.stream {
                        Some(stream) => {
                            let from = starting.filter(|(at, _)| *at == index).map(|(_, offset)| offset);
                            let part = &parts[index];
                            self.create_job(&transcoder, work, candidate, part, sidecars[index], media, stream, from)
                                .await
                        }
                        None => Err(NotStarted::NextCopy(Unplayable::PartPlaysAsItIs)),
                    };
                    match made {
                        Ok(made) => made_parts[index] = Some(made),
                        Err(err) => {
                            for (created, _) in made_parts.iter().flatten() {
                                end_job(&transcoder, &created.id).await;
                            }
                            return Err(err);
                        }
                    }
                }
                let mut jobs: Vec<String> = Vec::with_capacity(parts.len());
                let mut remade: Vec<Option<(JobRequest, Made)>> = Vec::with_capacity(parts.len());
                let mut lengths = Vec::with_capacity(parts.len());
                let mut variants = u32::MAX;
                // Every part made, or it returned.
                if made_parts.iter().any(Option::is_none) {
                    for (created, _) in made_parts.iter().flatten() {
                        end_job(&transcoder, &created.id).await;
                    }
                    return Err(NotStarted::NoStream(PlayError::Unavailable(Unplayable::PartStreamFailed)));
                }
                let made_parts: Vec<_> = made_parts.into_iter().flatten().collect();
                // The part it starts in: what plays first.
                let mut output = None;
                for (index, (created, request)) in made_parts.into_iter().enumerate() {
                    let (media, _) = plans[index];
                    let out = StreamOut::of(&request, &created);
                    if index == first {
                        output = Some(out.clone());
                    }
                    parts[index].output = several.then_some(out);
                    remade.push(Remake::of(request, &created));
                    let probed_length = media.and_then(|m| m.duration_ms).filter(|d| *d > 0);
                    lengths.push(Some(created.duration_ms).filter(|d| *d > 0).or(probed_length));
                    variants = variants.min(created.variants);
                    jobs.push(created.id);
                }
                if !several {
                    lengths = vec![lengths[0].or(duration)];
                    // Not made again: one job is lost only with the
                    // transcoder (a restart), and the player plays again.
                    remade.clear();
                }
                let remake = Arc::new(Remake { parts: remade, ..Remake::default() });
                (Stream::Hls { transcoder, jobs, variants, remake }, lengths, variants > 0, output)
            }
        };
        let starts = parts::starts(&lengths.iter().map(|l| l.unwrap_or(0)).collect::<Vec<_>>());
        for ((part, at), length) in parts.iter_mut().zip(&starts).zip(&lengths) {
            part.start = *at;
            part.length = *length;
        }
        let duration =
            if several { lengths.iter().copied().sum::<Option<i64>>() } else { lengths[0] }.filter(|d| *d > 0);
        // Where a part starts is known only while every part before it has
        // a length.
        let known = parts::known(lengths.iter().copied()).min(starts.len());
        let timeline = match self.inner.catalog.timeline_of(copy.id, Some(&starts[..known])).await {
            Ok(timeline) => timeline,
            Err(err) => {
                tracing::warn!(copy = %copy.id, "a copy's markers can't be read: {err}");
                catalog::Timeline::default()
            }
        };
        let credits = timeline.credits_from(duration);
        let first = &parts[0];
        let now = self.now();
        let session = Session {
            id: self.inner.context.new_id(),
            key: self.new_key(),
            profile: who.profile,
            device: who.device,
            work: work.id,
            copy: copy.id,
            edition_key: copy.edition_key.clone(),
            title: work.title.clone(),
            entry_kind: if work.kind == "episode" {
                EntryKind::Episode
            } else if work.kind == "track" {
                EntryKind::Track
            } else {
                EntryKind::Film
            },
            queue_kind: QueueKind::of(&work.kind).unwrap_or(QueueKind::Video),
            extra: work.kind == "extra",
            duration,
            timeline,
            credits,
            method: decision.method,
            stream,
            position: start,
            state: PlayState::Buffering,
            dirty: false,
            watched: false,
            back: None,
            last_report: now,
            ended: None,
            chosen: Quality::Original,
            auto: None,
            change: None,
            network: None,
            kept: None,
            played: false,
            // Beside the stream only where the transcoder can read them.
            subtitles: decision.subtitles.filter(|s| match s.delivery {
                Delivery::Beside if sidecars[0] => first.subtitle_file.is_some(),
                Delivery::Beside => first.input.is_some(),
                Delivery::Burned if sidecars[0] => first.subtitle_file.is_some(),
                _ => true,
            }),
            subtitles_asked: candidate.asked,
            subtitles_for: candidate.liked.clone(),
            parts,
            cut: watch::channel(false).0,
            record: Record::new(self.inner.context.new_id(), self.wall_ms()),
            shown: Shown::default(),
            stopped: None,
            gave_way: false,
        };
        Ok((session, adaptive, output))
    }

    /// Makes a part's transcoder job: started at `from` (ms in the part),
    /// or, with none, when the player first asks for one of its segments.
    #[allow(clippy::too_many_arguments)]
    async fn create_job(
        &self,
        transcoder: &Transcoder,
        work: &WorkToPlay,
        candidate: &Candidate<'_>,
        part: &SessionPart,
        sidecar: bool,
        media: Option<&MediaInfo>,
        plan: &crate::decide::StreamPlan,
        from: Option<i64>,
    ) -> Result<(transcoder_api::JobCreated, JobRequest), NotStarted> {
        let copy = candidate.copy;
        let Some(input) = part.input.clone() else {
            return Err(NotStarted::NextCopy(Unplayable::TranscoderCantRead));
        };
        // A subtitle file drawn in is read from its own path. One that
        // can't be is left out: the copy plays without it as it is, where
        // that's tried after, else converted anyway.
        let subtitle = match (&plan.subtitle, sidecar) {
            (Some(_), true) => match &part.subtitle_file {
                Some(file) => {
                    Some(transcoder_api::SubtitleBurnRequest { stream_index: None, external_path: Some(file.clone()) })
                }
                None if candidate.unburned_follows => {
                    return Err(NotStarted::NextCopy(Unplayable::SubtitlesUnreadable));
                }
                None => None,
            },
            (subtitle, _) => subtitle.clone(),
        };
        let request = JobRequest {
            input,
            media: media.map(sidecars::without),
            label: Some(match work.year {
                Some(year) => format!("{} ({year})", work.title),
                None => work.title.clone(),
            }),
            video: plan.video.clone(),
            audio: plan.audio.clone(),
            segment_seconds: Some(SEGMENT_SECONDS),
            start_ms: from,
            deferred: from.is_none(),
            segment_format: plan.segments,
            variants: plan.variants.clone(),
            subtitle,
            ..JobRequest::default()
        };
        match transcoder.create_job(&request).await {
            // Made again, it starts when asked.
            Ok(created) => {
                if !created.learned.is_empty()
                    && let Some(file) = part.file
                    && let Some(was) = copy.parts.iter().find(|p| p.file == file).and_then(|p| p.probe.clone())
                {
                    tokio::spawn(keep_learned(self.inner.catalog.clone(), file, was, created.learned.clone()));
                }
                Ok((created, JobRequest { start_ms: None, deferred: true, ..request }))
            }
            // The transcoder can't read this file: another copy may.
            Err(err @ TranscoderError::Refused { status: 400 | 404 | 500, .. }) => {
                tracing::warn!(copy = %copy.id, "the transcoder can't make a copy's stream: {err}");
                Err(NotStarted::NextCopy(Unplayable::StreamFailed))
            }
            Err(err) => {
                tracing::warn!("the transcoder can't make a stream: {err}");
                Err(NotStarted::NoStream(PlayError::Unavailable(Unplayable::TranscoderBusy)))
            }
        }
    }

    /// Where the session starts: where asked, else the resume point in
    /// this copy's edition; never past the end.
    async fn start_at(
        &self,
        who: Who,
        work: &WorkToPlay,
        copy: &CopyToPlay,
        duration: Option<i64>,
        asked: Option<i64>,
    ) -> Result<i64, PlayError> {
        let start = match asked {
            Some(start) => start,
            None => self
                .inner
                .catalog
                .progress(who.profile, work.id, &copy.edition_key)
                .await?
                .map_or(0, |p| p.position_in(copy.id, duration)),
        };
        let start = start.max(0);
        Ok(match duration {
            Some(duration) if start >= duration => 0,
            _ => start,
        })
    }

    /// A new key for a keyed address: random, in hex.
    pub(crate) fn new_key(&self) -> String {
        let mut bytes = [0u8; KEY_BYTES];
        self.inner.context.random().fill(&mut bytes);
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Holds the started session, checking the limits again now that it's
    /// running: two requests at once may both have passed them.
    async fn register(
        &self,
        who: Who,
        request: &PlayRequest,
        mut session: Session,
        from: Option<(crate::queue::SourceRef, String)>,
        seen: Option<Mark<'_>>,
        unheld: &mut Unheld,
    ) -> Result<Played, NotHeld> {
        let replaces = request.replaces;
        let id = session.id;
        let conversions = self.conversion_limits();
        let played = Played {
            session: id,
            copy: session.copy,
            method: session.method,
            key: session.key.clone(),
            entry: match &session.stream {
                Stream::Files(files) => files.first().map(|f| f.name.clone()).unwrap_or_default(),
                Stream::Hls { .. } => "master.m3u8".to_owned(),
            },
            parts: session
                .parts
                .iter()
                .enumerate()
                .map(|(index, part)| PlayedPart {
                    file: match &session.stream {
                        Stream::Files(files) => files.get(index).map(|f| f.name.clone()),
                        Stream::Hls { .. } => None,
                    },
                    start_ms: part.start,
                    duration_ms: part.length,
                    output: part.output.clone(),
                    source: part.source.clone().filter(|_| session.parts.len() > 1),
                })
                .collect(),
            start_ms: session.position,
            duration_ms: session.duration,
            audio: None,
            reasons: Vec::new(),
            quality: PlayedQuality { chosen: session.chosen, playing: None, offered: Vec::new(), server_choice: None },
            adaptive: false,
            original_only: false,
            subtitles: session.subtitles.map(|s| PlayedSubtitles {
                track: s.track,
                delivery: s.delivery,
                theirs: s.theirs,
                file: (s.delivery == Delivery::Beside).then_some(SUBTITLES_FILE),
            }),
            subtitle_tracks: Vec::new(),
            beside: session.parts.first().map(|p| p.texts.iter().map(|t| t.track).collect()).unwrap_or_default(),
            output: None,
            queue_kept: None,
            previews: self.previews_of(&session.parts).await,
            markers: session.timeline.markers.clone(),
            chapters: session.timeline.chapters.clone(),
        };
        let mut played = played;
        let (hold, jobs) = match &session.stream {
            Stream::Files(_) => (self.inner.transcoders.current(), None),
            Stream::Hls { transcoder, jobs, .. } => (None, Some((transcoder.clone(), jobs.clone()))),
        };
        // Counted and started in one hold of the count Live TV shares, so a
        // channel starting meanwhile is counted here, or counts this.
        let counting = self.inner.counting.hold();
        let other = self.other_streams(who);
        let wall_ms = self.wall_ms();
        let ended: Result<Vec<Ended>, PlayError> = {
            let now = self.now();
            let mut state = self.state();
            // Limits changed since they were read, or are changing, in a
            // way that may touch it: nothing is done, so they're read again
            // before the device's session is ended.
            if seen.is_some_and(|seen| state.limits_changes.since(seen.at, who.profile, seen.libraries)) {
                drop(state);
                return Err(NotHeld::LimitsChanged(Box::new(session)));
            }
            // Checked again with the session running, in one look with
            // holding it: two requests at once may both have passed.
            let limits =
                streams_limit(&state, who, replaces, request.limits.streams, &other).and_then(|()| match conversions {
                    Some(conversions) if session.method.is_stream() => {
                        conversions_limit(&state, who, replaces, session.method, conversions)
                    }
                    _ => Ok(()),
                });
            match limits {
                Err(err) => Err(err),
                Ok(()) => {
                    // Taking up past 90 % a session this replaces (a retry,
                    // another track, played again from there) that is, or
                    // will be, marked watched: not watched twice.
                    if past_watched(session.position, session.duration, session.credits) {
                        let before = state.sessions.values().find(|s| {
                            (is_replaced(s, who, replaces) || Some(s.id) == request.carries)
                                && s.work == session.work
                                && (s.watched || past_watched(s.position, s.duration, s.credits))
                        });
                        (session.watched, session.back) = (before.is_some(), before.and_then(|s| s.back));
                    }
                    let replaced: Vec<Uuid> = state
                        .sessions
                        .values()
                        .filter(|s| s.ended.is_none() && is_replaced(s, who, replaces))
                        .map(|s| s.id)
                        .collect();
                    // The same work again on the device, or in the session
                    // it replaces or carries on: the same play, carried on.
                    // One already handed to a try that hasn't played yet and
                    // that this ends (the same title sent again twice) is
                    // carried on from all the same, rather than that try's
                    // older copy of it: that try writes nothing more.
                    let candidates: Vec<(&Session, Option<Uuid>)> = replaced
                        .iter()
                        .chain(request.carries.as_ref())
                        .filter_map(|old| state.sessions.get(old))
                        // The one it carries on may have ended just now to
                        // make room for it: carried on all the same.
                        .filter(|old| {
                            (old.ended.is_none() || (old.gave_way && Some(old.id) == request.carries))
                                && old.profile == who.profile
                                && old.work == session.work
                        })
                        .filter_map(|old| match old.record.handed {
                            false => Some((old, None)),
                            // One this ends, or a cast's try the one named
                            // was handed to, which a newer one supersedes.
                            true => holder(&state, old)
                                .filter(|holder| replaced.contains(holder) || Some(old.id) == request.carries)
                                .map(|holder| (old, Some(holder))),
                        })
                        .collect();
                    let carried = candidates
                        .iter()
                        .filter(|(old, _)| !candidates.iter().any(|(_, holder)| *holder == Some(old.id)))
                        .max_by_key(|(old, _)| {
                            (Some(old.id) == replaces || Some(old.id) == request.carries, old.played)
                        })
                        .map(|(old, holder)| (old.id, *holder));
                    if let Some((old, holder)) = carried {
                        if let Some(holder) = holder.and_then(|holder| state.sessions.get_mut(&holder)) {
                            holder.record.handed = true;
                        }
                        // A try that hasn't played lends it on from the one
                        // that still plays it, should this one fail too.
                        let lender = state.sessions.get(&old).and_then(|old| lender(&state, old));
                        if let Some(old) = state.sessions.get_mut(&old) {
                            let until = old.ended.unwrap_or(now);
                            session.record =
                                old.record.carried(old.id, old.state, until.saturating_sub(old.last_report));
                            if old.ended.is_some() {
                                // Ended to make room for this one: it wrote
                                // the play's end itself, and this one writes
                                // it only once it plays.
                                session.record.waits = true;
                                session.record.dirty = false;
                            } else {
                                old.record.handed = true;
                            }
                        }
                        session.record.from = lender.or(session.record.from);
                    }
                    // Its queue: the one moved to it, the one of the
                    // session it replaces, the device's own, or the one the
                    // device left for the profile (playback.md#the-queue).
                    // A queue moved to it picks a play up (a move to a cast).
                    let moved_here = request.queued.queue_from.is_some();
                    let from_sessions: Vec<Uuid> =
                        request.queued.queue_from.into_iter().chain(replaces).chain(replaced.iter().copied()).collect();
                    let takeover = Takeover {
                        session: id,
                        profile: who.profile,
                        device: who.device,
                        kind: session.queue_kind,
                        work: session.work,
                        entry_kind: session.entry_kind,
                        title: session.title.clone(),
                        duration_ms: session.duration,
                        access: request.limits.access.clone(),
                        entry: request.queued.entry,
                        from,
                        autoplayed: request.queued.autoplayed,
                        app: request.queued.app,
                        extra: session.extra,
                        at_ms: wall_ms,
                        anew: carried.is_none() && !moved_here && session.position < catalog::RESUME_AFTER_MS,
                        from_sessions,
                        waited_for: None,
                    };
                    let context = &self.inner.context;
                    if request.queued.once_plays {
                        state.queues.take_over_once_it_plays(takeover, now);
                    } else {
                        played.queue_kept = state.queues.take_over(takeover, now, || context.new_id());
                    }
                    let mut ended = Vec::new();
                    for old in replaced {
                        // The one it replaces, on this device, plays on while
                        // this gets ready, as long as it was first kept for;
                        // its Automatic is this one's now.
                        match state.sessions.get_mut(&old) {
                            Some(kept)
                                if request.keep_previous && Some(old) == replaces && kept.device == who.device =>
                            {
                                let until = kept.kept.map_or(now + KEPT_FOR, |(_, until)| until);
                                // Its Automatic stays, unused, for a request
                                // that replaces it again once this one ended.
                                kept.kept = Some((id, until));
                                kept.change = None;
                            }
                            _ => ended.extend(end(&mut state, old, now)),
                        }
                    }
                    state.keys.insert(played.key.clone(), id);
                    state.sessions.insert(id, session);
                    // Held: its jobs are its session's to end now.
                    unheld.held();
                    Ok(ended)
                }
            }
        };
        drop(counting);
        let ended = match ended {
            Ok(ended) => ended,
            Err(err) => {
                unheld.held();
                if let Some((transcoder, jobs)) = jobs {
                    end_jobs(&transcoder, &jobs).await;
                }
                return Err(NotHeld::Refused(err));
            }
        };
        if let Some(transcoder) = hold {
            hold_background(transcoder);
        }
        for ended in ended {
            self.finish(ended).await;
        }
        self.queue_changed_of(id);
        Ok(played)
    }

    /// Where `profile`'s session `id` is played from now, as its player's
    /// report arrived: Activity shows it there, home or away, when a phone
    /// leaves home while it plays.
    pub fn seen_from(&self, profile: Uuid, id: Uuid, address: IpAddr, path_home: Option<bool>) {
        let mut state = self.state();
        if let Some(session) = state.sessions.get_mut(&id).filter(|s| s.profile == profile && s.ended.is_none()) {
            session.shown.address = Some(address);
            session.shown.client.path_home = path_home;
        }
    }

    /// A player's report (playback.md#sessions): where it is and whether
    /// it plays. The position is written at once on a change of state or a
    /// seek, if the last report was a second or more before, else with the
    /// next tick; a stop ends the session, and is always written.
    ///
    /// In Automatic, its measurements may step it: the answer names the
    /// quality to play, until the player replaces the session.
    pub async fn report(&self, profile: Uuid, id: Uuid, report: Report) -> Result<Reported, PlayError> {
        let now = self.now();
        let (write, mut ended, hold, touch, mut answer, near_end) = 'report: {
            let mut state = self.state();
            // Kept while another, still live, gets ready.
            let handing_over = state.sessions.get(&id).and_then(|s| s.kept).is_some_and(|(by, _)| is_live(&state, by));
            let session = state.sessions.get_mut(&id).filter(|s| s.profile == profile).ok_or(PlayError::NotFound)?;
            if session.ended.is_some() {
                return Err(PlayError::Gone);
            }
            let since = now.saturating_sub(session.last_report);
            let position = match session.duration {
                Some(duration) => report.position_ms.clamp(0, duration),
                None => report.position_ms.max(0),
            };
            let expected = match session.state {
                PlayState::Playing => session.position.saturating_add(context::ms(since)),
                _ => session.position,
            };
            let seek = (position - expected).abs() >= SEEK_AT_LEAST_MS;
            // What it measured counts, even in a report too soon after the
            // last for its position.
            let observed = match report.state {
                PlayState::Playing | PlayState::Buffering if !seek => Observed::Playing,
                _ => Observed::Interrupted,
            };
            let mut remember = None;
            // A session kept while another gets ready measures for none:
            // its Automatic went to that one.
            if let Some(auto) = session.auto.as_mut().filter(|_| !handing_over) {
                if let Some(step) = auto.observe(now, observed, &report.measures) {
                    session.change = Some(Change { quality: step.to, reason: step.why });
                }
                remember = auto.take_remembered();
            }
            let answer = Reported { change: session.change, next: None };
            let network = session.network;
            if let (Some(kbps), Some(network), Some(networks)) = (remember, network, state.networks.as_mut()) {
                networks.set(now, network, kbps);
            }
            // A try that plays at last takes the play on as far as the
            // session it came from has played it meanwhile.
            let caught_up = (report.state == PlayState::Playing)
                .then(|| state.sessions.get(&id).and_then(|s| lender(&state, s)))
                .flatten()
                .and_then(|lender| state.sessions.get(&lender))
                .map(|old| old.record.played_at(old.state, now.saturating_sub(old.last_report)));
            let Some(session) = state.sessions.get_mut(&id) else { return Err(PlayError::Gone) };
            if since < REPORT_EVERY && report.state == session.state {
                // Too soon to keep, but a key pressed is someone there.
                // What's next is named on reports kept, at most one a
                // second, as working it out reads the catalog.
                if report.touched {
                    state.queues.touched(id);
                }
                break 'report (false, Vec::new(), None, None, answer, false);
            }
            let changed = report.state != session.state;
            // A pause, or a key or a tap, is someone there: autoplay's run
            // starts again.
            let touched = report.touched || (changed && report.state == PlayState::Paused);
            let near_end = report.state != PlayState::Stopped
                && next_from(session.duration, session.credits).is_some_and(|from| position >= from);
            session.record.note(session.state, since);
            session.record.dirty |= changed || report.state == PlayState::Playing;
            session.record.shown |= report.state == PlayState::Playing;
            if report.state == PlayState::Playing {
                // A play whose session before ended while this one got
                // ready: carried on from here now it plays.
                session.record.played_here = true;
                session.record.waits = false;
            }
            if let Some(played) = caught_up {
                session.record.played_ms = session.record.played_ms.max(played);
            }
            // Activity hears of a seek too: its card moves from there.
            if (changed || seek) && report.state != PlayState::Stopped {
                let _ = self.inner.changes.send(LiveChange::Changed { session: id, profile });
            }
            session.dirty |= position != session.position || changed;
            session.position = position;
            session.state = report.state;
            session.last_report = now;
            let hold = match (&session.stream, report.state) {
                (Stream::Files(_), PlayState::Playing) => self.inner.transcoders.current(),
                _ => None,
            };
            // A paused player asks the transcoder for nothing: the job it's
            // in is kept from expiring; and the jobs of the parts after it,
            // likewise, whether it has asked them for anything yet or not
            // (a player reads ahead, and seeks back). A part's before isn't:
            // its process stops when idle, and its job expires.
            let touch = match &session.stream {
                Stream::Hls { transcoder, jobs, .. } => {
                    let paused = matches!(report.state, PlayState::Paused | PlayState::Buffering);
                    let starts: Vec<i64> = session.parts.iter().map(|p| p.start).collect();
                    let (playing, _) = parts::at(&starts, position);
                    let kept: Vec<String> = jobs
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i > playing || (paused && *i == playing))
                        .map(|(_, job)| job.clone())
                        .collect();
                    (!kept.is_empty()).then(|| (transcoder.clone(), kept))
                }
                Stream::Files(_) => None,
            };
            // At once at most once a second: more often waits for the tick.
            let write = (changed || seek) && since >= REPORT_EVERY;
            let first_play = report.state == PlayState::Playing && !std::mem::replace(&mut session.played, true);
            let mut ended: Vec<Ended> = Vec::new();
            if touched {
                state.queues.touched(id);
            }
            if report.state == PlayState::Stopped {
                ended.extend(end(&mut state, id, now));
            }
            // It plays: the session it replaced, kept till now, ends.
            if first_play {
                let kept: Vec<Uuid> = state
                    .sessions
                    .values()
                    .filter(|s| s.ended.is_none() && s.kept.is_some_and(|(by, _)| by == id))
                    .map(|s| s.id)
                    .collect();
                ended.extend(kept.into_iter().filter_map(|old| end(&mut state, old, now)));
            }
            (write, ended, hold, touch, answer, near_end)
        };
        if let Some(transcoder) = hold {
            hold_background(transcoder);
        }
        if let Some((transcoder, jobs)) = touch {
            tokio::spawn(async move {
                for job in jobs {
                    if let Err(err) = transcoder.touch_job(&job).await {
                        tracing::debug!("a stream's job waiting for its player can't be kept: {err}");
                    }
                }
            });
        }
        let this_ended = ended.iter().any(|e| e.id == id);
        if write && !this_ended {
            self.write(id).await;
        }
        for ended in ended.drain(..) {
            self.finish(ended).await;
        }
        if near_end && !this_ended {
            answer.next = self.whats_next(id).await;
        }
        Ok(answer)
    }

    /// What a stream's address answers: the session's files, or a playlist
    /// or segment of its transcoder jobs. `file` is checked: a direct play
    /// answers only its files' names, a stream only names a job's playlists
    /// give, and a copy of several parts only those of its joined
    /// playlists.
    pub async fn stream(&self, key: &str, file: &str) -> Result<StreamAnswer, StreamError> {
        let (stream, subtitles, parts, cut) = {
            let state = self.state();
            let session = state.keys.get(key).and_then(|id| state.sessions.get(id)).ok_or(StreamError::NotFound)?;
            if session.ended.is_some() {
                return Err(StreamError::Gone);
            }
            // Streams take no sign-in: what's sent counts for the session's
            // profile and device (Activity's network).
            crate::traffic::name(session.profile, || {
                session.shown.ready.then(|| crate::traffic::Device::from(&session.shown.client))
            });
            (session.stream.clone(), session.subtitles, session.parts.clone(), Cut(session.cut.subscribe()))
        };
        if let Some(n) = sheet_named(file) {
            let previews = self.inner.previews.get().ok_or(StreamError::NotFound)?;
            let set = self.previews_of(&parts).await.ok_or(StreamError::NotFound)?;
            let sheet = previews.sheet(&set, n).await.ok_or(StreamError::NotFound)?;
            return Ok(StreamAnswer::Picture { body: Bytes::from(sheet) });
        }
        if file == SUBTITLES_FILE {
            let Some(_) = subtitles.filter(|s| s.delivery == Delivery::Beside) else {
                return Err(StreamError::NotFound);
            };
            return match parts.as_slice() {
                [part] => self.part_subtitles(part).await,
                _ => self.joined_subtitles(&parts).await,
            };
        }
        match stream {
            Stream::Files(files) => match files.into_iter().find(|f| f.name == file) {
                Some(FilePart { source, path, size, content_type, .. }) => {
                    Ok(StreamAnswer::File { source, path, size, content_type, cut })
                }
                None => Err(StreamError::NotFound),
            },
            Stream::Hls { transcoder, jobs, variants, remake } => {
                if !is_job_file(file) {
                    return Err(StreamError::NotFound);
                }
                // The transcoder restarted, at a new address: its jobs went
                // with it, and the player asks to play again.
                if !self.inner.transcoders.current().is_some_and(|now| now.same_as(&transcoder)) {
                    return Err(StreamError::Gone);
                }
                let [job] = jobs.as_slice() else {
                    let joined = Joined { key, transcoder: &transcoder, jobs: &jobs, remake: &remake };
                    return self.joined(&joined, variants, file).await;
                };
                let response = job_file(&transcoder, job, file).await?;
                let content_type = response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("application/octet-stream")
                    .to_owned();
                let length = response.content_length();
                Ok(StreamAnswer::Hls { content_type, length, body: body_of(response) })
            }
        }
    }

    /// A file of a stream that joins the parts' jobs: the first part's
    /// multivariant playlist, with only the renditions every part has; a
    /// media playlist joined from the parts' (`index.m3u8`, `v1.m3u8`…);
    /// or a part's own file (`p2-12.ts`).
    async fn joined(&self, joined: &Joined<'_>, variants: u32, file: &str) -> Result<StreamAnswer, StreamError> {
        if let Some((index, own)) = parts::part_file(file) {
            if index >= joined.jobs.len() {
                return Err(StreamError::NotFound);
            }
            // A part's file is one of its job's, never a playlist: those are
            // the joined ones.
            if own.ends_with(".m3u8") {
                return Err(StreamError::NotFound);
            }
            let response = self.part_file(joined, index, own).await?;
            let content_type = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("application/octet-stream")
                .to_owned();
            let length = response.content_length();
            return Ok(StreamAnswer::Hls { content_type, length, body: body_of(response) });
        }
        let text = |index: usize| self.part_playlist(joined, index, file);
        let playlist = if file == "master.m3u8" {
            parts::keep_renditions(&text(0).await?, variants)
        } else if file == "index.m3u8"
            || file
                .strip_prefix('v')
                .and_then(|k| k.strip_suffix(".m3u8"))
                .and_then(|k| k.parse::<u32>().ok())
                .is_some_and(|k| k >= 1 && k <= variants)
        {
            let texts = futures_util::future::try_join_all((0..joined.jobs.len()).map(text)).await?;
            parts::join_playlists(&texts)
        } else {
            return Err(StreamError::NotFound);
        };
        let body: BoxStream<'static, Result<Bytes, io::Error>> =
            Box::pin(futures_util::stream::once(std::future::ready(Ok(Bytes::from(playlist.clone())))));
        Ok(StreamAnswer::Hls {
            content_type: "application/vnd.apple.mpegurl".to_owned(),
            length: u64::try_from(playlist.len()).ok(),
            body,
        })
    }

    /// A playlist of part `index`'s job, as text. One whose job expired is
    /// the one read before, which names the same files: a part's job is
    /// made again only for a file of its own asked for.
    async fn part_playlist(&self, joined: &Joined<'_>, index: usize, file: &str) -> Result<String, StreamError> {
        let job = joined.jobs.get(index).ok_or(StreamError::NotFound)?;
        let key = (index, file.to_owned());
        let response = match job_file(joined.transcoder, job, file).await {
            Err(StreamError::Gone) => {
                let kept = joined.remake.playlists.lock().unwrap_or_else(PoisonError::into_inner).get(&key).cloned();
                match kept {
                    Some(text) => return Ok(text),
                    None => self.part_file(joined, index, file).await?,
                }
            }
            answer => answer?,
        };
        let text = response.text().await.map_err(|err| StreamError::Unavailable(err.without_url().to_string()))?;
        joined.remake.playlists.lock().unwrap_or_else(PoisonError::into_inner).insert(key, text.clone());
        Ok(text)
    }

    /// A file of part `index`'s job. A job the transcoder let expire (the
    /// part played long before, and sought back to) is made again, to
    /// start at what's asked of it, with the same segment layout: the
    /// player's playlist names the same files.
    async fn part_file(&self, joined: &Joined<'_>, index: usize, file: &str) -> Result<reqwest::Response, StreamError> {
        let job = joined.jobs.get(index).ok_or(StreamError::NotFound)?;
        match job_file(joined.transcoder, job, file).await {
            Err(StreamError::Gone) => {}
            answer => return answer,
        }
        let Some((request, was)) = joined.remake.parts.get(index).and_then(Option::as_ref) else {
            return Err(StreamError::Gone);
        };
        let refused = |remake: &Remake| remake.refused.lock().unwrap_or_else(PoisonError::into_inner).contains(&index);
        let made = {
            let _one_at_a_time = joined.remake.one_at_a_time.lock().await;
            if refused(joined.remake) {
                return Err(StreamError::Gone);
            }
            // Made again meanwhile by another request: that one.
            match self.part_job(joined.key, index) {
                Some(now) if now != *job => now,
                None => return Err(StreamError::Gone),
                Some(_) => {
                    let created = joined.transcoder.create_job(request).await.map_err(|err| {
                        tracing::warn!("a part's expired job can't be made again: {err}");
                        StreamError::Gone
                    })?;
                    // Made otherwise (the transcoder now reads the file
                    // another way), its files aren't the ones the player
                    // has: it plays again.
                    if Made::of(&created) != *was {
                        tracing::warn!(part = index + 1, "a part's expired job can't be made again as it was");
                        joined.remake.refused.lock().unwrap_or_else(PoisonError::into_inner).push(index);
                        end_job(joined.transcoder, &created.id).await;
                        return Err(StreamError::Gone);
                    }
                    tracing::debug!(part = index + 1, "a part's expired job is made again");
                    if !self.replace_part_job(joined.key, index, job, &created.id) {
                        // The session ended meanwhile.
                        end_job(joined.transcoder, &created.id).await;
                        return Err(StreamError::Gone);
                    }
                    created.id
                }
            }
        };
        job_file(joined.transcoder, &made, file).await
    }

    /// The job of part `index` of a live session's stream, by its key.
    fn part_job(&self, key: &str, index: usize) -> Option<String> {
        let state = self.state();
        let session = state.keys.get(key).and_then(|id| state.sessions.get(id)).filter(|s| s.ended.is_none())?;
        match &session.stream {
            Stream::Hls { jobs, .. } => jobs.get(index).cloned(),
            Stream::Files(_) => None,
        }
    }

    /// Puts job `new` in place of part `index`'s `old`, while the session
    /// lives; whether it did.
    fn replace_part_job(&self, key: &str, index: usize, old: &str, new: &str) -> bool {
        let mut state = self.state();
        let Some(id) = state.keys.get(key).copied() else { return false };
        let Some(session) = state.sessions.get_mut(&id).filter(|s| s.ended.is_none()) else { return false };
        match &mut session.stream {
            Stream::Hls { jobs, .. } => match jobs.get_mut(index).filter(|j| *j == old) {
                Some(job) => {
                    new.clone_into(job);
                    true
                }
                None => false,
            },
            Stream::Files(_) => false,
        }
    }

    /// A session's subtitles beside its stream read on from `from`, by its
    /// stream's key: what's been read past it, as WebVTT, and where that
    /// ends. Read from the start, the text has the header; read on, it's
    /// the cues that follow those given. A copy of several parts has its
    /// parts' read one after the other, each moved to where it starts, so
    /// what's given never needs taking back: a part is read once the one
    /// before it is whole. `complete` once every part's is; a part without
    /// subtitles (none like the first's), or whose the transcoder can't
    /// read, has none. The transcoder sends only what's past the bytes
    /// already read, so reading a long track on costs what's new alone.
    pub async fn subtitles_on(&self, key: &str, from: SubtitlesAt) -> Result<SubtitlesRead, StreamError> {
        self.track_subtitles_on(key, None, from).await
    }

    /// The same for one of the copy's text tracks the session sends beside
    /// its stream when asked ([`Played::beside`]), by stream index, shown
    /// or not; `None` for the one shown.
    pub async fn track_subtitles_on(
        &self,
        key: &str,
        track: Option<i64>,
        from: SubtitlesAt,
    ) -> Result<SubtitlesRead, StreamError> {
        let (parts, position) = {
            let state = self.state();
            let session = state.keys.get(key).and_then(|id| state.sessions.get(id)).ok_or(StreamError::NotFound)?;
            if session.ended.is_some() {
                return Err(StreamError::Gone);
            }
            let shown = session.subtitles.filter(|s| s.delivery == Delivery::Beside).map(|s| s.track);
            let parts = match track {
                None if shown.is_none() => return Err(StreamError::NotFound),
                Some(track) if shown != Some(track) => {
                    if !session.parts.first().is_some_and(|p| p.texts.iter().any(|t| t.track == track)) {
                        return Err(StreamError::NotFound);
                    }
                    // Each part's own track like it, read as the one shown
                    // is.
                    session
                        .parts
                        .iter()
                        .map(|part| {
                            let text = part.texts.iter().find(|t| t.track == track);
                            SessionPart {
                                subtitle_track: text.map(|t| t.own),
                                subtitle_file: text.and_then(|t| t.file.clone()),
                                ..part.clone()
                            }
                        })
                        .collect()
                }
                _ => session.parts.clone(),
            };
            crate::traffic::name(session.profile, || {
                session.shown.ready.then(|| crate::traffic::Device::from(&session.shown.client))
            });
            (parts, session.position)
        };
        let one = parts.len() == 1;
        // Whether the play is past the part at `part`: in a later one.
        let passed = |part: usize| parts.get(part + 1).is_some_and(|next| position >= next.start);
        let mut text = String::new();
        let mut at = from;
        // Read from the start, the answer is WebVTT with its header, even
        // when the first part has none or can't be read yet.
        let begun = |text: &mut String| {
            if from == SubtitlesAt::default() && text.is_empty() {
                text.push_str("WEBVTT\n\n");
            }
        };
        while let Some(part) = parts.get(at.part) {
            let readable = part.subtitle_track.is_some_and(|track| {
                if track >= sidecars::FIRST_INDEX { part.subtitle_file.is_some() } else { part.input.is_some() }
            });
            let read = if one || readable { Some(self.read_part_subtitles(part, at.bytes).await) } else { None };
            let (new, complete) = match read {
                Some(Ok(read)) => read,
                // A part's own, as for one part: the answer.
                Some(Err(err)) if one => return Err(err),
                // Another part's, gone once some were read (its file can't
                // be reached for now): read again later.
                Some(Err(StreamError::NotFound)) if at.bytes > 0 => {
                    begun(&mut text);
                    return Ok(SubtitlesRead {
                        text,
                        next: at,
                        complete: false,
                        failed: true,
                        passed: passed(at.part),
                    });
                }
                // Another part's: none.
                Some(Err(StreamError::NotFound)) | None => (String::new(), true),
                // Or read again later: those before show meanwhile.
                Some(Err(err)) => {
                    tracing::debug!("a part's subtitles can't be read now: {err:?}");
                    begun(&mut text);
                    return Ok(SubtitlesRead {
                        text,
                        next: at,
                        complete: false,
                        failed: true,
                        passed: passed(at.part),
                    });
                }
            };
            let bytes = u64::try_from(new.len()).unwrap_or(u64::MAX);
            if at.part == 0 && part.start == 0 {
                // The first part's as they are, header and all.
                text.push_str(&new);
            } else if !new.is_empty() {
                begun(&mut text);
                // A blank line after the part before's last cue, which may
                // end with one line end alone (more blank lines are none).
                if at.bytes == 0 && at.part > 0 {
                    text.push('\n');
                }
                text.push_str(&parts::moved_cues(&new, part.start));
            }
            if !complete {
                at.bytes = at.bytes.saturating_add(bytes);
                begun(&mut text);
                return Ok(SubtitlesRead { text, next: at, complete: false, failed: false, passed: false });
            }
            at = SubtitlesAt { part: at.part + 1, bytes: 0 };
        }
        begun(&mut text);
        Ok(SubtitlesRead { text, next: at, complete: true, failed: false, passed: false })
    }

    /// A part's subtitles past their first `after` bytes, and whether
    /// they're whole: [`SUBTITLES_READ_AT_MOST`] at most, to the end of a
    /// cue, the rest read next time. An answer that doesn't say it left
    /// those out (a subtitle file's, sent whole) has them left out here.
    async fn read_part_subtitles(&self, part: &SessionPart, after: u64) -> Result<(String, bool), StreamError> {
        let response = self.subtitles_of(part, after).await?;
        let headers = response.headers();
        let mut complete = headers.get(SUBTITLES_COMPLETE_HEADER).is_none_or(|v| v.as_bytes() != b"0");
        let left_out =
            headers.get(SUBTITLES_AFTER_HEADER).is_some_and(|v| v.as_bytes() == after.to_string().as_bytes());
        let mut skip = if left_out { 0 } else { usize::try_from(after).unwrap_or(usize::MAX) };
        let differently = || StreamError::Unavailable("the subtitles were read differently".into());
        // The two bytes before `after`, which end a cue.
        let mut before: Vec<u8> = Vec::with_capacity(2);
        let mut read: Vec<u8> = Vec::new();
        let mut body = body_of(response);
        while let Some(chunk) = futures_util::StreamExt::next(&mut body).await {
            let chunk = chunk.map_err(|err| StreamError::Unavailable(err.to_string()))?;
            let mut chunk: &[u8] = &chunk;
            if skip > 0 {
                let skipped = skip.min(chunk.len());
                before.extend_from_slice(&chunk[..skipped]);
                let keep = before.len().saturating_sub(2);
                before.drain(..keep);
                chunk = &chunk[skipped..];
                skip -= skipped;
            }
            read.extend_from_slice(chunk);
            if read.len() > SUBTITLES_READ_AT_MOST {
                break;
            }
        }
        if skip > 0 || (after > 0 && !left_out && before != b"\n\n") {
            return Err(differently());
        }
        if read.len() > SUBTITLES_READ_AT_MOST {
            // To the last cue's end, the rest read on next time.
            let end = read[..SUBTITLES_READ_AT_MOST].windows(2).rposition(|w| w == b"\n\n").ok_or_else(|| {
                StreamError::Unavailable(format!(
                    "a cue of the subtitles is longer than {SUBTITLES_READ_AT_MOST} bytes"
                ))
            })?;
            read.truncate(end + 2);
            complete = false;
        }
        Ok((String::from_utf8_lossy(&read).into_owned(), complete))
    }

    /// The subtitles beside the stream of a copy of one part.
    async fn part_subtitles(&self, part: &SessionPart) -> Result<StreamAnswer, StreamError> {
        let response = self.subtitles_of(part, 0).await?;
        // Without the header, the whole track: an answer not `partial`.
        let complete = response.headers().get(SUBTITLES_COMPLETE_HEADER).is_none_or(|v| v.as_bytes() != b"0");
        let length = response.content_length();
        Ok(StreamAnswer::Subtitles { length, complete, body: body_of(response) })
    }

    /// The subtitles beside the stream of a copy of several parts: each
    /// part's, moved to where it starts. Complete once every part's is; a
    /// part without them (none like the first's) has none.
    async fn joined_subtitles(&self, parts: &[SessionPart]) -> Result<StreamAnswer, StreamError> {
        let mut texts = Vec::with_capacity(parts.len());
        let mut complete = true;
        let mut failed = None;
        for part in parts {
            // A part with none like the first's, or whose the transcoder
            // can't read, has none.
            let Some(track) = part.subtitle_track else { continue };
            let readable =
                if track >= sidecars::FIRST_INDEX { part.subtitle_file.is_some() } else { part.input.is_some() };
            if !readable {
                continue;
            }
            let response = match self.subtitles_of(part, 0).await {
                Ok(response) => response,
                Err(StreamError::NotFound) => continue,
                // The others' show meanwhile; this part's are asked for
                // again.
                Err(err) => {
                    tracing::debug!("a part's subtitles can't be read now: {err:?}");
                    complete = false;
                    failed.get_or_insert(err);
                    continue;
                }
            };
            complete &= response.headers().get(SUBTITLES_COMPLETE_HEADER).is_none_or(|v| v.as_bytes() != b"0");
            match response.bytes().await {
                Ok(bytes) => texts.push((part.start, String::from_utf8_lossy(&bytes).into_owned())),
                Err(err) => {
                    tracing::debug!("a part's subtitles can't be read now: {}", err.without_url());
                    complete = false;
                    failed.get_or_insert(StreamError::Unavailable("the subtitles can't be read now".into()));
                }
            }
        }
        // None read and one failed: that's the answer, as for one part.
        if let Some(err) = failed.filter(|_| texts.is_empty()) {
            return Err(err);
        }
        let text = parts::join_webvtt(&texts);
        let length = u64::try_from(text.len()).ok();
        let body: BoxStream<'static, Result<Bytes, io::Error>> =
            Box::pin(futures_util::stream::once(std::future::ready(Ok(Bytes::from(text)))));
        Ok(StreamAnswer::Subtitles { length, complete, body })
    }

    /// A part's text subtitles as WebVTT from the transcoder: its subtitle
    /// file beside it, whole (a file is small, and read at once), or its
    /// own track, those read so far when it can't read them all at once.
    async fn subtitles_of(&self, part: &SessionPart, after: u64) -> Result<reqwest::Response, StreamError> {
        let Some(transcoder) = self.inner.transcoders.current() else {
            return Err(StreamError::Unavailable("the transcoder isn't running".into()));
        };
        let track = part.subtitle_track.ok_or(StreamError::NotFound)?;
        let request = if track >= sidecars::FIRST_INDEX {
            let Some(path) = part.subtitle_file.clone() else {
                return Err(StreamError::Unavailable("the transcoder can't read the subtitle file".into()));
            };
            SubtitleRequest { path, stream_index: None, urgent: true, ..SubtitleRequest::default() }
        } else {
            let Some(path) = part.input.clone() else {
                return Err(StreamError::Unavailable("the transcoder can't read the file".into()));
            };
            SubtitleRequest {
                path,
                stream_index: Some(track),
                partial: true,
                after,
                urgent: true,
                ..SubtitleRequest::default()
            }
        };
        match transcoder.subtitles(&request).await {
            Ok(response) => Ok(response),
            Err(TranscoderError::Refused { status: 404 | 400, .. }) => Err(StreamError::NotFound),
            Err(err) => Err(StreamError::Unavailable(err.to_string())),
        }
    }

    /// Ends sessions with no report for [`QUIET_FOR`], writes the progress
    /// held, and forgets sessions ended [`FORGOTTEN_AFTER`] ago. Run every
    /// [`WRITE_EVERY`].
    pub async fn tick(&self) {
        let now = self.now();
        let (ended, dirty) = {
            let mut state = self.state();
            let quiet: Vec<Uuid> = state
                .sessions
                .values()
                .filter(|s| {
                    s.ended.is_none()
                        && (now.saturating_sub(s.last_report) >= QUIET_FOR
                            || s.kept.is_some_and(|(by, until)| now >= until || !is_live(&state, by)))
                })
                .map(|s| s.id)
                .collect();
            let ended: Vec<Ended> = quiet.into_iter().filter_map(|id| end(&mut state, id, now)).collect();
            let forgotten: Vec<(Uuid, String)> = state
                .sessions
                .values()
                .filter(|s| s.ended.is_some_and(|at| now.saturating_sub(at) >= FORGOTTEN_AFTER))
                .map(|s| (s.id, s.key.clone()))
                .collect();
            for (id, key) in forgotten {
                // A file of its still being sent can still be cut off.
                if let Some(session) = state.sessions.remove(&id) {
                    let sending = Sending {
                        id: session.id,
                        profile: session.profile,
                        work: session.work,
                        copy: session.copy,
                        cut: session.cut,
                    };
                    if sending.running() {
                        state.sending.push(sending);
                    }
                }
                state.keys.remove(&key);
            }
            state.sending.retain(Sending::running);
            state.plays.retain(|_, times| times.back().is_some_and(|t| now.saturating_sub(*t) < REPORT_EVERY));
            state.queues.forget(now);
            // Ended ones too: a write that failed as one ended is tried
            // again. And those playing, whose play's length History shows.
            let dirty: Vec<Uuid> = state
                .sessions
                .values()
                .filter(|s| s.dirty || s.record.dirty || (s.ended.is_none() && s.state == PlayState::Playing))
                .map(|s| s.id)
                .collect();
            for id in &dirty {
                if let Some(session) = state.sessions.get_mut(id)
                    && session.ended.is_none()
                    && session.state == PlayState::Playing
                {
                    session.record.dirty = true;
                }
            }
            (ended, dirty)
        };
        for ended in ended {
            self.finish(ended).await;
        }
        for id in dirty {
            self.write(id).await;
        }
    }

    /// Ends a session nothing played in, writing nothing: one started for
    /// what the player can't take after all (a stream for a file).
    pub async fn discard(&self, profile: Uuid, id: Uuid) {
        let ended = {
            let now = self.now();
            let mut state = self.state();
            let Some(session) = state.sessions.get_mut(&id).filter(|s| s.profile == profile) else { return };
            session.dirty = false;
            end(&mut state, id, now)
        };
        if ended.is_some() {
            let _ = self.inner.changes.send(LiveChange::Ended { session: id, profile });
        }
        // In a task of its own, as `finish`: a caller gone meanwhile
        // doesn't leave the jobs running.
        if let Some((transcoder, jobs)) = ended.and_then(|e| e.jobs) {
            tokio::spawn(async move { end_jobs(&transcoder, &jobs).await });
        }
    }

    /// The profiles with a session playing now (not ended): who's
    /// watching, as the account list counts it.
    pub fn playing_profiles(&self) -> Vec<Uuid> {
        let state = self.state();
        let mut profiles: Vec<Uuid> =
            state.sessions.values().filter(|s| s.ended.is_none()).map(|s| s.profile).collect();
        profiles.sort_unstable();
        profiles.dedup();
        profiles
    }

    /// Tells that limits, labels or ratings are about to change, before
    /// anything is written: a play that may be touched
    /// ([`LimitsChange::touches`]) and reads its profile's limits before
    /// the change is made reads them again before its session replaces the
    /// device's. The change counts as made once what this gives is dropped,
    /// after it's written; what plays is then checked against it
    /// ([`Playback::end_unseen`]).
    pub fn limits_changing(&self, change: LimitsChange) -> LimitsChanging {
        let id = self.state().limits_changes.start(change.clone());
        LimitsChanging { playback: self.clone(), id, change }
    }

    /// A change made all at once: [`Playback::limits_changing`], ended now.
    pub fn limits_changed(&self, change: LimitsChange) {
        drop(self.limits_changing(change));
    }

    /// Ends change `id` ([`LimitsChanging`]'s drop).
    pub(crate) fn limits_changed_now(&self, id: u64) {
        self.state().limits_changes.end(id);
        self.inner.limits_settled.notify_waiters();
    }

    /// The profiles with a session that limits changed would end, or
    /// whose files being sent they'd stop: playing now, or ended and not
    /// cut off, forgotten or not while a file of theirs is still being sent
    /// ([`Playback::end_unseen`]).
    pub fn profiles_to_check(&self) -> Vec<Uuid> {
        let state = self.state();
        let mut profiles: Vec<Uuid> = state
            .sessions
            .values()
            .filter(|s| !*s.cut.borrow())
            .map(|s| s.profile)
            .chain(state.sending.iter().filter(|s| s.running()).map(|s| s.profile))
            .collect();
        profiles.sort_unstable();
        profiles.dedup();
        profiles
    }

    /// Ends `profile`'s sessions whose copy `access` no longer reaches, as
    /// a copy of the work it's one of now (a work merged into another is
    /// read as that one), writing their progress, and stops their files
    /// being sent: limits changed apply to what plays now as well
    /// (accounts.md#limits). Sessions ended already, and those forgotten
    /// whose files are still being sent, have their files stopped too. A session that can't be checked (the
    /// catalog busy) is left to play. How many ended.
    pub async fn end_unseen(&self, profile: Uuid, access: &catalog::Access) -> usize {
        // What its queues hold that it no longer sees is hidden at once,
        // and what it sees again shown.
        self.queues_unseen(profile, access).await;
        if access.is_everything() {
            return 0;
        }
        // Those ended already too, until they're forgotten: a file of
        // theirs may still be being sent.
        let sessions: Vec<(Uuid, Uuid, Uuid)> = {
            let state = self.state();
            state
                .sessions
                .values()
                .filter(|s| s.profile == profile && !*s.cut.borrow())
                .map(|s| (s.id, s.work, s.copy))
                .collect()
        };
        // And files still being sent of those forgotten.
        let sending: Vec<(Uuid, Uuid)> = {
            let state = self.state();
            let mut sending: Vec<(Uuid, Uuid)> = state
                .sending
                .iter()
                .filter(|s| s.profile == profile && s.running())
                .map(|s| (s.work, s.copy))
                .collect();
            sending.sort_unstable();
            sending.dedup();
            sending
        };
        let mut unseen = Vec::new();
        for (id, work, copy) in sessions {
            match self.reaches(access, work, copy).await {
                Ok(false) => unseen.push(id),
                Ok(true) => {}
                Err(err) => {
                    tracing::warn!(session = %id, "a session can't be checked against its profile's limits: {err}");
                }
            }
        }
        let mut unseen_sent = Vec::new();
        for (work, copy) in sending {
            match self.reaches(access, work, copy).await {
                Ok(false) => unseen_sent.push(copy),
                Ok(true) => {}
                Err(err) => {
                    tracing::warn!(%copy, "a file being sent can't be checked against its profile's limits: {err}");
                }
            }
        }
        let ended: Vec<Ended> = {
            let now = self.now();
            let mut state = self.state();
            // Those forgotten meanwhile included.
            for sent in state
                .sending
                .iter()
                .filter(|s| s.profile == profile && (unseen_sent.contains(&s.copy) || unseen.contains(&s.id)))
            {
                sent.cut.send_replace(true);
            }
            state.sending.retain(Sending::running);
            // Its files being sent stop too.
            for id in &unseen {
                if let Some(session) = state.sessions.get(id) {
                    session.cut.send_replace(true);
                }
            }
            unseen.iter().filter_map(|id| end(&mut state, *id, now)).collect()
        };
        let count = ended.len();
        // In a task of its own, as `discard`: a caller gone meanwhile
        // doesn't leave positions unwritten or jobs running.
        let this = self.clone();
        tokio::spawn(async move {
            let mut jobs = Vec::new();
            for ended in ended {
                let _ = this.inner.changes.send(LiveChange::Ended { session: ended.id, profile: ended.profile });
                this.write_now(ended.id).await;
                jobs.extend(ended.jobs);
            }
            futures_util::future::join_all(jobs.iter().map(|(transcoder, jobs)| end_jobs(transcoder, jobs))).await;
        });
        count
    }

    /// Whether `access` reaches `copy` of `work`, as a copy of the work
    /// it's one of now: a session's work may have been merged into another
    /// since. A copy gone (a scan regrouped its files) goes by `work`, if
    /// that's still there; with both gone, it isn't known to be out of
    /// reach.
    async fn reaches(&self, access: &catalog::Access, work: Uuid, copy: Uuid) -> Result<bool, CatalogError> {
        Ok(self.reaches_else(access, work, copy).await?.is_none())
    }

    /// [`Playback::reaches`], and where `access` doesn't reach `copy`, the
    /// copies of its work that it does: `None` where it reaches `copy`.
    async fn reaches_else(
        &self,
        access: &catalog::Access,
        work: Uuid,
        copy: Uuid,
    ) -> Result<Option<Vec<Uuid>>, CatalogError> {
        let catalog = &self.inner.catalog;
        let Some(now) = catalog.work_of_copy(copy).await? else {
            if catalog.work_to_play(&catalog::Access::everything(), work).await?.is_none() {
                return Ok(None);
            }
            return Ok(match catalog.work_to_play(access, work).await? {
                Some(_) => None,
                None => Some(Vec::new()),
            });
        };
        Ok(match catalog.work_to_play(access, now).await? {
            Some(w) if w.copies.iter().any(|c| c.id == copy) => None,
            Some(w) => Some(w.copies.iter().map(|c| c.id).collect()),
            None => Some(Vec::new()),
        })
    }

    /// Ends what `profile` plays on `device`, writing its progress: one
    /// thing plays at a time on a device, so a channel starting there ends
    /// its film (web.md#live-tv). Whether anything was playing.
    pub async fn end_device(&self, profile: Uuid, device: Uuid) -> bool {
        let ended: Vec<Ended> = {
            let now = self.now();
            let mut state = self.state();
            let playing: Vec<Uuid> = state
                .sessions
                .values()
                .filter(|s| s.ended.is_none() && s.profile == profile && s.device == device)
                .map(|s| s.id)
                .collect();
            playing.into_iter().filter_map(|id| end(&mut state, id, now)).collect()
        };
        let any = !ended.is_empty();
        for ended in ended {
            self.finish(ended).await;
        }
        any
    }

    /// Ends every session, writing their progress: at the server's stop.
    pub async fn end_all(&self) {
        let ended: Vec<Ended> = {
            let now = self.now();
            let mut state = self.state();
            let live: Vec<Uuid> = state.sessions.values().filter(|s| s.ended.is_none()).map(|s| s.id).collect();
            live.into_iter().filter_map(|id| end(&mut state, id, now)).collect()
        };
        // Every position first, then the jobs, together: a slow transcoder
        // doesn't keep a later session's position from being written.
        let mut jobs = Vec::new();
        for ended in ended {
            self.write_now(ended.id).await;
            jobs.extend(ended.jobs);
        }
        futures_util::future::join_all(jobs.iter().map(|(transcoder, jobs)| end_jobs(transcoder, jobs))).await;
    }

    /// Ticks every [`WRITE_EVERY`] until `stopping`, then ends every
    /// session.
    pub async fn run(self, mut stopping: watch::Receiver<bool>) {
        let mut every = tokio::time::interval(WRITE_EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = every.tick() => self.tick().await,
                () = async { drop(stopping.wait_for(|stop| *stop).await) } => break,
            }
        }
        self.end_all().await;
    }

    /// The live sessions now, as Activity shows them, the newest first. One
    /// kept playing while the session replacing it gets ready isn't among
    /// them: that one is.
    pub fn live(&self) -> Vec<Live> {
        let now = self.now();
        let state = self.state();
        let mut live: Vec<Live> = state
            .live()
            .map(|s| {
                let since = context::ms(now.saturating_sub(s.last_report));
                let moved = if s.state == PlayState::Playing { s.position.saturating_add(since) } else { s.position };
                let position_ms = match s.duration {
                    Some(duration) => moved.clamp(0, duration),
                    None => moved.max(0),
                };
                let sending = matches!(s.state, PlayState::Playing | PlayState::Buffering);
                let part = s.part_at(position_ms);
                let output = part.and_then(|p| p.output.as_ref()).or(s.shown.output.as_ref());
                let source = part.and_then(|p| p.source.as_ref());
                let converted = output.and_then(|o| o.video.as_ref()).filter(|v| !v.copied).and_then(|v| v.kbps);
                let original = source.filter(|_| s.parts.len() > 1).and_then(|s| s.kbps).or(s.shown.original_kbps);
                let kbps = s.shown.playing.map(QualityId::kbps).or(converted).or(original);
                Live {
                    id: s.id,
                    profile: s.profile,
                    work: s.work,
                    copy: s.copy,
                    client: s.shown.client.clone(),
                    position_ms,
                    duration_ms: s.duration,
                    state: s.state,
                    started_ms: s.shown.started_ms,
                    address: s.shown.address,
                    method: s.method,
                    reasons: s.shown.reasons.clone(),
                    output: output.cloned(),
                    chosen: s.chosen,
                    playing: s.shown.playing,
                    kbps: if sending { kbps } else { kbps.map(|_| 0) },
                    source: source.cloned(),
                }
            })
            .collect();
        live.sort_by(|a, b| b.started_ms.cmp(&a.started_ms).then_with(|| b.id.cmp(&a.id)));
        live
    }

    /// The profile of each session [`Playback::live`] lists, for counting
    /// them without reading what each plays.
    pub fn live_profiles(&self) -> Vec<Uuid> {
        self.state().live().map(|s| s.profile).collect()
    }

    /// Sessions starting, changing, ending and stopped, from now on.
    pub fn changes(&self) -> tokio::sync::broadcast::Receiver<LiveChange> {
        self.inner.changes.subscribe()
    }

    /// Marks `profile`'s live session `id` as ending to make room for the
    /// next of its device's, as a cast ends for the try sent to its device
    /// when the server has no room for both: once ended, a session naming
    /// it in [`PlayRequest::carries`] still carries its play on.
    pub fn gives_way(&self, profile: Uuid, id: Uuid) {
        let mut state = self.state();
        if let Some(session) = state.sessions.get_mut(&id).filter(|s| s.profile == profile && s.ended.is_none()) {
            session.gave_way = true;
        }
    }

    /// Stops a live session for an administrator (web.md#activity): it
    /// ends as if its player had stopped, and its player or app is told,
    /// with `note`'s message, through [`Playback::changes`]; its player's
    /// next report learns it by [`Playback::stopped_note`]. Whether there
    /// was such a session.
    pub async fn stop(&self, id: Uuid, note: StopNote) -> bool {
        let (ended, profile) = {
            let now = self.now();
            let mut state = self.state();
            let Some(session) = state.sessions.get_mut(&id).filter(|s| s.ended.is_none()) else { return false };
            session.stopped = Some(note.clone());
            // A file being sent stops too: a player playing it as it is
            // otherwise plays on from what it has asked for.
            session.cut.send_replace(true);
            let profile = session.profile;
            (end(&mut state, id, now), profile)
        };
        let _ = self.inner.changes.send(LiveChange::Stopped { session: id, profile, note });
        if let Some(ended) = ended {
            self.finish(ended).await;
        }
        true
    }

    /// Who stopped `profile`'s session `id`, and their message, when an
    /// administrator did, for its player's report to say.
    pub fn stopped_note(&self, profile: Uuid, id: Uuid) -> Option<StopNote> {
        self.state().sessions.get(&id).filter(|s| s.profile == profile).and_then(|s| s.stopped.clone())
    }

    /// Notes what Activity shows of a session just started, and says it
    /// started.
    fn shown(&self, who: Who, request: &PlayRequest, played: &Played, original_kbps: Option<u32>) {
        let started_ms = self.inner.context.now_ms();
        let shown = Shown {
            ready: true,
            client: request.client.clone().bounded(),
            started_ms,
            address: request.address,
            reasons: played.reasons.clone(),
            output: played.output.clone(),
            playing: played.quality.playing,
            original_kbps,
        };
        if let Some(session) = self.state().sessions.get_mut(&played.session) {
            session.shown = shown;
        }
        let _ = self.inner.changes.send(LiveChange::Started { session: played.session, profile: who.profile });
    }

    /// The live sessions now, for the profile's limits and administrators.
    pub fn sessions(&self) -> usize {
        self.state().sessions.values().filter(|s| s.ended.is_none()).count()
    }

    /// The live sessions through the transcoder now, and of them those
    /// converting video, for Activity's numbers. A session kept playing
    /// while the one replacing it gets ready counts as that one.
    pub fn conversions_now(&self) -> (usize, usize) {
        count_conversions(converting(&self.state()))
    }

    /// Whether ending `session` leaves room for another conversion where a
    /// play reached `limit`, one of the server's.
    pub fn frees_a_conversion(&self, session: Uuid, limit: Limit) -> bool {
        let Some((streams, videos)) = self.conversion_limits() else { return false };
        let state = self.state();
        let holds = |s: &Session| match limit {
            Limit::Conversions => true,
            Limit::VideoConversions => s.method.converts_video(),
            _ => false,
        };
        // Room made meanwhile by another that ended isn't this one's doing.
        if !converting(&state).any(|s| s.id == session && holds(s)) {
            return false;
        }
        let (others, video) = count_conversions(converting(&state).filter(|s| s.id != session));
        // Past the streams' limit, the play converts no video or has room to.
        others < streams && (limit == Limit::Conversions || video < videos)
    }

    /// How many people are watching now: the profiles with a live session,
    /// each once, for a restore's warning. A count, never who.
    pub fn watching(&self) -> usize {
        let state = self.state();
        let live = state.sessions.values().filter(|s| s.ended.is_none());
        live.map(|s| s.profile).collect::<std::collections::HashSet<_>>().len()
    }

    /// After a session ends: its position written, its job ended. In a
    /// task of its own, so a request given up on doesn't leave it undone.
    async fn finish(&self, ended: Ended) {
        let _ = self.inner.changes.send(LiveChange::Ended { session: ended.id, profile: ended.profile });
        let this = self.clone();
        let done = tokio::spawn(async move {
            this.write_now(ended.id).await;
            if let Some((transcoder, jobs)) = ended.jobs {
                end_jobs(&transcoder, &jobs).await;
            }
        });
        if let Err(err) = done.await {
            tracing::warn!("ending a session failed: {err}");
        }
    }

    /// Writes a session's position, in a task of its own as
    /// [`Self::finish`] does.
    async fn write(&self, id: Uuid) {
        let this = self.clone();
        if let Err(err) = tokio::spawn(async move { this.write_now(id).await }).await {
            tracing::warn!("writing a position failed: {err}");
        }
    }

    /// Writes a session's position, if it changed since the last write.
    async fn write_now(&self, id: Uuid) {
        let _one_at_a_time = self.inner.writing.lock().await;
        self.write_play_of(id).await;
        let (back, played) = {
            let mut state = self.state();
            let Some(session) = state.sessions.get_mut(&id).filter(|s| s.dirty) else { return };
            session.dirty = false;
            // Marked watched, back before 90 % (a seek) its position is
            // written; past it again that place goes, and nothing is written.
            let back = if session.watched && past_watched(session.position, session.duration, session.credits) {
                let Some(back) = session.back else { return };
                Some(back)
            } else {
                None
            };
            let played = PlayedTo {
                profile: session.profile,
                work: session.work,
                copy: session.copy,
                edition_key: session.edition_key.clone(),
                position: session.position,
                duration: session.duration,
                credits: session.credits,
            };
            (back, played)
        };
        let catalog = &self.inner.catalog;
        let kept = match back {
            Some(back) => catalog.finished_again(&played, back).await,
            None => catalog.played_to(&played).await,
        };
        match kept {
            Ok(Kept::Watched) => {
                if let Some(session) = self.state().sessions.get_mut(&id) {
                    (session.watched, session.back) = (true, None);
                }
            }
            Ok(_) => {
                if let Some(session) = self.state().sessions.get_mut(&id) {
                    session.back = session.watched.then_some(played.position);
                }
            }
            Err(err) => {
                tracing::warn!(session = %id, "a position can't be written: {err}");
                // Tried again with the next write.
                if let Some(session) = self.state().sessions.get_mut(&id) {
                    session.dirty = true;
                }
            }
        }
    }
}

impl Playback {
    /// Writes a session's play to History if it changed since it was last
    /// written: once it has played, and not after a session replacing it
    /// carried it on.
    async fn write_play_of(&self, id: Uuid) {
        let (now, wall) = (self.now(), self.wall_ms());
        let row = {
            let mut state = self.state();
            let Some(session) = state.sessions.get_mut(&id) else { return };
            let record = &mut session.record;
            if !record.dirty || !record.shown || record.handed || record.waits {
                // Nothing to write, now or later, until it plays.
                record.dirty = false;
                return;
            }
            let record = &session.record;
            let since = session.ended.unwrap_or(now).saturating_sub(session.last_report);
            let ended = session.ended.map(|at| wall - i64::try_from(now.saturating_sub(at).as_millis()).unwrap_or(0));
            let row = PlayRow {
                id: record.id,
                profile: session.profile,
                work: session.work,
                copy: session.copy,
                device: session.device,
                method: session.method.as_str(),
                started: record.started,
                played: record.played_at(session.state, since),
                position: session.position,
                duration: session.duration,
                finished: session.watched || past_watched(session.position, session.duration, session.credits),
                ended,
                updated: wall,
            };
            session.record.dirty = false;
            row
        };
        if let Err(err) = self.write_play(&row).await {
            tracing::warn!(session = %id, "a play can't be written to History: {err}");
            if let Some(session) = self.state().sessions.get_mut(&id) {
                session.record.dirty = true;
            }
        }
    }

    pub(crate) fn db(&self) -> &db::Db {
        &self.inner.db
    }

    pub(crate) fn context(&self) -> &Context {
        &self.inner.context
    }

    pub(crate) fn catalog(&self) -> &Catalog {
        &self.inner.catalog
    }

    pub(crate) fn connections(&self) -> &Connections {
        &self.inner.connections
    }

    pub(crate) fn transcoders(&self) -> &Transcoders {
        &self.inner.transcoders
    }

    /// The time of day, in ms since 1970.
    pub(crate) fn wall_ms(&self) -> i64 {
        self.inner.context.now_ms()
    }
}

/// Where what plays next is named from (playback.md#the-queue): the
/// credits, else [`crate::queue::NEXT_BEFORE_END_MS`] before the end;
/// never later than that, so its count has time to run.
pub(crate) fn next_from(duration: Option<i64>, credits: Option<i64>) -> Option<i64> {
    let before_end = duration.filter(|d| *d > 0)?.saturating_sub(crate::queue::NEXT_BEFORE_END_MS);
    Some(credits.map_or(before_end, |c| c.min(before_end)))
}

/// Whether `position` is past where a work counts as watched.
fn past_watched(position: i64, duration: Option<i64>, credits: Option<i64>) -> bool {
    catalog::past_watched(position, duration, credits)
}

/// Keeps why no stream started: a limit reached, which names the sessions
/// to stop, rather than a later copy's failure.
fn keep_first_limit(kept: &mut Option<PlayError>, err: PlayError) {
    if !matches!(kept, Some(PlayError::LimitReached { .. })) {
        *kept = Some(err);
    }
}

/// Whether `session` is one a new session of `who` ends: the device's
/// own, or the one it replaces, the profile's.
fn is_replaced(session: &Session, who: Who, replaces: Option<Uuid>) -> bool {
    session.profile == who.profile && (session.device == who.device || Some(session.id) == replaces)
}

/// The profile's live sessions but those a new one of `who` ends.
/// A session kept while its replacement gets ready counts as the one that
/// replaces it.
fn others(state: &State, who: Who, replaces: Option<Uuid>) -> impl Iterator<Item = &Session> {
    state.sessions.values().filter(move |s| {
        s.ended.is_none() && s.kept.is_none_or(|(by, _)| !is_live(state, by)) && !is_replaced(s, who, replaces)
    })
}

/// The live sessions through the transcoder. One kept playing while the one
/// replacing it gets ready counts as that one.
fn converting(state: &State) -> impl Iterator<Item = &Session> {
    state
        .sessions
        .values()
        .filter(|s| s.ended.is_none() && s.kept.is_none_or(|(by, _)| !is_live(state, by)) && s.method.is_stream())
}

/// How many there are, and how many of them convert video.
fn count_conversions<'a>(converting: impl Iterator<Item = &'a Session>) -> (usize, usize) {
    converting.fold((0, 0), |(streams, video), s| (streams + 1, video + usize::from(s.method.converts_video())))
}

fn is_live(state: &State, id: Uuid) -> bool {
    state.sessions.get(&id).is_some_and(|s| s.ended.is_none())
}

/// The profile's streams (playback.md#sessions), its `other` ones (Live TV
/// sessions) among them: a session a new one ends doesn't count.
fn streams_limit(
    state: &State,
    who: Who,
    replaces: Option<Uuid>,
    streams: usize,
    other: &[Uuid],
) -> Result<(), PlayError> {
    let mut own: Vec<Uuid> = others(state, who, replaces).filter(|s| s.profile == who.profile).map(|s| s.id).collect();
    own.extend(other.iter().copied());
    if own.len() >= streams {
        return Err(PlayError::LimitReached { limit: Limit::Streams, sessions: own });
    }
    Ok(())
}

/// Whether another stream of `method` fits the server's conversions,
/// `(streams, video conversions)`; a direct play counts against neither.
fn conversions_limit(
    state: &State,
    who: Who,
    replaces: Option<Uuid>,
    method: Method,
    (streams, videos): (usize, usize),
) -> Result<(), PlayError> {
    let running: Vec<&Session> = others(state, who, replaces).filter(|s| s.method.is_stream()).collect();
    let own = |video: bool| -> Vec<Uuid> {
        running
            .iter()
            .filter(|s| s.profile == who.profile && (!video || s.method.converts_video()))
            .map(|s| s.id)
            .collect()
    };
    // The narrower first: past both, only a video conversion's end makes room.
    if method.converts_video() && running.iter().filter(|s| s.method.converts_video()).count() >= videos {
        return Err(PlayError::LimitReached { limit: Limit::VideoConversions, sessions: own(true) });
    }
    if running.len() >= streams {
        return Err(PlayError::LimitReached { limit: Limit::Conversions, sessions: own(false) });
    }
    Ok(())
}

/// The live session `session`'s play came from, which still plays it,
/// `session` never having played it.
fn lender(state: &State, session: &Session) -> Option<Uuid> {
    session.record.from.filter(|_| !session.record.played_here).filter(|from| {
        state
            .sessions
            .get(from)
            .is_some_and(|old| old.ended.is_none() && old.record.handed && old.record.id == session.record.id)
    })
}

/// The live session `old` handed its play to that hasn't played it yet,
/// and may still give it back.
fn holder(state: &State, old: &Session) -> Option<Uuid> {
    state
        .sessions
        .values()
        .find(|s| {
            s.ended.is_none()
                && s.record.from == Some(old.id)
                && s.record.id == old.record.id
                && !s.record.played_here
                && !s.record.handed
                && !s.record.waits
        })
        .map(|s| s.id)
}

/// Ends a live session: its addresses answer `gone` from now on.
fn end(state: &mut State, id: Uuid, now: Duration) -> Option<Ended> {
    let session = state.sessions.get_mut(&id).filter(|s| s.ended.is_none())?;
    session.ended = Some(now);
    session.record.dirty = true;
    let session = &state.sessions[&id];
    let lender = lender(state, session);
    // The try this one handed its play to, which hasn't played it yet.
    let holder = session.record.handed.then(|| holder(state, session)).flatten();
    let handed = session.record.handed;
    match (lender, holder) {
        // A try ended by the one after it: that one carries the play on
        // from where this one had it, and this one writes nothing of it.
        (Some(lender), Some(holder)) => {
            if let Some(holder) = state.sessions.get_mut(&holder) {
                holder.record.from = Some(lender);
            }
        }
        // A try that failed while the one before played on: the play goes
        // back to that one, and this one writes nothing of it.
        (Some(lender), None) if !handed => {
            if let Some(old) = state.sessions.get_mut(&lender) {
                old.record.handed = false;
                old.record.dirty = true;
            }
            if let Some(session) = state.sessions.get_mut(&id) {
                session.record.handed = true;
            }
        }
        // Ending while the play it handed on waits on a try that hasn't
        // played (a cast sent again, still loading): it writes its own end,
        // as far as it played, and the try carries the play on only if it
        // plays.
        (None, Some(holder)) => {
            let played = session.record.played_at(session.state, now.saturating_sub(session.last_report));
            if let Some(holder) = state.sessions.get_mut(&holder) {
                holder.record.waits = true;
                holder.record.dirty = false;
                holder.record.played_ms = played;
            }
            if let Some(session) = state.sessions.get_mut(&id) {
                session.record.handed = false;
            }
        }
        _ => {}
    }
    let session = state.sessions.get_mut(&id)?;
    state.queues.left(id, now);
    let jobs = match &session.stream {
        Stream::Hls { transcoder, jobs, .. } => Some((transcoder.clone(), jobs.clone())),
        Stream::Files(_) => None,
    };
    Some(Ended { id, profile: session.profile, jobs })
}

/// Keeps with `file`'s probe what a job read of its video that the probe
/// didn't say ([`transcoder_api::JobCreated::learned`]: Rockchip's
/// details), so no job reads it again, after a restart included. `was` is
/// the probe the job was given: a scan's newer one, of a file replaced
/// meanwhile, stands.
pub(crate) async fn keep_learned(
    catalog: Catalog,
    file: Uuid,
    was: String,
    learned: Vec<transcoder_api::LearnedVideo>,
) {
    let kept = async {
        let Ok(mut media) = serde_json::from_str::<MediaInfo>(&was) else { return Ok(false) };
        if !media.learn(&learned) {
            return Ok(false);
        }
        let Ok(now) = serde_json::to_string(&media) else { return Ok(false) };
        catalog.probe_learned(file, &was, &now).await
    };
    if let Err(err) = kept.await {
        tracing::warn!(%file, "what a job read of a file can't be kept: {err}");
    }
}

async fn end_job(transcoder: &Transcoder, job: &str) {
    if let Err(err) = transcoder.delete_job(job).await {
        tracing::warn!("a stream's job can't be ended: {err}");
    }
}

/// Ends a session's jobs, together.
async fn end_jobs(transcoder: &Transcoder, jobs: &[String]) {
    futures_util::future::join_all(jobs.iter().map(|job| end_job(transcoder, job))).await;
}

/// Holds the transcoder's background work for a direct play, without
/// waiting for it.
fn hold_background(transcoder: Transcoder) {
    tokio::spawn(async move {
        if let Err(err) = transcoder.hold(HOLD_MS).await {
            tracing::debug!("the transcoder's background work can't be held: {err}");
        }
    });
}

/// The subtitles a request wants, and what the session it replaces had
/// on its copy, which that copy shows again.
struct Subtitled {
    wanted: Wanted,
    replaced: Option<Replaced>,
}

/// What a replaced session had on its copy: the subtitles it shows again,
/// and what of them was asked for by name (`Session::subtitles_asked`),
/// carried on as it was, so a track only shown isn't taken for one asked.
struct Replaced {
    copy: Uuid,
    had: Wanted,
    asked: Option<Option<i64>>,
    /// The choice its track was found for (`Session::subtitles_for`).
    liked: Option<TrackLike>,
}

/// A copy that plays here, with its decision.
struct Candidate<'a> {
    copy: &'a CopyToPlay,
    /// Its first part's probe, with the subtitle files beside it: the
    /// copy's tracks, as its menus list them.
    media: Option<MediaInfo>,
    /// The first part's decision, with the method the copy plays by: the
    /// most any part converts.
    decision: Decision,
    /// The other parts', in order, each made as the first's.
    others: Vec<PartPlan>,
    /// The copy's qualities, and the one it plays at (`None`: the
    /// Original).
    offered: Vec<Offered>,
    quality: Option<QualityId>,
    /// The server's own quality for the copy where its Original converts
    /// video, and the bitrate the Original plays at.
    original_at: Option<QualityId>,
    original_kbps: Option<u32>,
    /// The subtitles asked for by name on the copy (`Session::subtitles_asked`).
    asked: Option<Option<i64>>,
    /// The profile's choice its subtitles are found for
    /// (`Session::subtitles_for`).
    liked: Option<TrackLike>,
    /// Its subtitles drawn in are all that converts its video, or those
    /// named in its stream's playlist all that make it a stream: it's tried
    /// again without them, after every other copy.
    unburned_follows: bool,
}

/// Another part of a copy of several, as it plays.
struct PartPlan {
    media: Option<MediaInfo>,
    decision: Decision,
}

/// The copies to try, in order (playback.md#choosing-a-copy): the one
/// asked for alone; else those reachable, then those that play without
/// converting video, then the highest the device's screen shows (not
/// more), then the newest. A copy of several parts ranks by its first.
#[allow(clippy::too_many_arguments, reason = "one choice's parts")]
fn candidates<'a>(
    work: &'a WorkToPlay,
    request: &PlayRequest,
    profile: &DeviceProfile,
    converter: Converter,
    can_convert: bool,
    asking: &Asking,
    subtitled: &Subtitled,
    audio_languages: &[String],
) -> Result<Vec<Candidate<'a>>, PlayError> {
    let mut reasons = Vec::new();
    let mut reachable = false;
    let mut found = Vec::new();
    let mut unburned = Vec::new();
    for copy in work.copies.iter().filter(|c| request.copy.is_none_or(|asked| asked == c.id)) {
        if !copy.reachable() {
            continue;
        }
        reachable = true;
        let Some(part) = copy.parts.first() else { continue };
        // Each part's probe; subtitle files beside a part are its tracks too.
        let mut probes = copy.parts.iter().map(|part| crate::offered::media(part, work.original_language.as_deref()));
        let media = probes.next().flatten();
        let rest: Vec<Option<MediaInfo>> = probes.collect();
        let several = !rest.is_empty();
        // A player that plays one file at a time gets a copy of several
        // parts as a stream that joins them.
        let joined = several && !profile.part_lists;
        let video = media.as_ref().and_then(MediaInfo::video);
        let size = CopySize {
            width: video.and_then(|v| v.width).or(part.width),
            height: video.and_then(|v| v.height).or(part.height),
            bitrate: media.as_ref().and_then(|m| m.bitrate),
        };
        // What the replaced session had on its copy, a track it still
        // has; else what's asked for, or the choice. Asked for by name on
        // this copy, a retry here asks again; a choice kept, even Off,
        // isn't.
        let has = |track: i64| media.as_ref().is_some_and(|m| subtitles::tracks(m).any(|t| t.index == track));
        let (wanted, asked, liked) = match &subtitled.replaced {
            Some(r) if r.copy == copy.id && !matches!(r.had, Wanted::Track(t) if !has(t)) => {
                (&r.had, r.asked, r.liked.clone())
            }
            _ => {
                let asked = match request.subtitles {
                    SubtitlesAsked::Track(track) => Some(Some(track)),
                    SubtitlesAsked::Off => Some(None),
                    SubtitlesAsked::Unasked => None,
                };
                let liked = match &subtitled.wanted {
                    Wanted::Like(like) => Some(like.clone()),
                    _ => None,
                };
                (&subtitled.wanted, asked, liked)
            }
        };
        // A file not probed offers none: what it is isn't known. Nor does
        // one where nothing converts: no lower quality could be made.
        let offered =
            if can_convert && media.is_some() && video.is_some() { quality::offered(size) } else { Vec::new() };
        let input = Input {
            media: media.as_ref(),
            container: part.container.as_deref(),
            profile,
            audio: request.audio,
            audio_languages,
            asked: if joined { Some(Asked::Stream) } else { request.asked },
            no_copy: request.no_copy,
            converter,
            quality: None,
            subtitles: wanted,
        };
        // A copy of several parts is planned as a whole: every part decided
        // alike, and the method the most any part converts.
        let planned = |decision: Decision, quality| -> Result<(Decision, Vec<PartPlan>), NotPlayable> {
            if !several {
                return Ok((decision, Vec::new()));
            }
            let (mut lead, others) = plan_parts(copy, media.as_ref(), &rest, decision, &input, quality)?;
            // Streamed for its parts, not because the player asked.
            if request.asked != Some(Asked::Stream) && request.no_copy == NoCopy::default() {
                for reason in &mut lead.reasons {
                    if *reason == Reason::AskedStream {
                        *reason = Reason::SeveralParts;
                    }
                }
            }
            Ok((lead, others))
        };
        // At the Original first: what it plays at decides where Automatic
        // starts, and is what plays when a quality can't be made. Not
        // playable for its parts says so.
        let original = decide(&input)
            .map_err(|NotPlayable(why)| (why, joined))
            .and_then(|d| planned(d, None).map_err(|NotPlayable(why)| (why, true)));
        let original_at = original.as_ref().ok().and_then(|(d, _)| d.converted_at);
        // What the conversion gets, as its request asks (within the copy's
        // own and the decoder's), and its sound.
        let converted_kbps = original.as_ref().ok().filter(|(d, _)| d.converted_at.is_some()).and_then(|(d, _)| {
            let stream = d.stream.as_ref()?;
            Some(stream.video.as_ref()?.max_bitrate_kbps?.saturating_add(stream.sound_kbps))
        });
        let original_kbps = converted_kbps.or(size.kbps());
        // Without a transcoder no quality is made.
        let lowered = asking.on(&offered, original_kbps).filter(|_| can_convert).and_then(|q| {
            let decision = decide(&Input { quality: Some(q), ..input }).ok()?;
            let planned = planned(decision, Some(q)).ok()?;
            planned.0.method.converts_video().then_some((q, planned))
        });
        let ((decision, others), quality) = match lowered {
            Some((q, planned)) => (planned, Some(q)),
            None => match original {
                Ok(planned) => (planned, None),
                Err((why, for_parts)) => {
                    reasons.extend(why);
                    if for_parts {
                        reasons.push(Reason::SeveralParts);
                    }
                    continue;
                }
            },
        };
        // Subtitles drawn in that convert video that would play otherwise,
        // or named in a stream's playlist for a file that would play as it
        // is: the copy is tried again without them, after every other,
        // should the stream not start (a limit, the transcoder).
        let burned = decision.stream.as_ref().is_some_and(|s| s.subtitle.is_some());
        let named = decision.stream.is_some() && decision.subtitles.is_some_and(|s| s.delivery == Delivery::Beside);
        let mut unburned_follows = false;
        if (burned || named)
            && !several
            && let Ok(mut without) = decide(&Input { quality, subtitles: &Wanted::Off, ..input })
            && if burned { !without.method.converts_video() } else { without.method == Method::Direct }
        {
            without.reasons.push(Reason::SubtitlesLeftOut);
            // It plays the file as it is: at no quality of the server's, at
            // the file's own bitrate.
            let media = media.clone();
            unburned.push(Candidate {
                copy,
                media,
                decision: without,
                others: Vec::new(),
                offered: offered.clone(),
                quality: None,
                original_at: None,
                original_kbps: size.kbps(),
                asked,
                liked: liked.clone(),
                unburned_follows: false,
            });
            unburned_follows = true;
        }
        let candidate = Candidate {
            copy,
            media,
            decision,
            others,
            offered,
            quality,
            original_at,
            original_kbps,
            asked,
            liked,
            unburned_follows,
        };
        // Its shorter side, as the screen's: a portrait copy's width. Its
        // size is known only by both sides, as it's named (`CopySize::lines`):
        // one alone ranks it as a copy of unknown size.
        let lines = match (size.width, size.height) {
            (Some(width), Some(height)) if width > 0 && height > 0 => width.min(height),
            _ => 0,
        };
        found.push((candidate, lines));
    }
    if found.is_empty() {
        if !reachable {
            return Err(PlayError::Unavailable(Unplayable::Offline));
        }
        let mut unique = Vec::new();
        for reason in reasons {
            if !unique.contains(&reason) {
                unique.push(reason);
            }
        }
        return Err(PlayError::NotPlayable(unique));
    }
    // Its shorter side, whichever way it's held: a phone's screen is
    // reported upright.
    let screen = profile.screen.map(|s| s.height.min(s.width));
    // Stable: copies come newest first.
    found.sort_by_key(|(c, height)| {
        let over = screen.is_some_and(|s| *height > s);
        (c.decision.method.converts_video(), over, if over { *height } else { -*height })
    });
    Ok(found.into_iter().map(|(c, _)| c).chain(unburned).collect())
}

/// The other parts of a copy of several, each decided as the first was
/// (`lead`): at the same quality, with its tracks found by the first's
/// (`parts::same_track`); and the method the copy plays by, the most any
/// part converts. It plays as it is only where every part does and every
/// part's length is known, to place the next: else every part is a stream.
fn plan_parts(
    copy: &CopyToPlay,
    first: Option<&MediaInfo>,
    rest: &[Option<MediaInfo>],
    lead: Decision,
    input: &Input<'_>,
    quality: Option<QualityId>,
) -> Result<(Decision, Vec<PartPlan>), NotPlayable> {
    let decide_rest = |lead: &Decision, asked: Option<Asked>| -> Result<Vec<PartPlan>, NotPlayable> {
        copy.parts
            .iter()
            .skip(1)
            .zip(rest)
            .map(|(part, media)| {
                let (audio, wanted) = match (first, media) {
                    (Some(first), Some(media)) => (
                        lead.audio.and_then(|audio| parts::same_track(first, audio, media)),
                        parts::subtitles_of_part(first, lead.subtitles.map(|s| s.track), media),
                    ),
                    _ => (None, Wanted::Off),
                };
                let decision = decide(&Input {
                    media: media.as_ref(),
                    container: part.container.as_deref(),
                    audio,
                    asked,
                    quality,
                    subtitles: &wanted,
                    ..*input
                })?;
                Ok(PartPlan { media: media.clone(), decision })
            })
            .collect()
    };
    let asked = if lead.method.is_stream() { Some(Asked::Stream) } else { input.asked };
    let mut lead = lead;
    let mut others = decide_rest(&lead, asked)?;
    let lengths_known = first.and_then(|m| m.duration_ms).is_some_and(|d| d > 0)
        && rest.iter().all(|m| m.as_ref().and_then(|m| m.duration_ms).is_some_and(|d| d > 0));
    if !lead.method.is_stream() && (!lengths_known || others.iter().any(|p| p.decision.method.is_stream())) {
        lead = decide(&Input { asked: Some(Asked::Stream), quality, ..*input })?;
        others = decide_rest(&lead, Some(Asked::Stream))?;
    }
    // Joined, the parts' streams are alike: the same segments, and video
    // of one codec, copied or converted alike. Else every part's video is
    // converted, which makes them so.
    let sent = sent(first, &lead);
    if lead.method.is_stream() && others.iter().any(|p| self::sent(p.media.as_ref(), &p.decision) != sent) {
        lead = decide(&Input { asked: Some(Asked::Convert), quality, ..*input })?;
        others = decide_rest(&lead, Some(Asked::Convert))?;
        // Converted, they can still differ in range (one HDR kept, one
        // SDR): every part is then made SDR.
        let sent = self::sent(first, &lead);
        if others.iter().any(|p| self::sent(p.media.as_ref(), &p.decision) != sent) {
            let videos = std::iter::once(&mut lead.stream)
                .chain(others.iter_mut().map(|p| &mut p.decision.stream))
                .filter_map(|s| s.as_mut()?.video.as_mut());
            for video in videos {
                video.dynamic_range = OutputRange::Sdr;
            }
        }
    }
    // Their sound alike too: else every part's is converted to one format,
    // the one each would be converted to where they agree, else AAC, in as
    // few channels as the fewest, at 48 kHz. A part without sound is left
    // out of it: converting the others gives it none.
    if lead.method.is_stream() {
        let sounds: Vec<String> = std::iter::once(heard(first, &lead))
            .chain(others.iter().map(|p| heard(p.media.as_ref(), &p.decision)))
            .flatten()
            .map(|(what, rate)| format!("{what} {rate}"))
            .collect();
        if sounds.iter().any(|s| *s != sounds[0] || s.contains(UNKNOWN_SOUND)) {
            let mut parts: Vec<(Option<&MediaInfo>, &mut Decision)> = std::iter::once((first, &mut lead))
                .chain(others.iter_mut().map(|p| (p.media.as_ref(), &mut p.decision)))
                .collect();
            let converted: Vec<AudioRequest> = parts
                .iter()
                .filter_map(|(media, decision)| {
                    let stream = decision.stream.as_ref()?;
                    let request = stream.audio.as_ref()?;
                    match request.mode {
                        AudioMode::Transcode => Some(request.clone()),
                        AudioMode::Copy => {
                            let index = request.stream_index.or(decision.audio)?;
                            let source = (*media)?.streams.iter().find(|s| s.index == index)?;
                            let not_its_own = input.no_copy.audio;
                            Some(crate::decide::convert_audio(source, input.profile, stream.segments, not_its_own))
                        }
                    }
                })
                .collect();
            let codec = match converted.first().map(|r| r.codec) {
                Some(codec) if converted.iter().all(|r| r.codec == codec) => codec,
                _ => AudioCodec::Aac,
            };
            let fewest = converted.iter().filter_map(|r| r.channels).min();
            // AAC no part was converted to keeps to what the device decodes.
            let channels = match codec {
                AudioCodec::Aac => fewest.map(|n| crate::decide::aac_channels(input.profile, n)),
                _ => fewest,
            };
            for (media, decision) in &mut parts {
                let Some(stream) = decision.stream.as_mut() else { continue };
                let Some(audio) = &stream.audio else { continue };
                let stream_index = audio.stream_index.or(decision.audio);
                let made = AudioRequest {
                    stream_index,
                    mode: AudioMode::Transcode,
                    codec,
                    channels,
                    bitrate_kbps: None,
                    sample_rate: Some(JOINED_SAMPLE_RATE),
                };
                stream.set_audio(made, *media);
                if decision.method == Method::Remux {
                    decision.method = Method::Audio;
                }
                if !decision.reasons.contains(&Reason::SeveralParts) {
                    decision.reasons.push(Reason::SeveralParts);
                }
            }
        }
    }
    // Several sizes only where every part's video is the same size, each
    // part then in the first's sizes: the joined stream's renditions are
    // the first part's.
    let size = |media: Option<&MediaInfo>| media.and_then(MediaInfo::video).map(|v| (v.width, v.height));
    let same_size = others.iter().all(|p| size(p.media.as_ref()) == size(first));
    let variants = match &lead.stream {
        Some(stream) if same_size => stream.variants.clone(),
        _ => Vec::new(),
    };
    if let Some(stream) = lead.stream.as_mut() {
        stream.variants.clone_from(&variants);
    }
    for part in &mut others {
        if let Some(stream) = part.decision.stream.as_mut() {
            stream.variants.clone_from(&variants);
        }
        // What the copy plays by, and why: every part's.
        lead.method = heavier(lead.method, part.decision.method);
        lead.converted_at = lead.converted_at.or(part.decision.converted_at);
        for reason in &part.decision.reasons {
            if !lead.reasons.contains(reason) {
                lead.reasons.push(*reason);
            }
        }
    }
    Ok((lead, others))
}

/// What a part's stream sends, for parts joined to be alike: its segments,
/// and its video, whether copied and what it is: codec, profile, bit depth
/// and dynamic range (a player takes the first part's for them all);
/// `None` played as it is.
fn sent(media: Option<&MediaInfo>, decision: &Decision) -> Option<(SegmentFormat, Option<(bool, String)>)> {
    let stream = decision.stream.as_ref()?;
    let source = media.and_then(MediaInfo::video);
    let video = stream.video.as_ref().map(|v| match v.mode {
        VideoMode::Copy => (
            true,
            source.map_or_else(String::new, |s| {
                format!("{} {:?} {:?} {:?}", s.codec, s.profile, s.bit_depth, s.dynamic_range())
            }),
        ),
        // Made SDR from SDR, whatever range it's asked in.
        VideoMode::Transcode => {
            let hdr = source.is_some_and(|s| s.dynamic_range().is_hdr());
            let range = if hdr { v.dynamic_range } else { OutputRange::Sdr };
            (false, format!("{:?} {range:?}", v.codec))
        }
    });
    Some((stream.segments, video))
}

/// What [`heard`] gives a part whose sound isn't known: alike to none.
const UNKNOWN_SOUND: &str = "unknown";

/// The sample rate the sound of parts made alike is converted at.
const JOINED_SAMPLE_RATE: u32 = 48_000;

/// What a part's stream sends as sound, for parts joined to be alike, and
/// at which sample rate: copied, the source's codec, channels and rate;
/// converted, what it's converted to, at the rate the transcoder makes
/// (the source's at 44.1 or 48 kHz, else 48 kHz, unless asked); `None`
/// without.
fn heard(media: Option<&MediaInfo>, decision: &Decision) -> Option<(String, String)> {
    let request = decision.stream.as_ref()?.audio.as_ref()?;
    let index = request.stream_index.or(decision.audio);
    let source = media.and_then(|m| m.streams.iter().find(|s| Some(s.index) == index));
    Some(match request.mode {
        AudioMode::Copy => source.map_or_else(
            || (UNKNOWN_SOUND.to_owned(), UNKNOWN_SOUND.to_owned()),
            // Copied, two not known are alike, as their files are.
            |s| (format!("copied {} {:?}", s.codec, s.channels), format!("{:?}", s.sample_rate)),
        ),
        AudioMode::Transcode => {
            // Not known, it's as no other's, not even another not known:
            // the transcoder keeps a 44.1 kHz it finds.
            let rate = match (request.sample_rate, source.and_then(|s| s.sample_rate)) {
                (Some(rate), _) => i64::from(rate).to_string(),
                (None, Some(rate @ (44_100 | 48_000))) => rate.to_string(),
                (None, Some(_)) => JOINED_SAMPLE_RATE.to_string(),
                (None, None) => UNKNOWN_SOUND.to_owned(),
            };
            (format!("converted {:?} {:?}", request.codec, request.channels), rate)
        }
    })
}

/// Of two methods, the one that converts more.
fn heavier(a: Method, b: Method) -> Method {
    let rank = |m: Method| match m {
        Method::Direct => 0,
        Method::Remux => 1,
        Method::Audio => 2,
        Method::Transcode => 3,
    };
    if rank(b) > rank(a) { b } else { a }
}

/// A direct play's file name and type, by its container.
fn file_type(container: Option<&str>) -> (&'static str, &'static str) {
    match container {
        Some("mp4") => ("mp4", "video/mp4"),
        Some("m4v") => ("m4v", "video/mp4"),
        Some("mov") => ("mov", "video/quicktime"),
        Some("mkv") => ("mkv", "video/x-matroska"),
        Some("webm") => ("webm", "video/webm"),
        Some("ts") => ("ts", "video/mp2t"),
        Some("avi") => ("avi", "video/x-msvideo"),
        Some("mp3") => ("mp3", "audio/mpeg"),
        Some("flac") => ("flac", "audio/flac"),
        Some("ogg") => ("ogg", "audio/ogg"),
        _ => ("bin", "application/octet-stream"),
    }
}

/// A name a job's playlists give: `master.m3u8`, `index.m3u8`, `v1.m3u8`,
/// `12.ts`, `v1-12.m4s`, `init.mp4`… The transcoder checks it again.
fn is_job_file(name: &str) -> bool {
    let Some((stem, extension)) = name.rsplit_once('.') else { return false };
    matches!(extension, "m3u8" | "ts" | "m4s" | "mp4")
        && !stem.is_empty()
        && stem.len() <= 32
        && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// A file of a job's, from the transcoder.
async fn job_file(transcoder: &Transcoder, job: &str, file: &str) -> Result<reqwest::Response, StreamError> {
    match transcoder.job_file(job, file).await {
        Ok(response) => Ok(response),
        // The transcoder lost the job (a restart): the player asks to play
        // again from where it is.
        Err(TranscoderError::Refused { status: 404, code, .. }) if code == "job_not_found" => Err(StreamError::Gone),
        Err(TranscoderError::Refused { status: 404 | 400, .. }) => Err(StreamError::NotFound),
        Err(err) => Err(StreamError::Unavailable(err.to_string())),
    }
}

/// A transcoder's answer's body, as it comes.
fn body_of(response: reqwest::Response) -> BoxStream<'static, Result<Bytes, io::Error>> {
    Box::pin(futures_util::stream::unfold(Some(response), |response| async move {
        let mut response = response?;
        match response.chunk().await {
            Ok(Some(chunk)) => Some((Ok(chunk), Some(response))),
            Ok(None) => None,
            Err(err) => Some((Err(io::Error::other(err.without_url())), None)),
        }
    }))
}

/// A subtitle file beside a copy's file as the transcoder reads it: from
/// disk only.
async fn subtitle_file_for_transcoder(source: &dyn Source, sidecar: &str, copy: Uuid) -> Option<String> {
    let sidecar = SourcePath::new(sidecar).ok()?;
    match source.locate(&sidecar, Reader::Transcoder).await {
        Ok(Locator::Path(path)) => path.into_os_string().into_string().ok(),
        Ok(_) => None,
        // One gone since the scan (the next finds it gone), or its source
        // offline, which the play's own file says louder.
        Err(err @ (SourceError::NotFound | SourceError::Offline(_))) => {
            tracing::debug!(%copy, "a subtitle file can't be located for the transcoder: {err}");
            None
        }
        Err(err) => {
            tracing::warn!(%copy, "a subtitle file can't be located for the transcoder: {err}");
            None
        }
    }
}

/// Where the transcoder reads a file it's been located at: a path, or an
/// address of plain HTTP; `None` for the read proxy, which isn't built, as
/// no backend needs it yet.
pub(crate) fn for_transcoder(locator: Locator) -> Option<String> {
    match locator {
        Locator::Path(path) => path.into_os_string().into_string().ok(),
        Locator::Url { url, .. } if url.scheme() == "http" => Some(url.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_jobs_names_reach_the_transcoder() {
        for name in ["master.m3u8", "index.m3u8", "v1.m3u8", "12.ts", "v1-12.m4s", "init.mp4", "v2-init.mp4"] {
            assert!(is_job_file(name), "{name}");
        }
        for name in ["", "..", "../info", "a/b.ts", ".ts", "x.json", "%2e%2e.ts", "a b.ts"] {
            assert!(!is_job_file(name), "{name}");
        }
    }

    #[test]
    fn parts_copied_are_alike_only_in_codec_profile_depth_and_range() {
        let video = |profile: &str, range| MediaInfo {
            streams: vec![MediaStream {
                kind: transcoder_api::StreamKind::Video,
                codec: "hevc".into(),
                profile: Some(profile.into()),
                dynamic_range: Some(range),
                ..MediaStream::default()
            }],
            ..MediaInfo::default()
        };
        let copied = |mode| Decision {
            method: Method::Remux,
            audio: None,
            stream: Some(crate::decide::StreamPlan {
                video: Some(transcoder_api::VideoRequest { mode, ..Default::default() }),
                audio: None,
                sound_kbps: 0,
                budget: None,
                segments: SegmentFormat::Fmp4,
                variants: Vec::new(),
                subtitle: None,
            }),
            reasons: Vec::new(),
            converted_at: None,
            subtitles: None,
        };
        let hdr = video("Main 10", transcoder_api::DynamicRange::Hdr10);
        let sdr = video("Main", transcoder_api::DynamicRange::Sdr);
        let copy = copied(VideoMode::Copy);
        assert_eq!(sent(Some(&hdr), &copy), sent(Some(&hdr), &copy));
        assert_ne!(sent(Some(&hdr), &copy), sent(Some(&sdr), &copy));
        // Converted: HDR tone-mapped is SDR as SDR is, whatever range it's
        // asked in; HDR kept isn't.
        let convert = copied(VideoMode::Transcode);
        assert_eq!(sent(Some(&hdr), &convert), sent(Some(&sdr), &convert));
        let mut kept = copied(VideoMode::Transcode);
        if let Some(video) = kept.stream.as_mut().and_then(|s| s.video.as_mut()) {
            video.dynamic_range = OutputRange::Hdr10;
        }
        assert_ne!(sent(Some(&hdr), &kept), sent(Some(&sdr), &kept));
        assert_eq!(sent(Some(&sdr), &kept), sent(Some(&sdr), &convert));
        assert_ne!(sent(Some(&sdr), &copy), sent(Some(&sdr), &convert));
    }

    #[test]
    fn a_direct_plays_name_comes_from_its_container() {
        assert_eq!(file_type(Some("mkv")), ("mkv", "video/x-matroska"));
        assert_eq!(file_type(Some("../../etc")), ("bin", "application/octet-stream"));
        assert_eq!(file_type(None).0, "bin");
    }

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
