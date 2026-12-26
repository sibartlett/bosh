//! Requests (automation.md#phase-7-requests-through-radarr-and-sonarr): a
//! profile asks for a movie, or a show's seasons, all of it or its coming
//! episodes, into a library with an import target; the request goes
//! straight to the library's Radarr or Sonarr, and its wants follow it
//! there. Removing one undoes, in Radarr or Sonarr, only what no other
//! request covers, and never what was monitored before any request.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use automation_api::{Add, Fulfiller, FulfillerError, Kind, Part, Title, TitleId, TitleIds};
use catalog::{
    Access, Asked, EpisodeOf, ImportTarget, NewRequest, ReleasedRequest, RequestParts, RequestRow, Requestable,
    WantProgress,
};
use integrations::Health;
use tokio::sync::OwnedMutexGuard;
use uuid::Uuid;

use crate::titles::Prior;
use crate::{Automation, AutomationError, WantChange, rescans};

/// What a request may ask for of a show, besides some seasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpisodesAsked {
    /// The whole show, and new seasons as they come.
    All,
    /// Only the episodes still to air, and new seasons.
    Coming,
}

/// A request, as a profile makes it (`POST /api/v1/requests`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    /// A movie, a show, or a show's season (that season asked for).
    pub work: Uuid,
    pub seasons: Option<Vec<u32>>,
    pub episodes: Option<EpisodesAsked>,
    pub library: Option<Uuid>,
}

/// Who asks, and what they see. Whether they may request at all (their
/// Wanting limit) is the caller's to check.
#[derive(Debug, Clone)]
pub struct Asker {
    pub profile: Uuid,
    pub access: Access,
}

/// The most seasons a request names.
pub const SEASONS_AT_MOST: usize = 1000;

/// Why a request wasn't made or removed (automation.md#errors).
#[derive(Debug, thiserror::Error)]
pub enum RequestError {
    /// No such work or request, or not one the profile sees.
    #[error("not found")]
    NotFound,
    /// A field that can't be used, and the key of why.
    #[error("{field}: {why}")]
    Invalid { field: &'static str, why: &'static str },
    /// No library it can go to.
    #[error("no library to go to")]
    NoLibrary,
    /// Nothing to get, or the profile already asked.
    #[error("already here")]
    AlreadyHere,
    /// Radarr or Sonarr can't be reached, or answers that it's busy or
    /// failing (`failing`): nothing was done.
    #[error("{name} can't be used now")]
    ConnectionDown { connection: Uuid, name: String, failing: bool },
    #[error(transparent)]
    Failed(#[from] AutomationError),
}

impl From<catalog::CatalogError> for RequestError {
    fn from(err: catalog::CatalogError) -> Self {
        Self::Failed(err.into())
    }
}

/// A request made, or widened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requested {
    pub request: Uuid,
    pub library: Uuid,
}

/// A library a profile's requests can go to ([`Automation::places`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub library: Uuid,
    pub library_name: String,
    pub kind: Kind,
}

/// What a request's work is, as asked.
struct Target {
    /// The movie or show.
    work: Requestable,
    kind: Kind,
    asked: Asked,
}

/// What a service is asked to do for a request.
struct Sending {
    /// What it monitors, and looks for.
    parts: Vec<Part>,
    /// Episodes that came for the request and have gone: monitored by
    /// number, as Sonarr can stop monitoring one whose file is deleted.
    again: Vec<(u32, u32)>,
    /// What it looks for instead of `parts`, where some of those are only
    /// gone for now, or needn't be looked for.
    search: Option<Vec<Part>>,
    /// The episodes it wants, none of them here.
    wanted: Vec<(u32, u32)>,
}

impl Sending {
    /// All the request asks for, of a Sonarr that wasn't asked for it: what
    /// it asked for `before` is monitored too, and `open`, still on their
    /// way, looked for.
    fn with_before(mut self, before: &Asked, open: Vec<(u32, u32)>) -> Self {
        let mut search = self.search.take().unwrap_or_else(|| self.parts.clone());
        self.parts.extend(parts_of(before));
        if !open.is_empty() {
            self.again.extend(&open);
            self.wanted.extend(&open);
            self.parts.push(Part::Episodes(open.clone()));
            search.push(Part::Episodes(open));
        }
        self.search = Some(search);
        self
    }
}

impl From<Vec<Part>> for Sending {
    fn from(parts: Vec<Part>) -> Self {
        Self { parts, again: Vec::new(), search: None, wanted: Vec::new() }
    }
}

