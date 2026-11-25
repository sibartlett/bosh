//! Playback ([playback.md](../../../specs/playback.md)): device profiles,
//! decisions, sessions and Automatic quality, over the transcoder.
//!
//! So far: speaking to the transcoder ([`transcoder`],
//! playback.md#the-transcoder), running the managed one beside the server
//! ([`managed`], ops.md#what-runs), probing scanned files with it so the
//! catalog has what playback decides by ([`probe`],
//! scanning.md#reading-a-file), device profiles ([`profile`]), the
//! decision ([`decide`]), and sessions with their streams and progress
//! ([`sessions`]). Automatic quality, several sizes and subtitles follow.

pub mod decide;
pub mod managed;
pub mod probe;
pub mod profile;
pub mod sessions;
pub mod transcoder;

pub use decide::{Asked, Method, Reason};
pub use managed::{LogSink, Managed};
pub use probe::{EVERY_LOCATION, PROBE, PROBE_EVERY, ProbeError, ProbeRun, Prober};
pub use profile::DeviceProfile;
pub use sessions::{
    Limit, PlayError, PlayRequest, PlayState, Playback, Played, Report, StreamAnswer, StreamError, Who,
};
pub use transcoder::{Transcoder, TranscoderError, Transcoders};
