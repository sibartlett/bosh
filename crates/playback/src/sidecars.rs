//! Subtitle files beside a copy's file (scanning.md#sidecars) as tracks of
//! its own: each a stream numbered from [`FIRST_INDEX`], in the order the
//! scan keeps them, after the file's embedded ones. The rest of playback
//! chooses among them as it does among embedded tracks; only reading one
//! out or drawing it in needs its path.

use catalog::SubtitleSidecar;
use transcoder_api::{MediaInfo, MediaStream, StreamKind, is_text_subtitle_codec};

/// The first stream index of a subtitle file, as the transcoder numbers
/// them; a file has far fewer streams of its own.
pub const FIRST_INDEX: i64 = 1000;

/// `media` with the subtitle files beside its file as tracks.
pub fn join(media: &mut MediaInfo, subtitles: &[SubtitleSidecar]) {
    for (n, file) in subtitles.iter().enumerate() {
        let Ok(n) = i64::try_from(n) else { break };
        // A name's `sdh` is a title's, as a file's tracks say it.
        let title = match (&file.title, file.hearing_impaired) {
            (Some(title), true) => Some(format!("{title} SDH")),
            (None, true) => Some("SDH".to_owned()),
            (title, false) => title.clone(),
        };
        media.streams.push(MediaStream {
            index: FIRST_INDEX + n,
            kind: StreamKind::Subtitle,
            codec: file.codec.clone(),
            language: file.language.clone(),
            title,
            forced: file.forced,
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
    let n = usize::try_from(index.checked_sub(FIRST_INDEX)?).ok()?;
    subtitles.get(n).map(|s| s.path.as_str())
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
        assert_eq!(tracks, [2, 1000, 1001]);
        assert!(!subtitles::is_text(&media.streams[1]), "PGS is pictures");
        assert!(subtitles::is_hearing_impaired(&media.streams[2]));
        assert_eq!(path_of(&files, 1001), Some("Heat/Heat.en.sdh.srt"));
        assert_eq!(path_of(&files, 2), None, "the file's own");
        assert_eq!(path_of(&files, 1002), None);
        let chosen = subtitles::choose(&media, &Wanted::Track(1000), None).map(|t| t.index);
        assert_eq!(chosen, Some(1000));
        assert_eq!(without(&media).streams.len(), 1);
    }
}