impl Automation {
    /// Makes a request (or widens the profile's own for the work into the
    /// library), sends it to Radarr or Sonarr, and wants what it asks for
    /// that isn't here. A failed want asked for again is sent again.
    pub async fn request(&self, asker: &Asker, ask: &Ask) -> Result<Requested, RequestError> {
        let target = self.target(asker, ask).await?;
        let _held = self.hold(target.work.id).await;
        let (library, import) = self.library_for(asker, &target, ask.library).await?;
        let today = self.inner.context.today();
        let own = self.inner.catalog.request_of(asker.profile, target.work.id, library).await?;
        // Of all it asks for, whoever sees it: a request is sent and wanted
        // whole.
        let (mut failed, mut going) = (HashSet::new(), HashSet::new());
        // Whether its profile sees some of it that came and has gone: asked
        // for on purpose, it's wanted anew.
        let mut gone_seen = false;
        if let Some(own) = &own {
            let theirs = self.inner.catalog.requests_wants(&[own.id], &catalog::Access::everything()).await?;
            for want in theirs.into_values().flatten() {
                if want.state == "failed" {
                    failed.insert(want.work);
                } else if want.ended.is_none() {
                    going.insert(want.work);
                }
            }
            let gone = self.inner.catalog.requests_gone(std::slice::from_ref(own), &asker.access).await?;
            gone_seen = gone.into_values().flatten().any(|g| match g.season {
                Some(season) => u32::try_from(season).is_ok_and(|s| target.asked.asks_season(s)),
                None => true,
            });
        }
        // The whole show, or what's to come of it, asked for again asks for
        // all of the request that failed: what neither brings now (seasons
        // besides, episodes out since) is asked for by number.
        let mut named = Vec::new();
        // Those still on their way that a search for what's asked passes by.
        let mut open = Vec::new();
        // And whether one its profile sees failed: only then is it asked again.
        let (wants, failed_seen, mut sending) = match target.kind {
            Kind::Movies => {
                if self.inner.catalog.has_copy(target.work.id).await? {
                    return Err(RequestError::AlreadyHere);
                }
                (vec![target.work.id], !failed.is_empty(), parts_of(&target.asked).into())
            }
            Kind::Shows => {
                let episodes = self.inner.catalog.episodes_to_request(target.work.id).await?;
                // What there is to ask for goes by the episodes its profile sees.
                let ids: Vec<Uuid> = episodes.iter().map(|e| e.id).collect();
                let seen = self.inner.catalog.allowed(&asker.access, &ids).await?;
                if target.asked.seasons.iter().any(|n| !episodes.iter().any(|e| e.season == *n && seen.contains(&e.id)))
                {
                    return Err(RequestError::Invalid { field: "seasons", why: "requests.invalid.seasons" });
                }
                // What was asked for before and is only gone for now.
                let held = |e: &EpisodeOf| {
                    e.held && !failed.contains(&e.id) && own.as_ref().is_some_and(|own| own.asked.asks_season(e.season))
                };
                let (mut missing, mut again) = (Vec::new(), Vec::new());
                for e in episodes.iter().filter(|e| !e.here && !held(e)) {
                    if own.is_some() && !going.contains(&e.id) && target.asked.asks_season(e.season) {
                        again.push((e.season, e.number));
                    }
                    if target.asked.asks_for(e.season, e.date.as_deref(), &today) {
                        missing.push(e.id);
                    } else if failed.contains(&e.id) && (target.asked.all || target.asked.coming) {
                        missing.push(e.id);
                        named.push((e.season, e.number));
                    }
                }
                // A show still running has coming episodes to want, though
                // none is listed yet; an ended one has none.
                if !missing.iter().any(|id| seen.contains(id)) && !(target.asked.coming && target.work.running()) {
                    return Err(RequestError::AlreadyHere);
                }
                // A season's search would look for those gone for now too:
                // the rest of theirs is looked for by number.
                let by_number: BTreeSet<u32> = episodes.iter().filter(|e| held(e)).map(|e| e.season).collect();
                open.extend(
                    episodes
                        .iter()
                        .filter(|e| going.contains(&e.id))
                        .filter(|e| by_number.contains(&e.season) || !target.asked.asks_season(e.season))
                        .map(|e| (e.season, e.number)),
                );
                let search = by_number.iter().any(|n| target.asked.asks_season(*n)).then(|| {
                    let (some, whole): (Vec<_>, Vec<_>) = episodes
                        .iter()
                        .filter(|e| missing.contains(&e.id) && target.asked.asks_season(e.season))
                        .partition(|e| by_number.contains(&e.season));
                    let whole: BTreeSet<u32> = whole.into_iter().map(|e| e.season).collect();
                    let unsent = some.into_iter().filter(|e| !going.contains(&e.id)).map(|e| (e.season, e.number));
                    let numbered = unsent.chain(named.iter().copied()).collect();
                    vec![Part::Seasons(whole.into_iter().collect()), Part::Episodes(numbered)]
                });
                let mut parts = parts_of(&target.asked);
                if !named.is_empty() {
                    parts.push(Part::Episodes(named));
                }
                let wanted =
                    episodes.iter().filter(|e| missing.contains(&e.id)).map(|e| (e.season, e.number)).collect();
                (missing, failed.iter().any(|id| seen.contains(id)), Sending { parts, again, search, wanted })
            }
        };
        if !failed_seen && !gone_seen && own.as_ref().is_some_and(|own| own.asked.covers(&target.asked)) {
            return Err(RequestError::AlreadyHere);
        }
        // Asked again, it goes where it went, while that connection is
        // there: the library's import target may have changed since.
        let connection = match &own {
            Some(own) if self.kind_of(own.connection).await == Some(target.kind) => own.connection,
            _ => import.connection,
        };
        if let Some(own) = &own
            && own.connection != connection
            && target.kind == Kind::Shows
        {
            // That one was asked for nothing yet.
            sending = sending.with_before(&own.asked, open);
        }
        let root_folder = (connection == import.connection).then_some(import.root_folder).flatten();
        // One request at a time through each connection too: two works of
        // one title (before the catalog merges them) share its title there.
        let _sending = self.hold(connection).await;
        let fulfiller = self.fulfiller(connection).await?;
        let ids = title_ids(&target.work);
        if ids.tmdb.is_none() && (target.kind == Kind::Movies || ids.tvdb.is_none()) {
            return Err(RequestError::Invalid { field: "work", why: "requests.invalid.unidentified" });
        }
        let sent = self.send(connection, fulfiller.as_ref(), &ids, &sending, root_folder).await;
        let saved = match sent {
            Ok(title) => {
                let saved = self
                    .inner
                    .catalog
                    .save_request(&NewRequest {
                        profile: asker.profile,
                        work: target.work.id,
                        library,
                        asked: target.asked.clone(),
                        wants,
                        connection,
                        title: title.0,
                    })
                    .await;
                match saved {
                    Ok(saved) => saved,
                    Err(err) => {
                        self.undo(connection, fulfiller.as_ref(), &target, Some(title)).await;
                        return Err(err.into());
                    }
                }
            }
            Err((err, title)) => {
                self.undo(connection, fulfiller.as_ref(), &target, title).await;
                return Err(err);
            }
        };
        let displaced: Vec<(Uuid, Uuid)> = saved.displaced;
        self.tell_removed(&displaced, library, Vec::new());
        self.tell(&saved.changed).await;
        // Read back at once, so its search shows and the connection is read
        // as one with a want on its way, not at its idle pace.
        self.inner.hooks.prompt(connection);
        Ok(Requested { request: saved.request, library })
    }

