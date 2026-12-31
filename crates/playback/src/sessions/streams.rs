//! What a stream's address answers (playback.md#streams): a session's
//! files, or its transcoder jobs' playlists and segments, those of a copy
//! of several parts joined.

use std::io;
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};

use bytes::Bytes;
use futures_util::stream::BoxStream;

use super::ending::end_job;
use super::previews::sheet_named;
use super::{Cut, FilePart, Made, Playback, Remake, SUBTITLES_FILE, Stream, StreamAnswer, StreamError};
use crate::decide::Delivery;
use crate::parts;
use crate::transcoder::{Transcoder, TranscoderError};

/// A stream that joins its parts' jobs, as a request for one of its files
/// finds it.
struct Joined<'a> {
    sizes: Option<String>,
    reader: uuid::Uuid,
    transcoder: &'a Transcoder,
    jobs: &'a [String],
    remake: &'a Arc<Remake>,
}

impl Playback {
    /// What a stream's address answers: the session's files, or a playlist
    /// or segment of its transcoder jobs. `file` is checked: a direct play
    /// answers only its files' names, a stream only names a job's playlists
    /// give, and a copy of several parts only those of its joined
    /// playlists.
    pub async fn stream(&self, key: &str, file: &str) -> Result<StreamAnswer, StreamError> {
        let (stream, subtitles, parts, cut, reader) = {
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
            (session.stream.clone(), session.subtitles, session.parts.clone(), Cut::of(&session.cut), session.id)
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
            Stream::Hls { transcoder, variants, remake } => {
                if !is_job_file(file) {
                    return Err(StreamError::NotFound);
                }
                // The transcoder restarted, at a new address: its jobs went
                // with it, and the player asks to play again.
                if !self.current_transcoder(&transcoder) {
                    return Err(StreamError::Gone);
                }
                let jobs = remake.jobs.lock().unwrap_or_else(PoisonError::into_inner).clone();
                if jobs.is_empty() {
                    return Err(StreamError::Gone);
                }
                let sizes = self.select_size(reader, file, variants)?;
                let joined = Joined { sizes, reader, transcoder: &transcoder, jobs: &jobs, remake: &remake };
                let answer = if let [job] = jobs.as_slice() {
                    job_file(&joined, job, file).await.map(hls)
                } else {
                    self.joined(&joined, variants, file).await
                };
                if matches!(answer, Err(StreamError::Gone)) {
                    remake.failed.store(true, Ordering::Release);
                    if jobs.len() == 1 {
                        remake.lost.store(true, Ordering::Release);
                    } else {
                        remake.check_lost(&transcoder).await;
                    }
                }
                // A canceled fetch may have waited for another player's
                // seek. Recheck its own session before sending any bytes.
                if !super::is_live(&self.state(), reader) {
                    return Err(StreamError::Gone);
                }
                match answer? {
                    StreamAnswer::Hls { content_type, length, body } => {
                        Ok(StreamAnswer::Hls { content_type, length, body: cut.guard(body) })
                    }
                    other => Ok(other),
                }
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
            return Ok(hls(response));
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
        let response = match job_file(joined, job, file).await {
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
        match job_file(joined, job, file).await {
            Err(StreamError::Gone) => {}
            answer => return answer,
        }
        // Finish the POST and account for its result even if this reader
        // cancels. The last consumer empties jobs under the same lock.
        let remake = joined.remake.clone();
        let transcoder = joined.transcoder.clone();
        let old = job.clone();
        let request = context::RequestId::current().unwrap_or_else(|| self.context().new_request_id());
        let made = tokio::spawn(request.scope(async move { remake.replace(&transcoder, index, &old).await }))
            .await
            .map_err(|_| StreamError::Gone)??;
        job_file(joined, &made, file).await
    }
}

impl Remake {
    // An external restart can lose every part without changing the URL.
    // Serialize with replacement so a surviving part still counts.
    async fn check_lost(&self, transcoder: &Transcoder) {
        let _exclusive = self.refused.lock().await;
        let jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner).clone();
        for job in jobs {
            if !matches!(transcoder.touch_job(&job).await,
                Err(TranscoderError::Refused { status: 404, code, .. }) if code == "job_not_found")
            {
                return;
            }
        }
        self.lost.store(true, Ordering::Release);
    }

    async fn replace(&self, transcoder: &Transcoder, index: usize, old: &str) -> Result<String, StreamError> {
        let Some((request, was)) = self.parts.get().and_then(|parts| parts.get(index)).and_then(Option::as_ref) else {
            return Err(StreamError::Gone);
        };
        // Only one request may remake an expired part at a time.
        let mut refused = self.refused.lock().await;
        if self.lost.load(Ordering::Acquire) || refused.contains(&index) {
            return Err(StreamError::Gone);
        }
        let current =
            self.jobs.lock().unwrap_or_else(PoisonError::into_inner).get(index).cloned().ok_or(StreamError::Gone)?;
        if current != old {
            return Ok(current);
        }
        let created = transcoder.create_job(request).await.map_err(|err| {
            tracing::warn!("a part's expired job can't be made again: {err}");
            StreamError::Gone
        })?;
        if Made::of(&created) != *was {
            // A different layout cannot satisfy the existing playlists.
            tracing::warn!(part = index, "a remade part no longer matches its playlist");
            refused.push(index);
        } else if let Some(job) = self.jobs.lock().unwrap_or_else(PoisonError::into_inner).get_mut(index) {
            job.clone_from(&created.id);
            return Ok(created.id);
        }
        end_job(transcoder, &created.id).await;
        Err(StreamError::Gone)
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

fn hls(response: reqwest::Response) -> StreamAnswer {
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_owned();
    StreamAnswer::Hls { content_type, length: response.content_length(), body: body_of(response) }
}

/// A file of a job's, from the transcoder.
async fn job_file(joined: &Joined<'_>, job: &str, file: &str) -> Result<reqwest::Response, StreamError> {
    match joined.transcoder.job_file(job, file, joined.reader, joined.sizes.as_deref()).await {
        Ok(response) => Ok(response),
        // The transcoder lost the job (a restart): the player asks to play
        // again from where it is.
        Err(TranscoderError::Refused { status: 404, code, .. }) if code == "job_not_found" => Err(StreamError::Gone),
        Err(TranscoderError::Refused { status: 404 | 400, .. }) => Err(StreamError::NotFound),
        Err(err) => {
            // A busy slot, a timeout and a seek past the picture are
            // request errors. Only a failed encoder rules out new joins.
            if matches!(&err, TranscoderError::Refused { code, .. } if code == "ffmpeg_failed") {
                joined.remake.failed.store(true, Ordering::Release);
            }
            Err(StreamError::Unavailable(err.to_string()))
        }
    }
}

/// A transcoder's answer's body, as it comes.
pub(super) fn body_of(response: reqwest::Response) -> BoxStream<'static, Result<Bytes, io::Error>> {
    Box::pin(futures_util::stream::unfold(Some(response), |response| async move {
        let mut response = response?;
        match response.chunk().await {
            Ok(Some(chunk)) => Some((Ok(chunk), Some(response))),
            Ok(None) => None,
            Err(err) => Some((Err(io::Error::other(err.without_url())), None)),
        }
    }))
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
}
