//! A playback session owns one share of a conversion. Only starts and
//! live sessions hold shares. A stream key, an HTTP response or a saved
//! progress record must never keep FFmpeg running.

use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError, Weak};

use tokio::sync::watch;
use transcoder_api::{JobCreated, JobRequest};
use uuid::Uuid;

use super::counts::conversions_limit;
use super::ending::end_jobs;
use super::starting::NotStarted;
use super::synchronized::Binding;
use super::{Limit, Method, PlayError, Playback, Remake, State, Transcoder, Unplayable, Who};
use crate::transcoder::TranscoderError;

pub(super) struct Entry {
    scope: Option<(Uuid, u64)>,
    pub conversion: Weak<Conversion>,
}

pub(super) struct Conversion {
    pub transcoder: Transcoder,
    pub method: Method,
    work: Uuid,
    copy: Uuid,
    files: Vec<(Uuid, i64)>,
    pub requests: Vec<JobRequest>,
    ready: watch::Receiver<Option<Result<Arc<Vec<JobCreated>>, Failure>>>,
    pub remake: Arc<Remake>,
}

#[derive(Clone, Copy)]
enum Failure {
    Copy,
    Busy,
}

impl State {
    // A solo browser or AirPlay stream can become the first player of
    // a group, or return to playing alone if the attachment fails.
    pub(super) fn conversion_group(&mut self, id: Uuid, scope: Option<(Uuid, u64)>) {
        let Some(c) = self.sessions.get(&id).and_then(|s| s.conversion.as_ref()) else { return };
        if let Some(entry) = self.conversions.iter_mut().find(|e| e.conversion.ptr_eq(&Arc::downgrade(c))) {
            entry.scope = scope;
        }
    }
}

impl Playback {
    pub(super) fn current_transcoder(&self, transcoder: &Transcoder) -> bool {
        self.inner.transcoders.current().is_some_and(|now| now.same_as(transcoder))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn conversion(
        &self,
        who: Who,
        replaces: Option<Uuid>,
        binding: Option<Binding>,
        work: Uuid,
        copy: &catalog::CopyToPlay,
        method: Method,
        transcoder: Transcoder,
        requests: Vec<JobRequest>,
        starting: Option<(usize, i64)>,
    ) -> Result<Arc<Conversion>, PlayError> {
        let settings = self.settings();
        if method.converts_video() && !settings.convert_video {
            return Err(PlayError::LimitReached { limit: Limit::NoVideoConversion, sessions: Vec::new() });
        }
        let files = copy.parts.iter().map(|p| (p.file, p.size)).collect::<Vec<_>>();
        let limits = self.conversion_limits_with(settings);
        let mut state = self.state();
        // An older start may finish locating its input after a restart.
        // It must never invalidate work on the new transcoder.
        if !self.current_transcoder(&transcoder) {
            return Err(PlayError::Gone);
        }
        state.conversions.retain(|e| {
            e.conversion.upgrade().is_some_and(|c| {
                // A managed restart loses every job at the old endpoint.
                if !c.transcoder.same_as(&transcoder) {
                    c.remake.lost.store(true, Ordering::Release);
                }
                !c.lost()
            })
        });
        let scope = match binding {
            Some(b) => Some((b.group, state.slots.get(&b.ticket).ok_or(PlayError::Gone)?.occurrence)),
            None => None,
        };
        // Compare the actual wire plans, including the locator, probe,
        // sound, burn-in, segment format and complete rendition ladder.
        // A start offset only primes the encoder. All players get the
        // same VOD timeline and may request any segment on it.
        if scope.is_some()
            && method.converts_video()
            && let Some(c) =
                state.conversions.iter().filter(|e| e.scope == scope).filter_map(|e| e.conversion.upgrade()).find(|c| {
                    c.work == work
                        && c.copy == copy.id
                        && c.files == files
                        && c.method == method
                        && !c.remake.failed.load(Ordering::Acquire)
                        && c.requests == requests
                })
        {
            return Ok(c);
        }
        if let Some(limits) = limits {
            conversions_limit(&state, who, replaces, method, limits, None)?;
        }
        let (send, ready) = watch::channel(None);
        let conversion = Arc::new(Conversion {
            transcoder,
            method,
            work,
            copy: copy.id,
            files,
            requests,
            ready,
            remake: Arc::default(),
        });
        state.conversions.push(Entry { scope, conversion: Arc::downgrade(&conversion) });
        // Finish a POST even if its first caller disappears. Its answer
        // contains the only id with which we can delete the job.
        let worker = conversion.clone();
        let request = context::RequestId::current().unwrap_or_else(|| self.context().new_request_id());
        tokio::spawn(request.scope(async move {
            let result = worker.create(starting).await;
            send.send_replace(Some(result.map(Arc::new)));
        }));
        Ok(conversion)
    }
}

impl Conversion {
    pub fn lost(&self) -> bool {
        self.remake.lost.load(Ordering::Acquire)
    }