    /// The movie or show `ask` names, and what of it, once the profile is
    /// seen to see it.
    async fn target(&self, asker: &Asker, ask: &Ask) -> Result<Target, RequestError> {
        if ask.seasons.is_some() && ask.episodes.is_some() {
            return Err(RequestError::Invalid { field: "seasons", why: "requests.invalid.seasonsAndEpisodes" });
        }
        let catalog = &self.inner.catalog;
        let Some(work) = catalog.requestable(ask.work).await? else { return Err(RequestError::NotFound) };
        if !catalog.sees(&asker.access, work.id).await? {
            return Err(RequestError::NotFound);
        }
        let parts = ask.seasons.is_some() || ask.episodes.is_some();
        let (work, kind, asked) = match work.kind.as_str() {
            "movie" if parts => {
                return Err(RequestError::Invalid { field: "seasons", why: "requests.invalid.movieParts" });
            }
            "movie" => (work, Kind::Movies, Asked::all()),
            "season" if parts => {
                return Err(RequestError::Invalid { field: "seasons", why: "requests.invalid.seasonParts" });
            }
            "season" => {
                let season = work.index.and_then(|i| u32::try_from(i).ok());
                let Some(season) = season else {
                    return Err(RequestError::Invalid { field: "work", why: "requests.invalid.notRequestable" });
                };
                let Some(show) = catalog.requestable(work.root).await? else { return Err(RequestError::NotFound) };
                (show, Kind::Shows, Asked { seasons: BTreeSet::from([season]), ..Asked::default() })
            }
            "show" => {
                let asked = match (&ask.seasons, ask.episodes) {
                    (Some(seasons), _) if seasons.is_empty() || seasons.len() > SEASONS_AT_MOST => {
                        return Err(RequestError::Invalid { field: "seasons", why: "requests.invalid.seasons" });
                    }
                    (Some(seasons), _) => Asked { seasons: seasons.iter().copied().collect(), ..Asked::default() },
                    (None, Some(EpisodesAsked::Coming)) => Asked { coming: true, ..Asked::default() },
                    (None, _) => Asked::all(),
                };
                (work, Kind::Shows, asked)
            }
            _ => return Err(RequestError::Invalid { field: "work", why: "requests.invalid.notRequestable" }),
        };
        Ok(Target { work, kind, asked })
    }

    /// The library a request goes to, and its import target: one the
    /// profile sees, of the title's kind, whose import target is a
    /// connection for it; for a show already in libraries, one holding it,
    /// if any can take it. With more than one, `chosen` picks.
    async fn library_for(
        &self,
        asker: &Asker,
        target: &Target,
        chosen: Option<Uuid>,
    ) -> Result<(Uuid, ImportTarget), RequestError> {
        let mut can = self.libraries_taking(asker, target.kind).await?;
        if target.kind == Kind::Shows {
            let holding = self.inner.catalog.libraries_of_work(target.work.id).await?;
            if can.iter().any(|(l, _)| holding.contains(l)) {
                can.retain(|(l, _)| holding.contains(l));
            }
        }
        pick(can, chosen)
    }

    /// The library a request for a title that isn't here goes to, as
    /// [`Self::request`] picks it, before its work is made there
    /// (automation.md#titles-that-arent-here).
    pub async fn library_for_title(
        &self,
        asker: &Asker,
        kind: Kind,
        chosen: Option<Uuid>,
    ) -> Result<Uuid, RequestError> {
        let can = self.libraries_taking(asker, kind).await?;
        Ok(pick(can, chosen)?.0)
    }

    /// Takes back the work made for a request of a title that isn't here
    /// that then failed ([`catalog::Catalog::undo_work_for_title`]), held
    /// as requests of it are, so one made meanwhile keeps it. Whether it
    /// went.
    pub async fn take_back_title(&self, work: Uuid, kind: &str, tmdb: &str) -> Result<bool, RequestError> {
        let _held = self.hold(work).await;
        Ok(self.inner.catalog.undo_work_for_title(work, kind, tmdb).await?)
    }

    /// The libraries the profile sees of `kind`'s library kind, whose
    /// import target is a connection for it.
    async fn libraries_taking(&self, asker: &Asker, kind: Kind) -> Result<Vec<(Uuid, ImportTarget)>, RequestError> {
        Ok(self.taking(asker).await?.into_iter().filter(|(_, _, k)| *k == kind).map(|(l, i, _)| (l.id, i)).collect())
    }

    /// Each library the profile sees whose import target is a connection
    /// for its kind (Radarr for movies, Sonarr for shows), with the target
    /// and that kind.
    async fn taking(&self, asker: &Asker) -> Result<Vec<(catalog::Library, ImportTarget, Kind)>, RequestError> {
        let mut can = Vec::new();
        for (library, import) in self.inner.catalog.import_targets().await? {
            if !asker.access.sees_library(library.id) {
                continue;
            }
            if let Some(kind) = self.kind_of(import.connection).await
                && library.kind == crate::library_kind(kind)
            {
                can.push((library, import, kind));
            }
        }
        Ok(can)
    }

    /// Where the asker's requests can go: each library it sees that takes
    /// requests (its import target a Radarr connection for a movies library
    /// or Sonarr for shows), movies' first.
    pub async fn places(&self, asker: &Asker) -> Result<Vec<Place>, RequestError> {
        let mut places: Vec<Place> = self
            .taking(asker)
            .await?
            .into_iter()
            .map(|(library, _, kind)| Place { library: library.id, library_name: library.name, kind })
            .collect();
        places.sort_by_key(|p| p.kind == Kind::Shows);
        Ok(places)
    }

    /// What a Radarr or Sonarr connection gets, open or not.
    pub(crate) async fn kind_of(&self, connection: Uuid) -> Option<Kind> {
        if let Some(fulfiller) = self.open_fulfiller(connection) {
            return Some(fulfiller.kind());
        }
        let info = self.inner.connections.store().get(connection).await.ok().flatten()?;
        match info.integration.as_str() {
            "radarr" => Some(Kind::Movies),
            "sonarr" => Some(Kind::Shows),
            _ => None,
        }
    }

    /// The open fulfiller of a connection; one that's saved but not open is
    /// down.
    async fn fulfiller(&self, connection: Uuid) -> Result<Arc<dyn Fulfiller>, RequestError> {
        match self.open_fulfiller(connection) {
            Some(fulfiller) => Ok(fulfiller),
            None => {
                let failing = matches!(
                    self.inner.connections.health().get(connection),
                    Some(Health::Offline { reason, .. }) if reason.key == automation_api::FAILING
                );
                Err(self.down(connection, failing).await)
            }
        }
    }

    async fn down(&self, connection: Uuid, failing: bool) -> RequestError {
        let name = match self.inner.connections.store().get(connection).await {
            Ok(Some(info)) => info.name,
            _ => String::new(),
        };
        RequestError::ConnectionDown { connection, name, failing }
    }

    /// A fulfiller's answer, its refusal as a request's.
    async fn there<T>(&self, connection: Uuid, answer: Result<T, FulfillerError>) -> Result<T, RequestError> {
        match answer {
            Ok(value) => Ok(value),
            Err(err) => Err(self.refused(connection, err).await),
        }
    }

