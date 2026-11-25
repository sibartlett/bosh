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
//! ([`automatic`]) with the network's memory ([`network`]). Subtitles
//! follow.

pub mod automatic;
mod choices;
pub mod decide;
pub mod managed;
pub mod network;
pub mod probe;
pub mod profile;
pub mod quality;
pub mod sessions;
pub mod transcoder;

pub use automatic::{Downloaded, Lowered, Measures, Wait};
pub use decide::{Asked, Method, Reason};
pub use managed::{LogSink, Managed};
pub use probe::{EVERY_LOCATION, PROBE, PROBE_EVERY, ProbeError, ProbeRun, Prober};
pub use profile::DeviceProfile;
pub use quality::{Offered, Quality, QualityId};
pub use sessions::{
    Change, Limit, PlayError, PlayRequest, PlayState, Playback, Played, PlayedQuality, Report, Reported, StreamAnswer,
    StreamError, Who,
};
pub use transcoder::{Transcoder, TranscoderError, Transcoders};
