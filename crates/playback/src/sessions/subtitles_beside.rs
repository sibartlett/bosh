//! A session's text subtitles beside its stream (playback.md#subtitles),
//! as WebVTT from the transcoder: all at once, or read on as they come,
//! with those of a copy of several parts joined.

use std::io;

use bytes::Bytes;
use futures_util::stream::BoxStream;
use transcoder_api::{SUBTITLES_AFTER_HEADER, SUBTITLES_COMPLETE_HEADER, SubtitleRequest};

use super::streams::body_of;
use super::{Playback, SessionPart, StreamAnswer, StreamError, SubtitlesAt, SubtitlesRead};
use crate::decide::Delivery;
use crate::parts;
use crate::sidecars;
use crate::transcoder::TranscoderError;

/// The most of a part's subtitles read at once: the rest are read next
/// time.
const SUBTITLES_READ_AT_MOST: usize = 16 * 1024 * 1024;

impl Playback {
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
    /// its stream when asked ([`super::Played::beside`]), by stream index, shown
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
    pub(super) async fn part_subtitles(&self, part: &SessionPart) -> Result<StreamAnswer, StreamError> {
        let response = self.subtitles_of(part, 0).await?;
        // Without the header, the whole track: an answer not `partial`.
        let complete = response.headers().get(SUBTITLES_COMPLETE_HEADER).is_none_or(|v| v.as_bytes() != b"0");
        let length = response.content_length();
        Ok(StreamAnswer::Subtitles { length, complete, body: body_of(response) })
    }

    /// The subtitles beside the stream of a copy of several parts: each
    /// part's, moved to where it starts. Complete once every part's is; a
    /// part without them (none like the first's) has none.
    pub(super) async fn joined_subtitles(&self, parts: &[SessionPart]) -> Result<StreamAnswer, StreamError> {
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
}