    /// A fulfiller's refusal as a request's.
    async fn refused(&self, connection: Uuid, err: FulfillerError) -> RequestError {
        match err {
            FulfillerError::Refused | FulfillerError::Unavailable(_) | FulfillerError::Failing(_) => {
                tracing::info!(%connection, "a request can't reach its fulfiller: {err}");
                self.down(connection, matches!(err, FulfillerError::Failing(_))).await
            }
            FulfillerError::NotFound => RequestError::Invalid { field: "work", why: "requests.invalid.notFoundThere" },
            FulfillerError::Rejected(said) => {
                tracing::warn!(%connection, "a fulfiller refused a request: {said}");
                RequestError::Invalid { field: "work", why: "requests.invalid.refusedThere" }
            }
            FulfillerError::Exists(_) | FulfillerError::Malformed(_) => {
                RequestError::Failed(AutomationError::Fulfiller(err.to_string()))
            }
        }
    }

    /// Sends a request to its fulfiller: adds the title, monitoring and
    /// looking for what's asked, or, for one it has, monitors and looks for
    /// that too, keeping first what it monitored before any request; what it
    /// still says it has a file of, once it has rescanned it. The title, and
    /// whether it added it; on failure, the same of the title it touched, if
    /// any, to undo.
    async fn send(
        &self,
        connection: Uuid,
        fulfiller: &dyn Fulfiller,
        ids: &TitleIds,
        sending: &Sending,
        root_folder: Option<String>,
    ) -> Result<(TitleId, bool), (RequestError, Option<(TitleId, bool)>)> {
        let Sending { parts, again, search, wanted } = sending;
        let found = self.there(connection, fulfiller.title(ids).await).await.map_err(|e| (e, None))?;
        let title = match found {
            Some(title) => title,
            None => {
                let first = parts.first().cloned().unwrap_or(Part::Whole);
                let add = Add { ids: ids.clone(), part: first, search: true, root_folder };
                match fulfiller.add(&add).await {
                    Ok(added) => {
                        crate::titles::keep(&self.inner.db, connection, added.id, true, &Prior::default())
                            .await
                            .map_err(|e| (e.into(), Some((added.id, true))))?;
                        for part in parts.iter().skip(1) {
                            // Its episodes aren't listed yet: monitored and
                            // looked for once they are.
                            let asked = match part {
                                Part::Episodes(named) => {
                                    crate::titles::pend(&self.inner.db, connection, added.id, named)
                                        .await
                                        .map_err(RequestError::from)
                                }
                                part => self.monitor(connection, fulfiller, added.id, part).await,
                            };
                            asked.map_err(|e| (e, Some((added.id, true))))?;
                        }
                        return Ok((added.id, true));
                    }
                    // Added meanwhile, by someone else: monitored as one it had.
                    Err(FulfillerError::Exists(_)) => {
                        let found = fulfiller.title(ids).await.and_then(|t| t.ok_or(FulfillerError::NotFound));
                        self.there(connection, found).await.map_err(|e| (e, None))?
                    }
                    Err(err) => return Err((self.refused(connection, err).await, None)),
                }
            }
        };
        let touched = |e| (e, Some((title.id, false)));
        crate::titles::keep(&self.inner.db, connection, title.id, false, &Prior::of(&title))
            .await
            .map_err(|e| touched(e.into()))?;
        let listed = if again.is_empty() && !rescans::may_have(&title, wanted) {
            Vec::new()
        } else {
            self.there(connection, fulfiller.episodes(title.id).await).await.map_err(touched)?
        };
        if !again.is_empty() {
            // Those it lists: one it doesn't is monitored with its season once it does.
            let again = again.iter().filter(|n| listed.iter().any(|e| (e.season, e.number) == **n)).copied().collect();
            self.monitor(connection, fulfiller, title.id, &Part::Episodes(again)).await.map_err(touched)?;
        }
        let search = search.as_ref().unwrap_or(parts);
        self.monitor_all(connection, fulfiller, title.id, parts).await.map_err(touched)?;
        if let Some(had) = rescans::had(&title, wanted, &listed)
            && self.rescan(connection, fulfiller, title.id, had, search).await.map_err(|e| touched(e.into()))?
        {
            // Looked for once that's done.
            return Ok((title.id, false));
        }
        self.search_all(connection, fulfiller, title.id, search).await.map_err(touched)?;
        Ok((title.id, false))
    }

    async fn monitor_all(
        &self,
        connection: Uuid,
        fulfiller: &dyn Fulfiller,
        title: TitleId,
        parts: &[Part],
    ) -> Result<(), RequestError> {
        for part in parts {
            self.monitor(connection, fulfiller, title, part).await?;
        }
        Ok(())
    }

    async fn search_all(
        &self,
        connection: Uuid,
        fulfiller: &dyn Fulfiller,
        title: TitleId,
        parts: &[Part],
    ) -> Result<(), RequestError> {
        for part in parts {
            self.there(connection, fulfiller.search(title, part).await).await?;
        }
        Ok(())
    }

    /// Sends what merges gave requests that `connection` wasn't asked for
    /// yet, held as removing a request holds it. It stops at a service
    /// that's down, to try again at the next read. What it refuses outright
    /// is let go, and what it answers unreadably or fails at is tried again
    /// later, as [`Self::release_gone`] does; let go, its wants failed, to
    /// ask again.
    pub(crate) async fn send_merged(&self, connection: Uuid, fulfiller: &dyn Fulfiller) -> Result<(), RequestError> {
        let catalog = &self.inner.catalog;
        if catalog.requests_to_send(connection).await?.is_empty() {
            return Ok(());
        }
        // Read again under the lock in case another read or removal won.
        let _sending = self.hold(connection).await;
        let pending = catalog.requests_to_send(connection).await?;
        let ids: Vec<_> = pending.iter().map(|p| p.work).collect();
        let works = catalog.requestables(&ids).await?;
        for merged in pending {
            let Some(work) = works.get(&merged.work) else { continue };
            let unsent = self.wants_unsent(connection, fulfiller.kind(), &merged).await?;
            // Nothing for it but wants another connection is getting.
            if merged.asked.is_empty() && unsent.is_empty() {
                catalog.sent_request_parts(merged.id).await?;
                continue;
            }
            let sent = match self.there(connection, fulfiller.title(&title_ids(work)).await).await {
                Ok(Some(title)) => self.send_parts(connection, fulfiller, &title, &merged, &unsent).await,
                // Taken out of the service: not put back.
                Ok(None) => Ok(()),
                Err(down @ RequestError::ConnectionDown { .. }) => return Err(down),
                Err(err) => Err(err),
            };
            match sent {
                Ok(()) => {}
                Err(err @ RequestError::Invalid { .. }) => {
                    tracing::warn!(%connection, "a merged request is refused there: {err}");
                    self.fail_unsent(connection, &unsent).await?;
                }
                // It answered for the title, so the others may be sent.
                Err(
                    err @ (RequestError::ConnectionDown { .. } | RequestError::Failed(AutomationError::Fulfiller(_))),
                ) => {
                    if catalog.retry_request_parts(merged.id).await? {
                        tracing::warn!(%connection, "a merged request isn't sent yet: {err}");
                        continue;
                    }
                    tracing::warn!(%connection, "a merged request can't be sent, and is let go: {err}");
                    self.fail_unsent(connection, &unsent).await?;
                }
                Err(err) => return Err(err),
            }
            catalog.sent_request_parts(merged.id).await?;
        }
        Ok(())
    }

