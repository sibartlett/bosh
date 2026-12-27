//! Background card preparation. Only the two missing sizes of one picture
//! can share a decode, and only while a turn remains free for requests.

use super::*;

struct Card {
    width: u32,
    plan: Plan,
    name: String,
}

fn card_ask(width: u32) -> Ask {
    Ask { max_width: Some(width), ..Ask::default() }
}

impl Resizer {
    /// Makes the picture whose SHA-256 is `hash`, seen `size`, at each of
    /// `widths` beside the requests, and keeps what's made, so it's served
    /// from the cache when it's first asked for: a card's copies, made as
    /// its picture is fetched. Its bytes are read by `load` when its turn
    /// comes, one picture at a time, each made in a resize's turn as a
    /// request's is. Nothing is made without a cache, when
    /// [`PREPARED_AT_MOST`] wait already, nor once the cache is nearly
    /// full (or before what it holds is counted): those are made when
    /// asked for, so copies made ahead never fill it themselves.
    pub fn prepare<F, Fut>(&self, hash: &str, size: (u32, u32), widths: &'static [u32], load: F)
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = io::Result<Option<Vec<u8>>>> + Send + 'static,
    {
        let (width, height) = size;
        let too_big = u64::from(width) * u64::from(height) > MAX_PIXELS || width.max(height) > MAX_SIDE;
        if self.inner.cache.is_none() || !is_hash(hash) || too_big {
            return;
        }
        if self.inner.counted.load(Ordering::Acquire) && self.nearly_full() {
            return;
        }
        let Ok(waiting) = self.inner.waiting.clone().try_acquire_owned() else {
            return;
        };
        self.remember(hash, Size { width, height, written: false });
        let (resizer, hash) = (self.clone(), hash.to_owned());
        tokio::spawn(async move {
            let _waiting = waiting;
            let Ok(_turn) = resizer.inner.ahead.clone().acquire_owned().await else { return };
            // What the cache holds is counted by cleaning it, the first
            // time: here, or by a request's cleaning, waited for.
            if !resizer.inner.counted.load(Ordering::Acquire) {
                let pruned = resizer.inner.pruned.notified();
                tokio::pin!(pruned);
                pruned.as_mut().enable();
                if resizer.inner.pruning.swap(true, Ordering::AcqRel) {
                    pruned.await;
                } else {
                    resizer.prune().await;
                }
            }
            if resizer.nearly_full() {
                return;
            }
            let asks: Vec<_> = widths
                .iter()
                .filter_map(|&w| {
                    let plan = plan(width, height, &card_ask(w))?;
                    let name = format!("{hash}-{}", plan.name());
                    let path = resizer.path_of(&name)?;
                    (!resizer.has_failed(&name)).then_some((Card { width: w, plan, name }, path))
                })
                .collect();
            // Those already made aren't read, nor made again.
            let asks = tokio::task::spawn_blocking(move || {
                asks.into_iter().filter(|(_, path)| !path.is_file()).map(|(ask, _)| ask).collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default();
            if asks.is_empty() {
                return;
            }
            let bytes = match load().await {
                Ok(Some(bytes)) => Arc::new(bytes),
                Ok(None) => return,
                Err(err) => {
                    tracing::debug!(hash, "a picture's card copies can't be made: {err}");
                    return;
                }
            };
            let done = match asks.as_slice() {
                [first, second] => resizer.pair(&hash, &bytes, first, second).await,
                _ => 0,
            };
            let mut bytes = Some(bytes);
            let last = asks.len() - 1;
            for (i, card) in asks.into_iter().enumerate().skip(done) {
                // Share the original across widths. The last can take it even on a fallback.
                let bytes = if i == last { bytes.take() } else { bytes.clone() };
                let Some(bytes) = bytes else { return };
                let source = Source::<Ready<_>> { load: None, bytes: Some(Some(bytes)) };
                if let Err(err) = resizer.made_from(&hash, &card_ask(card.width), source).await {
                    tracing::debug!(hash, "a picture's card copy can't be made: {err}");
                }
            }
        });
    }

    /// Return how many widths were handled. If a request got there first
    /// or the pool is busy, let each width take its usual turn instead.
    async fn pair(&self, hash: &str, bytes: &Arc<Vec<u8>>, first: &Card, second: &Card) -> usize {
        let (a, b) = (&first.name, &second.name);
        let (first, second) = (first.plan, second.plan);
        if self.inner.permits.available_permits() < 2 {
            return 0;
        }
        let Ok(first_lock) = self.making(a).try_lock_owned() else { return 0 };
        let Ok(second_lock) = self.making(b).try_lock_owned() else { return 0 };
        // A request could have finished either copy while the original loaded.
        if self.has_failed(a) || self.kept(a).await.is_some() {
            return 1;
        }
        if self.has_failed(b) || self.kept(b).await.is_some() {
            return 0;
        }
        let Ok(turn) = self.inner.permits.clone().try_acquire_owned() else { return 0 };
        let size = self.known_size(hash).filter(|s| s.written);
        let bytes = bytes.clone();
        let permits = self.inner.permits.clone();
        // Publish the first as soon as it's ready. The worker never waits
        // for a cache write or another permit with the original decoded.
        let (send, receive) = tokio::sync::oneshot::channel();
        let worker = self.run(move || {
            let _turn = turn;
            let mut next = None;
            let made = caught(|| {
                let (decoded, small) = decode(&bytes, first)?;
                let stored = (decoded.source.width(), decoded.source.height());
                if small == stored {
                    return decoded.render(first, small);
                }
                let made = encode(decoded.scale(small)?, decoded.orientation, first)?;
                // The first output and the copy passed to the cache writer
                // may both be live while the second width is made.
                let extra = (made.0.capacity() + made.0.len()) as u64;
                let used = decoded.source_bytes.saturating_add(extra);
                if permits.available_permits() > 0
                    && let Ok(large) =
                        target(stored, decoded.orientation, second, used, decoded.source.color().has_alpha())
                {
                    next = Some((decoded, large));
                }
                Ok(made)
            })
            .unwrap_or(Err(RenderError::Panicked));
            let _ = send.send(made);
            // A skipped width is free for requests even while the first is being written.
            next.map(|(decoded, large)| {
                let made = caught(|| decoded.render(second, large)).unwrap_or(Err(RenderError::Panicked));
                (second_lock, made)
            })
        });
        let publish = async move {
            let _making = first_lock;
            if let Ok(made) = receive.await {
                self.record(a, hash, size, &made).await;
            }
        };
        let (result, ()) = tokio::join!(worker, publish);
        match result {
            Ok(Some((_making, made))) => {
                self.record(b, hash, size, &made).await;
                2
            }
            Ok(None) => 1,
            Err(_) => 0,
        }
    }

    /// Whether copies made ahead would fill the cache: past 95%, above
    /// the 90% it's cleaned down to, so they never set off its cleaning
    /// themselves.
    fn nearly_full(&self) -> bool {
        self.inner.used.load(Ordering::Relaxed) > self.inner.limit / 20 * 19
    }
}