    // A planned copy can fall back to encoding if keyframes are missing.
    pub fn video(&self) -> bool {
        self.method.converts_video()
            || self.ready.borrow().as_ref().is_some_and(|r| {
                r.as_ref().is_ok_and(|parts| {
                    parts
                        .iter()
                        .any(|p| p.video.as_ref().is_some_and(|v| v.mode == transcoder_api::VideoMode::Transcode))
                })
            })
    }

    async fn create(mut self: Arc<Self>, starting: Option<(usize, i64)>) -> Result<Vec<JobCreated>, Failure> {
        let first = starting.map_or(0, |(at, _)| at);
        let order = std::iter::once(first).chain((0..self.requests.len()).filter(|i| *i != first));
        let mut made = vec![JobCreated::default(); self.requests.len()];
        for index in order {
            if index != first {
                // Retire an abandoned start atomically before posting the
                // remaining parts. A concurrent join keeps it alive.
                self = match Arc::try_unwrap(self) {
                    Ok(_) => return Err(Failure::Busy),
                    Err(still_needed) => still_needed,
                };
            }
            let request = &self.requests[index];
            let initial;
            let request = if let Some((_, offset)) = starting.filter(|(at, _)| *at == index) {
                initial = JobRequest { start_ms: Some(offset), deferred: false, ..request.clone() };
                &initial
            } else {
                request
            };
            let created = self.transcoder.create_job(request).await.map_err(|err| {
                self.remake.failed.store(true, Ordering::Release);
                tracing::warn!("the transcoder can't make a stream: {err}");
                match err {
                    TranscoderError::Refused { status: 400 | 404 | 500, .. } => Failure::Copy,
                    _ => Failure::Busy,
                }
            })?;
            self.remake.jobs.lock().unwrap_or_else(PoisonError::into_inner).push(created.id.clone());
            made[index] = created;
        }
        // Put the part we primed first back in playback order.
        self.remake.jobs.lock().unwrap_or_else(PoisonError::into_inner)[..=first].rotate_left(1);
        if made.len() > 1 {
            let parts = self.requests.iter().cloned().zip(&made).map(|(r, c)| Remake::of(r, c)).collect();
            let _ = self.remake.parts.set(parts);
        }
        Ok(made)
    }

    pub async fn created(&self) -> Result<Arc<Vec<JobCreated>>, NotStarted> {
        let mut ready = self.ready.clone();
        let result = ready.wait_for(Option::is_some).await.ok().and_then(|r| r.clone());
        match result {
            Some(Ok(made)) => Ok(made),
            Some(Err(Failure::Copy)) => Err(NotStarted::NextCopy(Unplayable::StreamFailed)),
            _ => Err(NotStarted::NoStream(PlayError::Unavailable(Unplayable::TranscoderBusy))),
        }
    }

    fn take_jobs(&self) -> Option<(Transcoder, Vec<String>)> {
        let jobs = std::mem::take(&mut *self.remake.jobs.lock().unwrap_or_else(PoisonError::into_inner));
        (!jobs.is_empty()).then(|| (self.transcoder.clone(), jobs))
    }

    pub fn release(self: Arc<Self>) -> Option<(Transcoder, Vec<String>)> {
        Arc::into_inner(self)?.take_jobs()
    }
}

impl Drop for Conversion {
    fn drop(&mut self) {
        // Canceled or refused before registration, including a partial
        // failure starting a copy with several parts.
        if let Some((transcoder, jobs)) = self.take_jobs()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move { end_jobs(&transcoder, &jobs).await });
        }
    }
}