    /// Has `title` monitored and looked for as `merged` says. One put back
    /// in the service since is the requests' title from then on.
    async fn send_parts(
        &self,
        connection: Uuid,
        fulfiller: &dyn Fulfiller,
        title: &Title,
        merged: &RequestParts,
        unsent: &[Unsent],
    ) -> Result<(), RequestError> {
        if merged.title != Some(title.id) {
            crate::titles::keep(&self.inner.db, connection, title.id, false, &Prior::of(title)).await?;
            self.inner.catalog.set_requests_title(connection, merged.work, merged.title, title.id).await?;
        }
        let mut parts = Vec::new();
        if title.kind == Kind::Movies {
            parts.push(Part::Whole);
        } else if !merged.asked.is_empty() {
            parts = parts_of(&merged.asked);
        }
        let named: Vec<(u32, u32)> = unsent.iter().filter_map(|w| w.named).collect();
        if !named.is_empty() {
            parts.push(Part::Episodes(named));
        }
        self.monitor_all(connection, fulfiller, title.id, &parts).await?;
        self.search_all(connection, fulfiller, title.id, &parts).await
    }

    /// The wants `merged` brought that `connection` is to get and hasn't
    /// begun to.
    async fn wants_unsent(
        &self,
        connection: Uuid,
        kind: Kind,
        merged: &RequestParts,
    ) -> Result<Vec<Unsent>, RequestError> {
        let catalog = &self.inner.catalog;
        let mut wants = catalog.wants_on(connection).await?;
        wants.retain(|w| merged.wants.contains(&w.id) && matches!(w.state.as_str(), "wanted" | "searching"));
        if wants.is_empty() || kind == Kind::Movies {
            return Ok(wants.iter().map(|w| Unsent { want: w.id, since: w.since, named: None }).collect());
        }
        let today = self.inner.context.today();
        let episodes = catalog.episodes_to_request(merged.work).await?;
        Ok(wants
            .iter()
            .map(|w| {
                // Out since it was asked for as coming: the service counts
                // it as coming no more.
                let named = episodes.iter().find(|e| {
                    e.id == w.work
                        && !merged.asked.asks_season(e.season)
                        && e.date.as_deref().is_some_and(|d| d <= today.as_str())
                });
                Unsent { want: w.id, since: w.since, named: named.map(|e| (e.season, e.number)) }
            })
            .collect())
    }

    /// Fails the wants the service won't be asked for, so they can be asked
    /// for again.
    async fn fail_unsent(&self, connection: Uuid, unsent: &[Unsent]) -> Result<(), RequestError> {
        Ok(self.fail_wants(connection, unsent.iter().map(|w| (w.want, w.since)), None).await?)
    }

    /// Fails `wants`, each with when it was made, where they still are as
    /// they were read, and says `why`.
    pub(crate) async fn fail_wants(
        &self,
        connection: Uuid,
        wants: impl Iterator<Item = (Uuid, i64)>,
        why: Option<&str>,
    ) -> Result<(), AutomationError> {
        let failed = WantProgress { state: "failed", note: why.map(str::to_owned), progress: None, done_at: None };
        let mut changed = Vec::new();
        for (want, since) in wants {
            if self.inner.catalog.set_want_progress(connection, want, since, &failed).await? {
                changed.push(want);
            }
        }
        self.tell(&changed).await;
        Ok(())
    }

    /// After a request failed part-way: with no other request for the
    /// title through the connection (the profile's own, before widening,
    /// included), a title it added is taken out again, and one it had is
    /// given back as it was, and what was kept of it forgotten; otherwise
    /// what it newly monitored that no request asks for is unmonitored. At best: what can't be undone now stays, and
    /// the hourly mirror reads it as Radarr's or Sonarr's own.
    async fn undo(&self, connection: Uuid, fulfiller: &dyn Fulfiller, target: &Target, title: Option<(TitleId, bool)>) {
        let Some((title, added)) = title else { return };
        let others: Vec<RequestRow> =
            match self.inner.catalog.requests_of_title(connection, title, target.work.id).await {
                Ok(others) => others,
                Err(err) => {
                    tracing::warn!(%connection, "a failed request can't be undone: {err}");
                    return;
                }
            };
        let undone = if others.is_empty() && added {
            if let Err(err) = fulfiller.remove(title).await {
                tracing::warn!(%connection, "a title a failed request added can't be taken out: {err}");
            }
            crate::titles::forget(&self.inner.db, connection, title).await.map_err(RequestError::from)
        } else {
            let still = others.iter().fold(Asked::default(), |still, other| still.with(&other.asked));
            match fulfiller.title(&title_ids(&target.work)).await {
                Ok(Some(found)) => {
                    let record = crate::titles::get(&self.inner.db, connection, title).await.ok().flatten();
                    let prior = record.map_or_else(|| Prior::of(&found), |r| r.prior);
                    // Given back as it was before any request, as removing
                    // the last request does.
                    let given_back = if others.is_empty() && !prior.monitored {
                        self.there(connection, fulfiller.monitor(title, &Part::Whole, false).await).await
                    } else {
                        self.unmonitor_rest(connection, fulfiller, &found, &target.asked, &still, &prior).await
                    };
                    if others.is_empty() {
                        given_back
                            .and(crate::titles::forget(&self.inner.db, connection, title).await.map_err(Into::into))
                    } else {
                        given_back
                    }
                }
                Ok(None) => Ok(()),
                Err(err) => Err(self.refused(connection, err).await),
            }
        };
        if let Err(err) = undone {
            tracing::warn!(%connection, "a failed request can't be undone: {err}");
        }
    }

