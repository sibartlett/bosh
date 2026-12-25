//! Why a copy plays as it does (playback.md#how-a-copy-plays): what
//! [`crate::decide`] says beside its decision.

/// Why it plays as it does, as keys a client translates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reason {
    /// The device doesn't play the container.
    Container,
    VideoCodec,
    VideoProfile,
    VideoSize,
    FrameRate,
    BitDepth,
    VideoLevel,
    VideoBitrate,
    /// The device doesn't show the video's HDR: it's tone mapped.
    DynamicRange,
    /// The device doesn't play the audio's codec.
    AudioCodec,
    /// It decodes the audio's codec, with fewer channels than the track has
    /// ([`crate::profile::DeviceProfile::decoded_channels`]).
    AudioChannels,
    /// The audio chosen isn't the file's default, and the device doesn't
    /// switch tracks itself.
    AudioTrack,
    /// The file hasn't been probed yet.
    NotProbed,
    /// The copy is several files, joined into one stream; or its parts'
    /// video is converted, so they stream alike.
    SeveralParts,
    /// The device plays no HLS, and the file doesn't play as it is.
    NoStreams,
    /// The player asked for the file as it is.
    AskedDirect,
    /// The player asked for a stream.
    AskedStream,
    /// A quality below the copy was chosen.
    Quality,
    /// Automatic lowered the quality for the connection.
    LoweredNetwork,
    /// Automatic lowered the quality for the device, which fell behind.
    LoweredDevice,
    /// Automatic started below the Original at what this network carried
    /// last time (its memory), away from home, and hasn't stepped since.
    StartedNetwork,
    /// The subtitles are pictures the device doesn't show: they're drawn
    /// into the video.
    SubtitlePictures,
    /// The device shows neither the subtitles' format nor WebVTT: they're
    /// drawn into the video.
    SubtitleFormat,
    /// The subtitles chosen can't be shown here (the transcoder can't
    /// draw them in, or the file plays as it is): it plays without.
    SubtitlesLeftOut,
    /// The copy asked for is offline or out of reach: another plays.
    CopyUnreachable,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Container => "container",
            Self::VideoCodec => "video_codec",
            Self::VideoProfile => "video_profile",
            Self::VideoSize => "video_size",
            Self::FrameRate => "frame_rate",
            Self::BitDepth => "bit_depth",
            Self::VideoLevel => "video_level",
            Self::VideoBitrate => "video_bitrate",
            Self::DynamicRange => "dynamic_range",
            Self::AudioCodec => "audio_codec",
            Self::AudioChannels => "audio_channels",
            Self::AudioTrack => "audio_track",
            Self::NotProbed => "not_probed",
            Self::SeveralParts => "several_parts",
            Self::NoStreams => "no_streams",
            Self::AskedDirect => "asked_direct",
            Self::AskedStream => "asked_stream",
            Self::Quality => "quality",
            Self::LoweredNetwork => "lowered_network",
            Self::StartedNetwork => "started_network",
            Self::LoweredDevice => "lowered_device",
            Self::SubtitlePictures => "subtitle_pictures",
            Self::SubtitleFormat => "subtitle_format",
            Self::SubtitlesLeftOut => "subtitles_left_out",
            Self::CopyUnreachable => "copy_unreachable",
        }
    }
}
