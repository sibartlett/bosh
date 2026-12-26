//! Following wants in Radarr and Sonarr
//! (automation.md#phase-7-requests-through-radarr-and-sonarr,
//! automation.md#security): each connection's API is read for its titles,
//! queue, searches and history, and each of its wants set to what it says:
//! `wanted` (asked for, not found yet), `searching`, `downloading` (with how
//! much is done), `importing` (the file is there, and the library's scan
//! is asked for), or `failed`, with why; the copy arriving meets it. A
//! failed want stays failed until something new happens to it there.
//!
//! A connection is read when its webhook prompts it (at most once a
//! second, prompts in between gathered into one read after it), every 5
//! minutes while one of its wants is searching, downloading or importing,
//! or was requested within the hour, and hourly otherwise. Hourly too, its monitored titles that no request
//! covers become `fulfiller` wants of the works here they're of.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use automation_api::{
    EpisodeState, Event, EventKind, Fulfiller, FulfillerError, Kind, Part, QueueState, Queued, Searching, Title,
    TitleId,
};
use catalog::{Asked, EpisodeOf, RequestRow, WANTS_KEPT_MS, WantOn, WantProgress};
use integrations::Role;
use tokio::sync::watch;
use uuid::Uuid;

use crate::rescans::Rescan;
use crate::{Automation, AutomationError};

/// How often connections are read.
#[derive(Debug, Clone, Copy)]
pub struct Timings {
    /// While one of a connection's wants is searching, downloading or
    /// importing.
    pub active: Duration,
    /// Otherwise.
    pub idle: Duration,
    /// The least between two reads a webhook prompts.
    pub gap: Duration,
    /// How often monitored titles are mirrored, and old wants and
    /// requests forgotten.
    pub upkeep: Duration,
    /// Between two looks at whether a rescan that a search waits for has
    /// finished.
    pub rescan: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            active: Duration::from_secs(5 * 60),
            idle: Duration::from_secs(60 * 60),
            gap: Duration::from_secs(1),
            upkeep: Duration::from_secs(60 * 60),
            rescan: Duration::from_secs(2),
        }
    }
}

/// How far back the first read of a connection's history looks.
const FIRST_HISTORY_MS: i64 = 86_400_000;
/// How long after its file is there an importing want whose copy the
/// library's scans haven't found is noted [`NOT_FOUND`].
const UNFOUND_AFTER_MS: i64 = 30 * 60_000;
/// How long after it's requested a want still `wanted` keeps its
/// connection read every few minutes, not hourly.
const FRESH_MS: i64 = 60 * 60_000;
/// An importing want's note: Radarr or Sonarr has the file, but the
/// library's scans haven't found it in its folders.
pub(crate) const NOT_FOUND: &str = "not_found";

/// When each connection is read next.
#[derive(Debug, Default)]
pub(crate) struct Pacer {
    connections: HashMap<Uuid, Paced>,
}

#[derive(Debug, Default, Clone, Copy)]
struct Paced {
    /// When it was last read, as the clock's elapsed time.
    last: Option<Duration>,
    /// A webhook prompted it since.
    prompted: bool,
    /// One of its wants is on its way.
    active: bool,
    /// When its rescans are looked at next, while something waits for one.
    rescan: Option<Duration>,
}

impl Pacer {
    pub(crate) fn prompt(&mut self, connection: Uuid) {
        self.connections.entry(connection).or_default().prompted = true;
    }

    /// When `connection` is due a read: at once if it was never read; a
    /// second after its last read once prompted; else after its interval.
    fn due_at(&self, connection: Uuid, timings: &Timings) -> Duration {
        let paced = self.connections.get(&connection).copied().unwrap_or_default();
        let Some(last) = paced.last else { return Duration::ZERO };
        let wait = if paced.prompted {
            timings.gap
        } else if paced.active {
            timings.active
        } else {
            timings.idle
        };
        last + wait
    }

    pub(crate) fn due(&self, connection: Uuid, now: Duration, timings: &Timings) -> bool {
        self.due_at(connection, timings) <= now
    }

    /// When `connection`'s rescans are looked at next, if one is waited
    /// for.
    pub(crate) fn look_at_rescans(&mut self, connection: Uuid, at: Option<Duration>) {
        self.connections.entry(connection).or_default().rescan = at;
    }

    fn rescan_at(&self, connection: Uuid) -> Option<Duration> {
        self.connections.get(&connection).and_then(|p| p.rescan)
    }

    pub(crate) fn rescans_due(&self, connection: Uuid, now: Duration) -> bool {
        self.rescan_at(connection).is_some_and(|at| at <= now)
    }