    /// Unmonitors a show's seasons, and its coming episodes, that `gone`
    /// asked for and neither `still` nor the title before any request did.
    async fn unmonitor_rest(
        &self,
        connection: Uuid,
        fulfiller: &dyn Fulfiller,
        title: &Title,
        gone: &Asked,
        still: &Asked,
        prior: &Prior,
    ) -> Result<(), RequestError> {
        if title.kind != Kind::Shows {
            return Ok(());
        }
        let seasons = unasked(title, gone, still, prior);
        if !seasons.is_empty() {
            self.there(connection, fulfiller.monitor(title.id, &Part::Seasons(seasons), false).await).await?;
        }
        if gone.coming && !still.all && !still.coming && !prior.monitored {
            self.there(connection, fulfiller.monitor(title.id, &Part::Coming, false).await).await?;
        }
        Ok(())
    }

    /// Monitors `part` of a title. Episodes Sonarr doesn't list yet are
    /// kept, to monitor once it does ([`crate::reads`]).
    async fn monitor(
        &self,
        connection: Uuid,
        fulfiller: &dyn Fulfiller,
        title: TitleId,
        part: &Part,
    ) -> Result<(), RequestError> {
        match fulfiller.monitor(title, part, true).await {
            Ok(()) => Ok(()),
            Err(err)
                if err.may_pass()
                    && let Part::Episodes(episodes) = part =>
            {
                crate::titles::pend(&self.inner.db, connection, title, episodes).await?;
                Ok(())
            }
            Err(err) => Err(self.refused(connection, err).await),
        }
    }

    /// A profile's requests (`Some`), or everyone's.
    pub async fn requests(&self, profile: Option<Uuid>) -> Result<Vec<RequestRow>, AutomationError> {
        Ok(self.inner.catalog.requests(profile).await?)
    }

    /// Removes a request: whoever made it (`asker`), or an administrator
    /// (`admin`). In Radarr or Sonarr, only what no other request covers is
    /// unmonitored, never what was monitored before any request; a title a
    /// request added, with no file yet, is taken out with the last of them.
    /// Files are never deleted. With the service down, nothing changes.
    pub async fn remove_request(&self, asker: Uuid, admin: bool, id: Uuid) -> Result<(), RequestError> {
        let (request, _held) = self.held(id).await?;
        if !admin && request.profile != asker {
            return Err(RequestError::NotFound);
        }
        let (gone, kept) = self.take_out(&request).await?;
        // Gone for its profile, whether or not others still ask.
        self.tell_removed(&gone, request.library, vec![request.profile]);
        self.tell_removed(&kept, request.library, vec![request.profile]);
        self.tell(&kept.iter().map(|(want, _)| *want).collect::<Vec<_>>()).await;
        Ok(())
    }

    /// Removes a request whose wants were all done before `before`, one of
    /// them failed, as [`Self::remove_request`] does: unless, once it's held,
    /// it was asked for again or its show goes on.
    pub(crate) async fn remove_failed(&self, id: Uuid, before: i64) -> Result<(), RequestError> {
        let catalog = &self.inner.catalog;
        let (request, _held) = self.held(id).await?;
        let more = self.missing(&request, &self.unwanted(&request).await?).await?;
        let complete = if more.is_empty() { vec![id] } else { Vec::new() };
        if !catalog.requests_failed_before(before, &complete).await?.contains(&id) {
            return Ok(());
        }
        let (_, kept) = self.take_out(&request).await?;
        self.tell_left(&request);
        self.tell(&kept.into_iter().map(|(want, _)| want).collect::<Vec<_>>()).await;
        Ok(())
    }

    /// The request, its work held as it is once held: a merge may move it
    /// between.
    async fn held(&self, id: Uuid) -> Result<(RequestRow, OwnedMutexGuard<()>), RequestError> {
        let catalog = &self.inner.catalog;
        loop {
            let Some(work) = catalog.request(id).await?.map(|r| r.work) else { return Err(RequestError::NotFound) };
            let held = self.hold(work).await;
            match catalog.request(id).await? {
                Some(request) if request.work == work => return Ok((request, held)),
                Some(_) => {}
                None => return Err(RequestError::NotFound),
            }
        }
    }

    /// Undoes `request`, held, in its service, then removes it: its wants
    /// that went, and those that stay, each with its work.
    async fn take_out(&self, request: &RequestRow) -> Result<(Vec<(Uuid, Uuid)>, Vec<(Uuid, Uuid)>), RequestError> {
        let _sending = self.hold(request.connection).await;
        self.release(request).await?;
        self.inner.catalog.remove_request(request.id).await?.ok_or(RequestError::NotFound)
    }

    /// Undoes in Radarr or Sonarr, through the connection it was sent to,
    /// what `request` alone asked of a title.
    async fn release(&self, request: &RequestRow) -> Result<(), RequestError> {
        let connection = request.connection;
        if self.kind_of(connection).await.is_none() {
            return Ok(());
        }
        // A connection taken away: nothing there to undo.
        if self.inner.connections.store().get(connection).await.map_err(AutomationError::from)?.is_none() {
            return Ok(());
        }
        let fulfiller = self.fulfiller(connection).await?;
        let Some(work) = self.inner.catalog.requestable(request.work).await? else { return Ok(()) };
        let Some(title) = self.there(connection, fulfiller.title(&title_ids(&work)).await).await? else {
            return Ok(());
        };
        let going = Going { asked: &request.asked, work: request.work, leaving: Some(request.id), pending: &[] };
        self.give_back(connection, fulfiller.as_ref(), &title, going).await
    }

