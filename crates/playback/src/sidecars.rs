//! Subtitle files beside a copy's file (scanning.md#sidecars) as tracks of
//! its own: each a stream numbered from [`FIRST_INDEX`] by its path's hash,
//! so a file keeps its number as others come and go (unless one comes
//! whose hash is the same, a chance of one in a billion), after the file's
//! embedded ones. The rest of playback chooses among them as it does among embedded
//! tracks; only reading one out or drawing it in needs its path.

use catalog::SubtitleSidecar;
use transcoder_api::{MediaInfo, MediaStream, StreamKind, is_text_subtitle_codec};

/// The first stream index of a subtitle file, as the transcoder numbers
/// them; a file has far fewer streams of its own.
pub const FIRST_INDEX: i64 = 1000;

/// How many numbers a file's path may take.
const SPAN: u64 = 1_000_000_000;

/// The stream index of each of `subtitles`, in order: by its path's hash
/// (FNV-1a, the same on every machine), the next free one where two paths
/// meet.
fn indices(subtitles: &[SubtitleSidecar]) -> Vec<i64> {
    let mut taken: Vec<i64> = Vec::with_capacity(subtitles.len());
    let mut sorted: Vec<(usize, &str)> = subtitles.iter().map(|s| s.path.as_str()).enumerate().collect();
    // Who yields where two meet doesn't hang on the order kept.
    sorted.sort_by(|a, b| a.1.cmp(b.1));
    let mut by_place = vec![0_i64; subtitles.len()];
    for (place, path) in sorted {
        let hash =
            path.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        let mut index = FIRST_INDEX + i64::try_from(hash % SPAN).unwrap_or_default();
        while taken.contains(&index) {
            index = FIRST_INDEX + (index - FIRST_INDEX + 1) % i64::try_from(SPAN).unwrap_or(i64::MAX);
        }
        taken.push(index);
        by_place[place] = index;
    }
    by_place
}

/// `media` with the subtitle files beside its file as tracks.
pub fn join(media: &mut MediaInfo, subtitles: &[SubtitleSidecar]) {
    for (file, index) in subtitles.iter().zip(indices(subtitles)) {
        // A name's `sdh` is a title's, as a file's tracks say it.
        let title = match (&file.title, file.hearing_impaired) {
            (Some(title), true) => Some(format!("{title} SDH")),
            (None, true) => Some("SDH".to_owned()),
            (title, false) => title.clone(),
        };
        media.streams.push(MediaStream {
            index,
            kind: StreamKind::Subtitle,
            codec: file.codec.clone(),
            language: file.language.clone(),
            title,
            forced: file.forced,
            default: file.default,
            hearing_impaired: file.hearing_impaired,
            text_based: Some(is_text_subtitle_codec(&file.codec)),
            external: true,
            ..MediaStream::default()
        });
    }
}

/// `media` as the file has it, for the transcoder: without the subtitle
/// files beside it.
pub fn without(media: &MediaInfo) -> MediaInfo {
    let mut media = media.clone();
    media.streams.retain(|s| !s.external);
    media
}

/// The path, in its location, of the subtitle file that's track `index`;
/// `None` for a track of the file's own.
pub fn path_of(subtitles: &[SubtitleSidecar], index: i64) -> Option<&str> {
    if index < FIRST_INDEX {
        return None;
    }
    subtitles.iter().zip(indices(subtitles)).find(|(_, i)| *i == index).map(|(s, _)| s.path.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subtitles::{self, Wanted};

    fn sidecar(path: &str, language: &str, codec: &str) -> SubtitleSidecar {
        SubtitleSidecar {
            path: path.into(),
            language: Some(language.into()).filter(|l: &String| !l.is_empty()),
            codec: codec.into(),
            ..SubtitleSidecar::default()
        }
    }

    #[test]
    fn files_beside_join_the_files_tracks() {
        let embedded = MediaStream {
            index: 2,
            kind: StreamKind::Subtitle,
            codec: "subrip".into(),
            language: Some("eng".into()),
            ..MediaStream::default()
        };
        let mut media = MediaInfo { streams: vec![embedded], ..MediaInfo::default() };
        let mut sdh = sidecar("Heat/Heat.en.sdh.srt", "en", "subrip");
        sdh.hearing_impaired = true;
        let files = [sidecar("Heat/Heat.fr.forced.sup", "fr", "hdmv_pgs_subtitle"), sdh];
        join(&mut media, &files);
        let tracks: Vec<i64> = subtitles::tracks(&media).map(|t| t.index).collect();
        assert_eq!(tracks.len(), 3);
        assert!(tracks[0] == 2 && tracks[1] >= FIRST_INDEX && tracks[2] >= FIRST_INDEX && tracks[1] != tracks[2]);
        assert!(!subtitles::is_text(&media.streams[1]), "PGS is pictures");
        assert!(subtitles::is_hearing_impaired(&media.streams[2]));
        assert_eq!(path_of(&files, tracks[2]), Some("Heat/Heat.en.sdh.srt"));
        assert_eq!(path_of(&files, 2), None, "the file's own");
        let chosen = subtitles::choose(&media, &Wanted::Track(tracks[1]), None).map(|t| t.index);
        assert_eq!(chosen, Some(tracks[1]));
        assert_eq!(without(&media).streams.len(), 1);

        // Another file coming leaves each its number.
        let more = [sidecar("Heat/Heat.de.srt", "de", "subrip"), files[0].clone(), files[1].clone()];
        assert_eq!(indices(&more)[1..], [tracks[1], tracks[2]]);
    }
}