    /// How long until the first of `connections` is due, or a look at its
    /// rescans.
    pub(crate) fn wait(&self, connections: &[Uuid], now: Duration, timings: &Timings) -> Duration {
        let next = |c: &Uuid| self.due_at(*c, timings).min(self.rescan_at(*c).unwrap_or(Duration::MAX));
        connections.iter().map(|c| next(c).saturating_sub(now)).min().unwrap_or(timings.idle)
    }

    /// `connection` was read at `now`: prompts until then are answered.
    pub(crate) fn read(&mut self, connection: Uuid, now: Duration, active: bool) {
        let paced = self.connections.entry(connection).or_default();
        *paced = Paced { last: Some(now), prompted: false, active, rescan: paced.rescan };
    }

    pub(crate) fn forget_others(&mut self, connections: &[Uuid]) {
        self.connections.retain(|c, _| connections.contains(c));
    }
}

/// What a read of a connection found.
struct Seen {
    titles: HashMap<TitleId, Title>,
    queue: Vec<Queued>,
    searching: Vec<Searching>,
    events: Vec<Event>,
    /// Shows' episodes, read for those with wants.
    episodes: HashMap<TitleId, Vec<EpisodeState>>,
    /// Titles it's still to rescan, with the episodes it says it has that
    /// aren't here (none for a movie).
    rescanning: HashMap<TitleId, Rescan>,
    /// Where the next read's history starts, kept once this read's wants
    /// are written.
    history_next: i64,
}

/// The days a request counts a show's new episodes from.
struct Since {
    /// It was made.
    made: String,
    /// It first asked for the coming episodes, which a request widened to
    /// them did after it was made.
    coming: String,
}

impl Since {
    /// Whether a request for `asked` wants `episode`, whenever it's listed:
    /// only one dated on or after the day it was made or, for `coming`, after
    /// the day they were asked for, as the request itself counts them.
    fn wants(&self, asked: &Asked, episode: &EpisodeOf) -> bool {
        let date = episode.date.as_deref();
        (asked.asks_season(episode.season) && date.is_none_or(|d| *d >= *self.made))
            || (asked.coming && Asked::coming().asks_for(episode.season, date, &self.coming))
    }
}

