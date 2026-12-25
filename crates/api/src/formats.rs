//! What a work's copies hold, summed up for its page's Picture and sound
//! ([web.md](../../../specs/web.md#a-works-page)).

use serde::Serialize;
use utoipa::ToSchema;

/// What copies hold, each different picture and sound once: a work's
/// own copies', or a show's episodes' copies' in the libraries the profile
/// sees. Its page's Picture and sound (web.md#a-works-page).
#[derive(Serialize, ToSchema, Default, Debug, PartialEq, Eq)]
pub struct FormatsInfo {
    /// Their pictures' sizes and dynamic ranges, as read.
    pub pictures: Vec<PictureFormatInfo>,
    /// Their main audio's languages and channels: neither commentary nor
    /// an audio description. The original first (what the file marks, else
    /// what's in the work's original language), then what plays by
    /// default; then a work's copies newest first, each by place in the
    /// file, and a show's by place in the file, the newest copy's first.
    pub audio: Vec<AudioFormatInfo>,
    /// Whether any has an audio description.
    pub audio_description: bool,
}

/// A copy's picture: its size and dynamic range.
#[derive(Serialize, ToSchema, Debug, PartialEq, Eq)]
pub struct PictureFormatInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<i64>,
    /// `sdr`, `hdr10`, `hdr10plus`, `hlg` or `dolby_vision`, once read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dynamic_range: Option<String>,
}

impl From<&playback::offered::Offer> for PictureFormatInfo {
    fn from(offer: &playback::offered::Offer) -> Self {
        Self { width: offer.width, height: offer.height, dynamic_range: offer.dynamic_range.clone() }
    }
}

impl From<catalog::PictureFormat> for PictureFormatInfo {
    fn from(picture: catalog::PictureFormat) -> Self {
        Self { width: picture.width, height: picture.height, dynamic_range: picture.dynamic_range }
    }
}

/// A main audio track's language and channels.
#[derive(Serialize, ToSchema, Debug, PartialEq, Eq)]
pub struct AudioFormatInfo {
    /// As the file names it (`eng`, `fre`…); null when undetermined.
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<i64>,
}

impl FormatsInfo {
    /// `pictures` and `tracks` summed up: each picture that says anything
    /// once, in the order given; each main track's language and channels
    /// once, the main language first (the original, then what plays by
    /// default, then in the order given); and whether any
    /// track is an audio description.
    fn of<'a>(
        pictures: impl IntoIterator<Item = PictureFormatInfo>,
        tracks: impl IntoIterator<Item = &'a playback::offered::AudioTrack>,
    ) -> Self {
        let mut tracks: Vec<_> = tracks.into_iter().collect();
        tracks.sort_by_key(|t| (!t.original, !t.default));
        let mut info = Self::default();
        for picture in pictures {
            let read = picture.width.is_some() || picture.height.is_some() || picture.dynamic_range.is_some();
            if read && !info.pictures.contains(&picture) {
                info.pictures.push(picture);
            }
        }
        for track in tracks {
            if track.audio_description {
                info.audio_description = true;
            } else if !track.commentary {
                let audio = AudioFormatInfo { language: track.language.clone(), channels: track.channels };
                if !info.audio.contains(&audio) {
                    info.audio.push(audio);
                }
            }
        }
        info
    }

    /// A work's copies', newest first, each track as the copy offers it.
    pub fn of_copies(offers: &[playback::offered::Offer]) -> Self {
        Self::of(offers.iter().map(PictureFormatInfo::from), offers.iter().flat_map(|o| &o.audio))
    }

    /// A show's ([`catalog::Catalog::show_formats`]): each audio stream
    /// read as a copy's own are ([`playback::offered::audio_track`]), as
    /// original where its file marks none and it's in the show's
    /// `original_language` ([`playback::original::in_original_language`]),
    /// by their place in the file. A stream that isn't read as one is left
    /// out.
    pub fn of_show(formats: catalog::ShowFormats, original_language: Option<&str>) -> Self {
        let mut streams: Vec<transcoder_api::MediaStream> = formats
            .audio
            .iter()
            .filter_map(|audio| {
                let mut s: transcoder_api::MediaStream = serde_json::from_str(&audio.stream).ok()?;
                if !audio.file_marks {
                    s.original = playback::original::in_original_language(&s, original_language);
                }
                Some(s)
            })
            .collect();
        streams.sort_by_key(|s| s.index);
        let tracks: Vec<_> = streams.iter().map(playback::offered::audio_track).collect();
        Self::of(formats.pictures.into_iter().map(PictureFormatInfo::from), &tracks)
    }
}