    /// Undoes in Radarr or Sonarr what `going` alone asked of `title`,
    /// once its request is leaving or gone: with no other request for the
    /// title through the connection (of its work, or another work of the
    /// same title, or one gone still to be undone), one a request added with no file yet is taken out,
    /// and one it had is given back as it was before any request;
    /// otherwise only what no other request asks for is unmonitored, never
    /// what was monitored before any request. The caller holds the
    /// connection.
    async fn give_back(
        &self,
        connection: Uuid,
        fulfiller: &dyn Fulfiller,
        title: &Title,
        going: Going<'_>,
    ) -> Result<(), RequestError> {
        let Going { asked, work, leaving, pending } = going;
        let record = crate::titles::get(&self.inner.db, connection, title.id).await?;
        let prior = record.as_ref().map(|r| r.prior.clone()).unwrap_or_else(|| Prior::of(title));
        // The others still asking for the title through this connection,
        // and those gone that are still to be given back after this one.
        let mut still = pending.iter().fold(Asked::default(), |still, p| still.with(p));
        let mut others = !pending.is_empty();
        for other in self.inner.catalog.requests_of_title(connection, title.id, work).await? {
            if Some(other.id) != leaving {
                still = still.with(&other.asked);
                others = true;
            }
        }
        // A show has a file once any of its episodes has.
        let no_file = !title.has_file && title.seasons.iter().all(|s| s.files == 0);
        if !others && record.as_ref().is_some_and(|r| r.added) && no_file {
            match fulfiller.remove(title.id).await {
                Ok(()) | Err(FulfillerError::NotFound) => {}
                Err(err) => return Err(self.refused(connection, err).await),
            }
        } else if !others && !prior.monitored {
            self.there(connection, fulfiller.monitor(title.id, &Part::Whole, false).await).await?;
        } else {
            self.unmonitor_rest(connection, fulfiller, title, asked, &still, &prior).await?;
        }
        if !others {
            crate::titles::forget(&self.inner.db, connection, title.id).await?;
        }
        Ok(())
    }

    /// Has each connection with requests that went with their profile or
    /// library read soon, which releases them ([`Self::release_gone`]).
    pub async fn release_soon(&self) {
        match self.inner.catalog.released_connections().await {
            Ok(connections) => {
                for connection in connections {
                    self.inner.hooks.prompt(connection);
                }
            }
            Err(err) => tracing::warn!("requests to release can't be read: {err}"),
        }
    }

    /// Releases, through `connection`, the requests that went with their
    /// profile or library, as removing each would have, the first first;
    /// those of one title each counting the ones after it, and those
    /// waiting to be tried again, as still asking.
    /// It stops at one that can't be now (the service down), to try again
    /// at the next read; one the service refuses outright is let go, and
    /// one it answers unreadably is tried again later, at most
    /// [`catalog::RELEASE_TRIES_AT_MOST`] times.
    pub(crate) async fn release_gone(&self, connection: Uuid, fulfiller: &dyn Fulfiller) -> Result<(), RequestError> {
        let catalog = &self.inner.catalog;
        if catalog.released_requests(connection).await?.iter().all(|r| r.waiting) {
            return Ok(());
        }
        // Read again once held, so two reads at once don't both take them.
        let _sending = self.hold(connection).await;
        let mut released = catalog.released_requests(connection).await?;
        if released.iter().all(|r| r.waiting) {
            return Ok(());
        }
        // Several, or one whose title was kept, are found in one list of
        // what the service has, not one call each; one alone by its ids.
        let mut listed = None;
        if released.iter().filter(|r| !r.waiting).count() > 1 {
            listed = Some(self.listed(connection, fulfiller).await?);
        }
        for n in 0..released.len() {
            if released[n].waiting {
                continue;
            }
            let id = released[n].id;
            match self.release_one(connection, fulfiller, &mut listed, &released, n).await {
                Ok(()) => {}
                // Refused there for good: let go.
                Err(err @ RequestError::Invalid { .. }) => {
                    tracing::warn!(%connection, "a request gone with its profile or library can't be undone there: {err}");
                }
                // An answer that can't be read: tried again later, less
                // often each time, and let go after its last try; the
                // others going on.
                Err(err @ RequestError::Failed(AutomationError::Fulfiller(_))) => {
                    if catalog.retry_released(id).await? {
                        // Waiting now: it still asks, for those after it.
                        released[n].waiting = true;
                        tracing::warn!(%connection, "a request gone with its profile or library isn't undone yet: {err}");
                    } else {
                        tracing::warn!(%connection, "a request gone with its profile or library can't be undone there, and is let go: {err}");
                    }
                    continue;
                }
                Err(err) => return Err(err),
            }
            catalog.forget_released(id).await?;
        }
        Ok(())
    }

    /// The titles `connection`'s service has; `None` when it answers
    /// something that can't be read, as each is looked for by its ids then.
    async fn listed(&self, connection: Uuid, fulfiller: &dyn Fulfiller) -> Result<Option<Vec<Title>>, RequestError> {
        match fulfiller.titles().await {
            Ok(listed) => Ok(Some(listed)),
            Err(err) if err == FulfillerError::Refused || err.may_pass() => Err(self.refused(connection, err).await),
            Err(err) => {
                tracing::warn!(%connection, "its titles can't be listed to undo requests gone: {err}");
                Ok(None)
            }
        }
    }

    /// Gives back `gone` of the title it was sent to, if that's still
    /// there: by that title, kept, in `listed` (read when it's needed), or
    /// by its work's ids: `released`'s `n`th. Those after it, and those
    /// before it waiting to be tried again, found as the same title still
    /// ask.
    async fn release_one(
        &self,
        connection: Uuid,
        fulfiller: &dyn Fulfiller,
        listed: &mut Option<Option<Vec<Title>>>,
        released: &[ReleasedRequest],
        n: usize,
    ) -> Result<(), RequestError> {
        let gone = &released[n];
        let ids = released_ids(gone);
        if gone.title.is_some() && listed.is_none() {
            *listed = Some(self.listed(connection, fulfiller).await?);
        }
        let list = listed.as_ref().and_then(Option::as_ref);
        let found = match (gone.title, list) {
            (Some(id), Some(list)) => list.iter().find(|t| t.id == id).cloned(),
            (None, Some(list)) => list.iter().find(|t| same_title(&ids, &t.ids)).cloned(),
            (_, None) if ids.tmdb.is_none() && ids.tvdb.is_none() && ids.imdb.is_none() => None,
            (_, None) => match fulfiller.title(&ids).await {
                // Another title now: not the one it went to.
                Ok(found) => found.filter(|t| gone.title.is_none_or(|id| id == t.id)),
                Err(FulfillerError::NotFound) => None,
                Err(err) => return Err(self.refused(connection, err).await),
            },
        };
        // Taken out of the service meanwhile: nothing there to give back.
        let Some(title) = found else { return Ok(()) };
        let pending: Vec<&Asked> = released
            .iter()
            .enumerate()
            .filter(|&(m, r)| m > n || (m < n && r.waiting))
            .map(|(_, r)| r)
            .filter(|r| match r.title {
                Some(id) => id == title.id,
                None => same_title(&released_ids(r), &title.ids),
            })
            .map(|r| &r.asked)
            .collect();
        let going = Going { asked: &gone.asked, work: gone.work, leaving: None, pending: &pending };
        self.give_back(connection, fulfiller, &title, going).await
    }