impl Automation {
    /// Reads connections as they're due, and as their webhooks prompt them,
    /// until `stopping` says so.
    pub async fn run(self, mut stopping: watch::Receiver<bool>) {
        let timings = self.inner.timings;
        let mut upkept: Option<Duration> = None;
        let mut counted_once = false;
        // Connections open after this starts, as the server does, and again
        // as they're edited: one is paced from when it opens, so its first
        // read isn't spent before it can be read.
        let mut opening = Some(self.inner.connections.health().changes());
        loop {
            let connections = match self.fulfillers().await {
                Ok(connections) => connections,
                Err(err) => {
                    tracing::warn!("Radarr's and Sonarr's connections can't be listed: {err}");
                    Vec::new()
                }
            };
            self.pacer().forget_others(&connections);
            self.filed().retain(|connection, _| connections.contains(connection));
            // Only open ones are read: one closed for a moment keeps its
            // pace and what it has filed.
            let connections: Vec<Uuid> =
                connections.into_iter().filter(|c| self.open_fulfiller(*c).is_some()).collect();
            let upkeep = upkept.is_none_or(|u| self.elapsed() >= u + timings.upkeep);
            // Until it's done once, before a read sends what a request wants.
            if upkeep && !counted_once {
                match self.inner.catalog.count_requests_once().await {
                    Ok(()) => counted_once = true,
                    Err(err) => tracing::warn!("requests that want a work twice can't be put right: {err}"),
                }
            }
            for connection in &connections {
                // The upkeep reads every connection, due or not.
                if !upkeep && !self.pacer().due(*connection, self.elapsed(), &timings) {
                    if self.pacer().rescans_due(*connection, self.elapsed()) {
                        self.look_at_rescans(*connection).await;
                    }
                    continue;
                }
                let active = match self.read(*connection, upkeep).await {
                    Ok(active) => active,
                    Err(err) => {
                        tracing::info!(%connection, "a fulfiller can't be read: {err}");
                        false
                    }
                };
                self.pacer().read(*connection, self.elapsed(), active);
            }
            if upkeep {
                self.forget().await;
                upkept = Some(self.elapsed());
            }
            let wait = self.pacer().wait(&connections, self.elapsed(), &timings);
            let wait = wait.min(upkept.map_or(Duration::ZERO, |u| (u + timings.upkeep).saturating_sub(self.elapsed())));
            tokio::select! {
                due = self.inner.hooks.take_due() => {
                    let mut pacer = self.pacer();
                    for connection in due {
                        pacer.prompt(connection);
                    }
                }
                () = tokio::time::sleep(wait) => {}
                changed = async {
                    match opening.as_mut() {
                        Some(opening) => opening.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    if matches!(changed, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                        opening = None;
                    }
                }
                () = async { drop(stopping.wait_for(|stop| *stop).await) } => return,
            }
        }
    }

    /// A look at `connection`'s rescans alone, between reads: cheap, as what
    /// waits for one waits seconds. It's read once something is looked for.
    async fn look_at_rescans(&self, connection: Uuid) {
        let Some(fulfiller) = self.open_fulfiller(connection) else { return };
        match self.finish_rescans(connection, fulfiller.as_ref()).await {
            Ok(true) => self.pacer().prompt(connection),
            Ok(false) => {}
            Err(err) => {
                tracing::warn!(%connection, "what waits for a rescan can't be read: {err}");
                // Till the next read.
                self.pacer().look_at_rescans(connection, None);
            }
        }
    }

    pub(crate) fn elapsed(&self) -> Duration {
        self.inner.context.clock().elapsed()
    }

    fn filed(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, HashMap<Uuid, i64>>> {
        self.inner.filed.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn pacer(&self) -> std::sync::MutexGuard<'_, Pacer> {
        self.inner.pacer.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The saved connections with the `Fulfiller` role.
    async fn fulfillers(&self) -> Result<Vec<Uuid>, AutomationError> {
        let all = self.inner.connections.store().list().await?;
        Ok(all.into_iter().filter(|c| c.roles.contains(&Role::Fulfiller)).map(|c| c.id).collect())
    }

    /// Wants and requests past keeping go; also called with a manual clock in
    /// tests.
    pub async fn forget(&self) {
        let before = self.inner.context.now_ms() - WANTS_KEPT_MS;
        let complete = match self.complete_requests(before).await {
            Ok(complete) => complete,
            Err(err) => {
                tracing::warn!("requests of shows that have ended can't be read: {err}");
                Vec::new()
            }
        };
        // Requests done 30 days ago with a want that failed are removed, and
        // taken back in Radarr or Sonarr; one whose service is down, later.
        match self.inner.catalog.requests_failed_before(before, &complete).await {
            Ok(failed) => {
                for request in failed {
                    if let Err(err) = self.remove_failed(request, before).await {
                        tracing::info!(%request, "a request that failed long ago can't be removed yet: {err}");
                    }
                }
            }
            Err(err) => tracing::warn!("requests that failed long ago can't be read: {err}"),
        }
        // Requests first: some keep their wants while they stay.
        match self.inner.catalog.forget_requests(before, &complete).await {
            Ok(gone) => {
                for request in gone {
                    self.tell_left(&request);
                }
            }
            Err(err) => tracing::warn!("old requests can't be forgotten: {err}"),
        }
        if let Err(err) = self.inner.catalog.forget_wants(before).await {
            tracing::warn!("old wants can't be forgotten: {err}");
        }
    }

    /// The requests for a whole show, or its coming episodes, made before
    /// `before`, with nothing more to want of it, as it has ended. Each has
    /// its met wants again, where some were forgotten while the show was
    /// running, so it reads by all that arrived for it.
    async fn complete_requests(&self, before: i64) -> Result<Vec<Uuid>, AutomationError> {
        let mut complete = Vec::new();
        for request in self.inner.catalog.requests_of_ended_shows(before).await? {
            match self.completes(&request).await {
                Ok(true) => complete.push(request.id),
                Ok(false) => {}
                Err(err) => tracing::warn!(request = %request.id, "an ended show's request can't be read: {err}"),
            }
        }
        Ok(complete)
    }

    /// Gives `request`, of a show that has ended, its met wants again, and
    /// says whether it has nothing more to want.
    async fn completes(&self, request: &RequestRow) -> Result<bool, AutomationError> {
        let since = self.since(request);
        let episodes = self.unwanted(request).await?;
        let arrived: Vec<Uuid> = episodes
            .iter()
            .filter(|e| e.here && request.asked.asks_for(e.season, e.date.as_deref(), &since.coming))
            .map(|e| e.id)
            .collect();
        let kept = self.inner.catalog.keep_arrived(request, &arrived).await?;
        self.tell(&kept).await;
        Ok(self.missing(request, &episodes).await?.is_empty())
    }

    /// Of `unwanted`, those `request` is still to want: not here, listed
    /// since it was made as it asks, and none that arrived for it before.
    pub(crate) async fn missing(
        &self,
        request: &RequestRow,
        unwanted: &[EpisodeOf],
    ) -> Result<Vec<Uuid>, AutomationError> {
        let since = self.since(request);
        let mut missing: Vec<Uuid> =
            unwanted.iter().filter(|e| !e.here && since.wants(&request.asked, e)).map(|e| e.id).collect();
        if !missing.is_empty() {
            let arrived: HashSet<Uuid> = self.inner.catalog.arrived_for(request).await?.into_iter().collect();
            missing.retain(|e| !arrived.contains(e));
        }
        Ok(missing)
    }

    /// The episodes of `request`'s show it has no want of.
    pub(crate) async fn unwanted(&self, request: &RequestRow) -> Result<Vec<EpisodeOf>, AutomationError> {
        let catalog = &self.inner.catalog;
        let wanted: HashSet<Uuid> = catalog.request_wanted_works(request.id).await?.into_iter().collect();
        let mut episodes = catalog.episodes_to_request(request.work).await?;
        episodes.retain(|e| !wanted.contains(&e.id));
        Ok(episodes)
    }

    /// The days `request` counts new episodes from.
    fn since(&self, request: &RequestRow) -> Since {
        let zone = self.inner.context.zone();
        Since {
            made: zone.date_at(request.made).to_string(),
            coming: zone.date_at(request.coming_since.unwrap_or(request.made)).to_string(),
        }
    }

    /// Reads `connection` once, and writes what it says of its wants;
    /// with `mirror` (the hourly upkeep), its monitored titles become
    /// `fulfiller` wants too, and requests' new episodes are wanted.
    /// Whether one of its wants is on its way. A connection that isn't
    /// open is skipped.
    pub async fn read(&self, connection: Uuid, mirror: bool) -> Result<bool, AutomationError> {
        let Some(fulfiller) = self.open_fulfiller(connection) else {
            return Ok(false);
        };
        let fulfiller = fulfiller.as_ref();
        // Requests that went with their profile or library are released
        // first; one that can't be now is tried at the next read.
        if let Err(err) = self.release_gone(connection, fulfiller).await {
            tracing::info!(%connection, "requests that went with their profile or library can't be released yet: {err}");
        }
        if let Err(err) = self.send_merged(connection, fulfiller).await {
            tracing::info!(%connection, "merged requests can't be sent yet: {err}");
        }
        self.monitor_pending(connection, fulfiller).await?;
        self.finish_rescans(connection, fulfiller).await?;
        // New episodes come with metadata, at most daily: looked for with
        // the hourly upkeep, not on every read.
        if mirror {
            self.follow_requests(connection, fulfiller.kind()).await?;
        }
        let mut seen = self.see(connection, fulfiller).await?;
        if mirror {
            self.mirror(connection, fulfiller, &mut seen).await?;
        }
        let wants = self.inner.catalog.wants_on(connection).await?;
        // After the wants, each of which is saved after the rescan it waits for.
        for (title, pending) in crate::titles::pending(&self.inner.db, connection).await? {
            if let Some(rescan) = pending.rescan {
                seen.rescanning.insert(title, rescan);
            }
        }
        // Shows' episodes, for each show with an episode wanted.
        let mut ids: HashMap<Uuid, Option<TitleId>> = HashMap::new();
        for want in &wants {
            if ids.contains_key(&want.root) {
                continue;
            }
            let title = self.title_of(want.root, fulfiller.kind(), &seen).await?;
            if let Some(title) = title
                && want.episode.is_some()
                && !seen.episodes.contains_key(&title)
            {
                match fulfiller.episodes(title).await {
                    Ok(episodes) => {
                        seen.episodes.insert(title, episodes);
                    }
                    Err(FulfillerError::NotFound) => {}
                    Err(err) => return Err(err.into()),
                }
            }
            ids.insert(want.root, title);
        }
        let mut changed = Vec::new();
        let mut importing: HashSet<Uuid> = HashSet::new();
        let mut active = false;
        let filed_before = self.filed().get(&connection).cloned().unwrap_or_default();
        let mut filed_now = HashMap::new();
        let now = self.inner.context.now_ms();
        for want in &wants {
            let title = ids.get(&want.root).copied().flatten();
            let Some(mut progress) = progress_of(want, title, &seen) else { continue };
            // A request just made is read again soon too: the read it
            // prompts can come before the service's queue lists the
            // download, and its webhook may never come.
            active |= matches!(progress.state, "searching" | "downloading" | "importing")
                || (progress.state == "wanted" && want.reason == "request" && now - want.since < FRESH_MS);
            // A scan when it starts importing, and again once the file is
            // there, if the first came before the file moved in.
            let filed = progress.state == "importing"
                && title.and_then(|t| seen.titles.get(&t)).is_some_and(|t| has_file(want, t, &seen));
            // One already noted unfound (before a restart, which forgets
            // when each was filed) stays so.
            let first_seen = if want.note.as_deref() == Some(NOT_FOUND) { now - UNFOUND_AFTER_MS } else { now };
            let since = filed.then(|| filed_before.get(&want.id).copied().unwrap_or(first_seen));
            if let Some(since) = since {
                filed_now.insert(want.id, since);
            }
            let newly_filed = filed && !filed_before.contains_key(&want.id);
            // The scan finds an import by the library's own folders, never
            // by Radarr's or Sonarr's path, so paths that differ (a service
            // in Docker) don't matter. A file the scans still haven't found
            // a while after is outside them: noted, for an administrator,
            // and the library scanned once more as it's noted.
            let unfound = since.is_some_and(|since| now - since >= UNFOUND_AFTER_MS);
            if unfound {
                progress.note = Some(NOT_FOUND.to_owned());
            }
            let newly_unfound = unfound && want.note.as_deref() != Some(NOT_FOUND);
            if progress.state == "importing" && (want.state != "importing" || newly_filed || newly_unfound) {
                importing.insert(want.library);
            }
            let unchanged = progress.state == want.state
                && progress.note == want.note
                && progress.progress == want.progress
                && progress.done_at == want.done_at;
            if !unchanged && self.inner.catalog.set_want_progress(connection, want.id, want.since, &progress).await? {
                changed.push(want.id);
            }
        }
        // Kept for the wants still importing alone.
        self.filed().insert(connection, filed_now);
        for library in importing {
            self.scan(library).await;
        }
        // Past these events only once what they say is written.
        crate::titles::set_history_since(&self.inner.db, connection, seen.history_next).await?;
        self.tell(&changed).await;
        Ok(active)
    }

    /// Reads what the connection says now: its titles, queue, searches,
    /// and history since the last read.
    async fn see(&self, connection: Uuid, fulfiller: &dyn Fulfiller) -> Result<Seen, AutomationError> {
        let titles = fulfiller.titles().await?;
        let queue = fulfiller.queue().await?;
        let searching = fulfiller.searching().await?;
        let since = match crate::titles::history_since(&self.inner.db, connection).await? {
            Some(since) => since,
            None => self.inner.context.now_ms() - FIRST_HISTORY_MS,
        };
        let events = fulfiller.history(since).await?;
        // The next read starts at the last event read: it may read that
        // one again, which changes nothing.
        let history_next = events.iter().map(|e| e.at).max().unwrap_or(since).max(since);
        Ok(Seen {
            titles: titles.into_iter().map(|t| (t.id, t)).collect(),
            queue,
            searching,
            events,
            episodes: HashMap::new(),
            rescanning: HashMap::new(),
            history_next,
        })
    }

    /// The fulfiller's id for the title of a movie or show here.
    async fn title_of(&self, work: Uuid, kind: Kind, seen: &Seen) -> Result<Option<TitleId>, AutomationError> {
        let Some(found) = self.inner.catalog.requestable(work).await? else { return Ok(None) };
        let ids = crate::requests::title_ids(&found);
        Ok(seen
            .titles
            .values()
            .find(|t| {
                t.kind == kind
                    && match kind {
                        Kind::Movies => ids.tmdb.is_some() && t.ids.tmdb == ids.tmdb,
                        Kind::Shows => {
                            (ids.tvdb.is_some() && t.ids.tvdb == ids.tvdb)
                                || (ids.tvdb.is_none() && ids.tmdb.is_some() && t.ids.tmdb == ids.tmdb)
                        }
                    }
            })
            .map(|t| t.id))
    }

    /// Monitors episodes Sonarr didn't list when they were asked for, once
    /// it does, and looks for them.
    async fn monitor_pending(&self, connection: Uuid, fulfiller: &dyn Fulfiller) -> Result<(), AutomationError> {
        for (title, pending) in crate::titles::pending(&self.inner.db, connection).await? {
            if pending.episodes.is_empty() {
                continue;
            }
            let done = async || {
                crate::titles::change_pending(&self.inner.db, connection, title, |now| {
                    now.episodes.retain(|e| !pending.episodes.contains(e));
                })
                .await
            };
            let part = Part::Episodes(pending.episodes.clone());
            match fulfiller.monitor(title, &part, true).await {
                Ok(()) => {
                    done().await?;
                    fulfiller.search(title, &part).await?;
                }
                // Still not listed: next time.
                Err(err) if err.may_pass() => {}
                // Taken out meanwhile.
                Err(FulfillerError::NotFound) => done().await?,
                Err(err) => return Err(err.into()),
            }
        }
        Ok(())
    }

    /// Wants each request's show's episodes that came since it was made,
    /// as it asks.
    async fn follow_requests(&self, connection: Uuid, kind: Kind) -> Result<(), AutomationError> {
        if kind != Kind::Shows {
            return Ok(());
        }
        let catalog = &self.inner.catalog;
        for request in catalog.requests(None).await? {
            if request.connection != connection {
                continue;
            }
            let new = self.missing(&request, &self.unwanted(&request).await?).await?;
            let saved = catalog.add_request_wants(request.id, &new, connection).await?;
            self.tell_removed(&saved.displaced, request.library, Vec::new());
            self.tell(&saved.changed).await;
        }
        Ok(())
    }

    /// Makes the connection's monitored titles that no request covers
    /// `fulfiller` wants of the works here they're of: a movie, or a
    /// show's monitored episodes without a file. Titles a request touched
    /// aren't mirrored.
    async fn mirror(
        &self,
        connection: Uuid,
        fulfiller: &dyn Fulfiller,
        seen: &mut Seen,
    ) -> Result<(), AutomationError> {
        let catalog = &self.inner.catalog;
        let kind = fulfiller.kind();
        let library_kind = crate::library_kind(kind);
        let targets: Vec<Uuid> = catalog
            .import_targets()
            .await?
            .into_iter()
            .filter(|(l, t)| t.connection == connection && l.kind == library_kind)
            .map(|(l, _)| l.id)
            .collect();
        let Some(first) = targets.first().copied() else {
            catalog.mirror_fulfiller(connection, &[]).await?;
            return Ok(());
        };
        let mut wanted = Vec::new();
        let titles: Vec<Title> = seen.titles.values().filter(|t| t.monitored && !t.has_file).cloned().collect();
        for title in titles {
            if crate::titles::get(&self.inner.db, connection, title.id).await?.is_some() {
                continue;
            }
            let work = match kind {
                Kind::Movies => match title.ids.tmdb {
                    Some(tmdb) => catalog.work_by_provider_id("movie", "tmdb", &tmdb.to_string()).await?,
                    None => None,
                },
                Kind::Shows => {
                    let by_tvdb = match title.ids.tvdb {
                        Some(tvdb) => catalog.work_by_provider_id("show", "tvdb", &tvdb.to_string()).await?,
                        None => None,
                    };
                    match (by_tvdb, title.ids.tmdb) {
                        (Some(work), _) => Some(work),
                        (None, Some(tmdb)) => catalog.work_by_provider_id("show", "tmdb", &tmdb.to_string()).await?,
                        (None, None) => None,
                    }
                }
            };
            let Some(work) = work else { continue };
            let holding = catalog.libraries_of_work(work).await?;
            let library = targets.iter().copied().find(|l| holding.contains(l)).unwrap_or(first);
            match kind {
                Kind::Movies => wanted.push((work, library)),
                Kind::Shows => {
                    let episodes = match fulfiller.episodes(title.id).await {
                        Ok(episodes) => episodes,
                        Err(FulfillerError::NotFound) => continue,
                        Err(err) => return Err(err.into()),
                    };
                    let here = catalog.episodes_to_request(work).await?;
                    for episode in episodes.iter().filter(|e| e.monitored && !e.has_file) {
                        if let Some(ours) =
                            here.iter().find(|h| !h.here && (h.season, h.number) == (episode.season, episode.number))
                        {
                            wanted.push((ours.id, library));
                        }
                    }
                    seen.episodes.insert(title.id, episodes);
                }
            }
        }
        let mirrored = catalog.mirror_fulfiller(connection, &wanted).await?;
        let gone: Vec<(Uuid, Uuid)> = mirrored.gone.iter().map(|want| (*want, Uuid::nil())).collect();
        self.tell_removed(&gone, Uuid::nil(), Vec::new());
        self.tell(&mirrored.made).await;
        Ok(())
    }

    /// Asks for a scan of the library's locations: a file arrived for it.
    async fn scan(&self, library: Uuid) {
        let Some(jobs) = &self.inner.jobs else { return };
        let locations = match self.inner.catalog.library(library).await {
            Ok(Some(detail)) => detail.locations.into_iter().map(|l| l.id).collect::<Vec<_>>(),
            Ok(None) => return,
            Err(err) => {
                tracing::warn!(%library, "a library's locations can't be read to scan for what arrived: {err}");
                return;
            }
        };
        if let Err(err) = scan::queue(jobs, &locations, jobs::Class::New).await {
            tracing::warn!(%library, "a scan for what arrived can't be queued: {err}");
        }
    }
}

/// Whether the service is still to rescan the want's title, which it says it
/// has a file of that isn't here.
fn rescanning(want: &WantOn, title: &Title, seen: &Seen) -> bool {
    seen.rescanning.get(&title.id).is_some_and(|rescan| want.episode.is_none_or(|e| rescan.had.contains(&e)))
}

/// Whether the want's file is there: the movie's, or the episode's.
fn has_file(want: &WantOn, title: &Title, seen: &Seen) -> bool {
    match want.episode {
        _ if rescanning(want, title, seen) => false,
        None => title.has_file,
        Some((s, n)) => seen
            .episodes
            .get(&title.id)
            .and_then(|episodes| episodes.iter().find(|e| (e.season, e.number) == (s, n)))
            .is_some_and(|e| e.has_file),
    }
}

/// What `want` is now, by what was `seen` of its title (`title`, the
/// fulfiller's id for its movie or show); `None` to leave it as it is (a
/// fulfiller's want whose title went, which mirroring takes away).
fn progress_of(want: &WantOn, title: Option<TitleId>, seen: &Seen) -> Option<WantProgress> {
    let failed =
        |why: &str| WantProgress { state: "failed", note: Some(why.to_owned()), progress: None, done_at: None };
    let plain = |state: &'static str| WantProgress { state, note: None, progress: None, done_at: None };
    let Some(title) = title.and_then(|id| seen.titles.get(&id)) else {
        return (want.reason == "request").then(|| failed("removed"));
    };
    let episode = want.episode;
    let listed =
        episode.and_then(|(s, n)| seen.episodes.get(&title.id)?.iter().find(|e| (e.season, e.number) == (s, n)));
    // Not by a file the service had all along: one that comes is told by
    // its history.
    let given_up = want.state == "failed" && want.note.as_deref() == Some(crate::rescans::NOT_SEARCHED);
    if !given_up && has_file(want, title, seen) {
        return Some(plain("importing"));
    }
    if let Some(queued) = seen.queue.iter().find(|q| q.title == title.id && q.episode == episode) {
        return Some(match queued.state {
            QueueState::Waiting => {
                WantProgress { state: "downloading", note: None, progress: Some(0.0), done_at: queued.done_at }
            }
            QueueState::Downloading { done } => {
                WantProgress { state: "downloading", note: None, progress: Some(done), done_at: queued.done_at }
            }
            QueueState::Importing => plain("importing"),
            QueueState::Failed(why) => failed(why.key()),
        });
    }
    let latest = seen
        .events
        .iter()
        .filter(|e| e.title == title.id && e.episode == episode && e.at >= want.since)
        .max_by_key(|e| e.at);
    match latest.map(|e| e.kind) {
        Some(EventKind::Failed) => return Some(failed(automation_api::Failure::DownloadFailed.key())),
        Some(EventKind::Ignored) => return Some(failed(automation_api::Failure::Ignored.key())),
        Some(EventKind::Imported) => return Some(plain("importing")),
        _ => {}
    }
    // Failed stays failed until something new happens to it there.
    if want.state == "failed" {
        return Some(WantProgress { state: "failed", note: want.note.clone(), progress: None, done_at: None });
    }
    // It's about to be looked for: as good as being.
    let searched = seen.rescanning.get(&title.id).is_some_and(|rescan| rescan.looks_for(episode))
        || seen.searching.iter().any(|s| match s {
            Searching::All => true,
            Searching::Title(id) => *id == title.id,
            Searching::Season(id, season) => *id == title.id && episode.is_some_and(|(s, _)| s == *season),
            Searching::Episodes(ids) => listed.as_ref().is_some_and(|e| ids.contains(&e.id)),
        });
    Some(plain(if searched { "searching" } else { "wanted" }))
}

#[cfg(test)]
mod tests {
    use automation_api::{Failure, TitleIds};

    use super::*;

    fn want(episode: Option<(u32, u32)>, state: &str) -> WantOn {
        WantOn {
            id: Uuid::from_u128(1),
            work: Uuid::from_u128(2),
            kind: if episode.is_some() { "episode" } else { "movie" }.into(),
            root: Uuid::from_u128(3),
            episode,
            library: Uuid::from_u128(4),
            reason: "request".into(),
            state: state.into(),
            note: (state == "failed").then(|| "download_failed".into()),
            since: 1_000,
            progress: None,
            done_at: None,
        }
    }

    fn movie(has_file: bool) -> Title {
        Title {
            id: 7,
            kind: Kind::Movies,
            ids: TitleIds { tmdb: Some(949), ..TitleIds::default() },
            name: "Heat".into(),
            year: Some(1995),
            monitored: true,
            has_file,
            seasons: Vec::new(),
            path: None,
            added: None,
        }
    }

    fn seen(title: Title) -> Seen {
        Seen {
            titles: HashMap::from([(title.id, title)]),
            queue: Vec::new(),
            searching: Vec::new(),
            events: Vec::new(),
            episodes: HashMap::new(),
            rescanning: HashMap::new(),
            history_next: 0,
        }
    }

    fn queued(state: QueueState) -> Queued {
        Queued { title: 7, episode: None, state, size: Some(10), left: Some(4), done_at: Some(9_000), download: None }
    }

    #[test]
    fn a_want_follows_its_title() {
        let wanted = want(None, "wanted");
        let mut s = seen(movie(false));
        assert_eq!(progress_of(&wanted, Some(7), &s).unwrap().state, "wanted");
        s.searching.push(Searching::Title(7));
        assert_eq!(progress_of(&wanted, Some(7), &s).unwrap().state, "searching");
        s.queue.push(queued(QueueState::Downloading { done: 0.6 }));
        let on_its_way = progress_of(&wanted, Some(7), &s).unwrap();
        assert_eq!(
            (on_its_way.state, on_its_way.progress, on_its_way.done_at),
            ("downloading", Some(0.6), Some(9_000))
        );
        s.queue[0] = queued(QueueState::Importing);
        assert_eq!(progress_of(&wanted, Some(7), &s).unwrap().state, "importing");
        s.queue[0] = queued(QueueState::Failed(Failure::ImportBlocked));
        let failed = progress_of(&wanted, Some(7), &s).unwrap();
        assert_eq!((failed.state, failed.note.as_deref()), ("failed", Some("import_blocked")));
        let arrived = seen(movie(true));
        assert_eq!(progress_of(&wanted, Some(7), &arrived).unwrap().state, "importing");
    }

    #[test]
    fn a_failed_want_stays_failed_until_something_new_happens() {
        let failed = want(None, "failed");
        let mut s = seen(movie(false));
        s.searching.push(Searching::All);
        let still = progress_of(&failed, Some(7), &s).unwrap();
        assert_eq!((still.state, still.note.as_deref()), ("failed", Some("download_failed")));
        s.queue.push(queued(QueueState::Waiting));
        assert_eq!(progress_of(&failed, Some(7), &s).unwrap().state, "downloading", "grabbed again");
    }

    #[test]
    fn history_says_what_the_queue_no_longer_does() {
        let wanted = want(None, "downloading");
        let mut s = seen(movie(false));
        let event = |kind, at| Event { title: 7, episode: None, kind, at, download: None };
        s.events = vec![event(EventKind::Grabbed, 2_000), event(EventKind::Failed, 3_000)];
        assert_eq!(progress_of(&wanted, Some(7), &s).unwrap().note.as_deref(), Some("download_failed"));
        s.events = vec![event(EventKind::Failed, 500)];
        assert_eq!(progress_of(&wanted, Some(7), &s).unwrap().state, "wanted", "before it was wanted");
    }

    #[test]
    fn a_request_whose_title_was_taken_out_failed() {
        let s = seen(movie(false));
        assert_eq!(progress_of(&want(None, "searching"), None, &s).unwrap().note.as_deref(), Some("removed"));
        let mut theirs = want(None, "wanted");
        theirs.reason = "fulfiller".into();
        assert_eq!(progress_of(&theirs, None, &s), None, "the mirror takes it away");
    }

    #[test]
    fn an_episode_follows_its_own_file_and_download() {
        let mut show = movie(false);
        show.kind = Kind::Shows;
        let mut s = seen(show);
        s.episodes.insert(
            7,
            vec![EpisodeState { id: 70, season: 1, number: 2, monitored: true, has_file: false, airs: None }],
        );
        let episode = want(Some((1, 2)), "wanted");
        s.searching.push(Searching::Episodes(vec![70]));
        assert_eq!(progress_of(&episode, Some(7), &s).unwrap().state, "searching");
        s.searching = vec![Searching::Season(7, 2)];
        assert_eq!(progress_of(&episode, Some(7), &s).unwrap().state, "wanted", "another season");
        s.queue.push(Queued { episode: Some((1, 2)), ..queued(QueueState::Downloading { done: 0.25 }) });
        assert_eq!(progress_of(&episode, Some(7), &s).unwrap().progress, Some(0.25));
        s.episodes.get_mut(&7).unwrap()[0].has_file = true;
        assert_eq!(progress_of(&episode, Some(7), &s).unwrap().state, "importing");
    }

    #[test]
    fn prompts_are_read_at_most_once_a_second_and_gathered() {
        let timings = Timings::default();
        let mut pacer = Pacer::default();
        let c = Uuid::from_u128(9);
        assert!(pacer.due(c, Duration::ZERO, &timings), "never read: at once");
        pacer.read(c, Duration::from_secs(10), false);
        assert!(!pacer.due(c, Duration::from_secs(11), &timings));
        pacer.prompt(c);
        pacer.prompt(c);
        assert!(!pacer.due(c, Duration::from_millis(10_500), &timings), "not within a second of the last");
        assert!(pacer.due(c, Duration::from_secs(11), &timings), "the prompts gathered into one read");
        pacer.read(c, Duration::from_secs(11), true);
        assert!(!pacer.due(c, Duration::from_secs(12), &timings), "answered");
        assert_eq!(
            pacer.wait(&[c], Duration::from_secs(11), &timings),
            Duration::from_secs(300),
            "5 minutes while active"
        );
        pacer.read(c, Duration::from_secs(11), false);
        assert_eq!(pacer.wait(&[c], Duration::from_secs(11), &timings), Duration::from_secs(3600), "hourly otherwise");
    }
}
