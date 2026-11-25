//! Playback ([playback.md](../../../specs/playback.md)): device profiles,
//! decisions, sessions and Automatic quality, over the transcoder.
//!
//! So far, its foundation: speaking to the transcoder
//! ([`transcoder`], playback.md#the-transcoder), running the managed one
//! beside the server ([`managed`], ops.md#what-runs), and probing scanned
//! files with it so the catalog has what playback decides by ([`probe`],
//! scanning.md#reading-a-file). Device profiles, decisions, sessions and
//! streams follow.

pub mod managed;
pub mod probe;
pub mod transcoder;

pub use managed::{LogSink, Managed};
pub use probe::{EVERY_LOCATION, PROBE, PROBE_EVERY, ProbeError, ProbeRun, Prober};
pub use transcoder::{Transcoder, TranscoderError, Transcoders};