    /// Tells the event stream of `wants`, as they are now: not a request's
    /// that no one asks for any more.
    pub(crate) async fn tell(&self, wants: &[Uuid]) {
        if wants.is_empty() || self.inner.changes.receiver_count() == 0 {
            return;
        }
        let listed = match self.inner.catalog.wants_of(wants).await {
            Ok(listed) => listed,
            Err(err) => {
                tracing::warn!("wants that changed can't be read to tell of them: {err}");
                return;
            }
        };
        for want in listed.into_values().filter(|w| w.reason != "request" || !w.by.is_empty()) {
            let _ = self.inner.changes.send(WantChange {
                want: want.id,
                work: want.work,
                library: want.library,
                state: want.state,
                profiles: want.by,
            });
        }
    }
}

/// A want a merge gave a request, that its service hasn't begun to get
/// ([`Automation::wants_unsent`]).
struct Unsent {
    want: Uuid,
    since: i64,
    /// An episode to ask for by its season and number, as no part sent
    /// covers it.
    named: Option<(u32, u32)>,
}

/// The ids a released request's work had.
fn released_ids(gone: &ReleasedRequest) -> TitleIds {
    TitleIds { tmdb: gone.tmdb, tvdb: gone.tvdb, imdb: gone.imdb.clone() }
}

/// Whether `ids` (a work's) and `title`'s share one.
fn same_title(ids: &TitleIds, title: &TitleIds) -> bool {
    (ids.tmdb.is_some() && title.tmdb == ids.tmdb)
        || (ids.tvdb.is_some() && title.tvdb == ids.tvdb)
        || (ids.imdb.is_some() && title.imdb == ids.imdb)
}

/// A request given back ([`Automation::give_back`]): what it asked, of
/// which work; its id while it's `leaving`; and the asks of those gone of
/// the same title still to be given back after it (`pending`).
struct Going<'a> {
    asked: &'a Asked,
    work: Uuid,
    leaving: Option<Uuid>,
    pending: &'a [&'a Asked],
}

/// Of the libraries that `can` take a request, the one `chosen`, or the
/// only one.
fn pick(mut can: Vec<(Uuid, ImportTarget)>, chosen: Option<Uuid>) -> Result<(Uuid, ImportTarget), RequestError> {
    match (chosen, can.len()) {
        (Some(chosen), _) => can.into_iter().find(|(l, _)| *l == chosen).ok_or(RequestError::NoLibrary),
        (None, 0) => Err(RequestError::NoLibrary),
        (None, 1) => can.pop().ok_or(RequestError::NoLibrary),
        (None, _) => Err(RequestError::Invalid { field: "library", why: "requests.invalid.pickLibrary" }),
    }
}

/// The ids a fulfiller finds a work's title by.
pub(crate) fn title_ids(work: &Requestable) -> TitleIds {
    TitleIds { tmdb: work.tmdb, tvdb: work.tvdb, imdb: work.imdb.clone() }
}

/// What a fulfiller is asked to monitor and look for, for `asked`.
fn parts_of(asked: &Asked) -> Vec<Part> {
    let mut parts = Vec::new();
    if asked.all {
        parts.push(Part::Whole);
    }
    if !asked.seasons.is_empty() {
        parts.push(Part::Seasons(asked.seasons.iter().copied().collect()));
    }
    if asked.coming {
        parts.push(Part::Coming);
    }
    if parts.is_empty() {
        parts.push(Part::Whole);
    }
    parts
}

/// The seasons of `title` that `gone` asked for and `still` doesn't, and
/// weren't monitored before any request.
fn unasked(title: &Title, gone: &Asked, still: &Asked, prior: &Prior) -> Vec<u32> {
    title
        .seasons
        .iter()
        .map(|s| s.number)
        .filter(|n| gone.asks_season(*n) && !still.asks_season(*n) && !prior.seasons.contains(n))
        .collect()
}

#[cfg(test)]
mod tests {
    use automation_api::SeasonState;

    use super::*;

    fn show(seasons: &[u32]) -> Title {
        Title {
            id: 1,
            kind: Kind::Shows,
            ids: TitleIds::default(),
            name: String::new(),
            year: None,
            monitored: true,
            has_file: false,
            seasons: seasons
                .iter()
                .map(|n| SeasonState { number: *n, monitored: true, episodes: 1, files: 0 })
                .collect(),
            path: None,
            added: None,
        }
    }

    fn seasons(numbers: &[u32]) -> Asked {
        Asked { seasons: numbers.iter().copied().collect(), ..Asked::default() }
    }

    #[test]
    fn only_what_no_other_request_asks_for_is_unmonitored() {
        let title = show(&[0, 1, 2, 3]);
        let none = Prior::default();
        assert_eq!(unasked(&title, &seasons(&[1, 2]), &seasons(&[2]), &none), vec![1]);
        assert_eq!(unasked(&title, &Asked::all(), &seasons(&[2]), &none), vec![1, 3], "not specials");
        assert_eq!(unasked(&title, &seasons(&[0, 1]), &Asked::all(), &none), vec![0], "the whole show has no specials");
        let before = Prior { monitored: true, seasons: [1].into() };
        assert_eq!(unasked(&title, &seasons(&[1, 2]), &Asked::default(), &before), vec![2], "never what was");
    }

    #[test]
    fn a_request_is_sent_as_its_parts() {
        assert_eq!(parts_of(&Asked::all()), vec![Part::Whole]);
        let specials_too = Asked::all().with(&seasons(&[0]));
        assert_eq!(parts_of(&specials_too), vec![Part::Whole, Part::Seasons(vec![0])]);
        assert_eq!(parts_of(&seasons(&[2, 1])), vec![Part::Seasons(vec![1, 2])]);
        let both = Asked { coming: true, seasons: [3].into(), all: false };
        assert_eq!(parts_of(&both), vec![Part::Seasons(vec![3]), Part::Coming]);
    }
}
