//! Playback ([playback.md](../../../specs/playback.md)): device profiles,
//! decisions, sessions and Automatic quality, over the transcoder.
//!
//! So far: speaking to the transcoder ([`transcoder`],
//! playback.md#the-transcoder), running the managed one beside the server
//! ([`managed`], ops.md#what-runs), probing scanned files with it so the
//! catalog has what playback decides by ([`probe`],
//! scanning.md#reading-a-file), device profiles ([`profile`]), the
//! decision ([`decide`]) at a quality ([`quality`]), sessions with their
//! streams and progress ([`sessions`]), and Automatic quality
//! ([`automatic`]) with the network's memory ([`network`]), and the
//! subtitles chosen and how they show ([`subtitles`]), with the tracks'
//! languages compared alike ([`language`]), and copies of several parts
//! played as one ([`parts`]), and each session's queue with autoplay
//! ([`queue`], playback.md#the-queue); and for Activity, History's plays
//! ([`history`]) and the server's numbers ([`machine`]).

pub mod automatic;
mod choices;
pub mod decide;
pub mod downloads;
pub mod groups;
pub mod history;
mod limits_changes;
pub mod live;
pub mod machine;
pub mod managed;
pub mod network;
pub mod offered;
pub mod original;
pub mod output;
pub mod parts;
pub mod previews;
pub mod probe;
pub mod profile;
pub mod quality;
pub mod queue;
mod reason;
pub mod sessions;
pub mod settings;
pub mod sidecars;
pub mod subtitled;
pub mod subtitles;
pub mod traffic;
pub mod transcoder;

pub use automatic::{Downloaded, Lowered, Measures, Wait};
pub use catalog::language;
pub use decide::{Asked, Delivery, Method, NoCopy};
pub use downloads::Downloads;
pub use history::{DeviceAbout, DeviceKind, HistoryChoices, HistoryFilter, HistoryPage, Keep, KeptOut, Play, Pruned};
pub use limits_changes::{LimitsChange, LimitsChanging};
pub use live::{
    Client, ClientKind, Live, LiveChange, STOP_MESSAGE_AT_MOST, Source, SourceAudio, SourceVideo, StopNote,
    clean_message,
};
pub use machine::{Machine, Range, Sample, SystemMeasure};
pub use managed::{LogSink, Managed};
pub use output::{AudioOut, StreamOut, VideoOut};
pub use previews::{Previews, PreviewsError};
pub use probe::{EVERY_LOCATION, PROBE, PROBE_EVERY, ProbeError, ProbeRun, Prober};
pub use profile::DeviceProfile;
pub use quality::{Offered, Quality, QualityId};
pub use queue::{
    ADD_AT_MOST, AUTOPLAY_COUNT_S, AddedBy, At, Autoplay, Changer, Entry, EntryKind, HeldBy, Moving, Place,
    QUEUE_AT_MOST, QueueError, QueueKind, QueueListener, QueueSummary, QueueUndo, QueueView, Queued, SourceKind,
    SourceRef, SourceView, TakenOut, ToFollow, WhatsNext,
};
pub use reason::Reason;
pub use sessions::{
    Change, Cut, Limit, LimitsNow, OtherStreams, PlayError, PlayLimits, PlayRequest, PlayState, Playback, Played,
    PlayedPart, PlayedQuality, PlayedSubtitles, PlayingSource, Report, Reported, SUBTITLES_FILE, SentTo, StreamAnswer,
    StreamError, StreamsCount, SubtitleTrack, SubtitlesAsked, SubtitlesAt, SubtitlesRead, Unplayable, Who,
    preview_sheet,
};
pub use settings::{PictureSubtitles, Settings, SettingsError};
pub use traffic::Traffic;
pub use transcoder::{Transcoder, TranscoderError, Transcoders};
