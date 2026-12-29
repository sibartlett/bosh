//! Moonfin Core 3.2.0 reads these independently of settings sync. A
//! provider id identifies a candidate, never an authorization to read it.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use accounts::TokenViewer;
use axum::Json;
use axum::extract::{FromRequestParts, Path};
use axum::http::{StatusCode, header, request::Parts};
use axum::response::{IntoResponse, Response};
use catalog::Access;
use metadata_api::ProviderError;
use metadata_tmdb::extras::rows::Row;
use metadata_tmdb::extras::{self, Company, Extras, Kind, Picture, Title};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{Caller, Jellyfin, Presented, client::Q, items};

type Result<T> = std::result::Result<T, StatusCode>;
const MISSING: StatusCode = StatusCode::NOT_FOUND;
const INVALID: StatusCode = StatusCode::BAD_REQUEST;
const OFFLINE: StatusCode = StatusCode::SERVICE_UNAVAILABLE;

pub(super) struct Source {
    connections: integrations::Connections,
    automation: automation::Automation,
    // Provider facts can be shared. Which titles a profile opened cannot.
    // Weak references expire with the connection's title cache.
    studios: Mutex<HashMap<(Uuid, Uuid), Weak<Title>>>,
}

impl Jellyfin {
    /// Share the server's open connections and request destinations.
    pub fn with_tmdb(self, connections: integrations::Connections, automation: automation::Automation) -> Self {
        let _ = self.inner.moonbase.tmdb.set(Source { connections, automation, studios: Mutex::default() });
        self
    }
}

fn status(error: ProviderError) -> StatusCode {
    match error {
        ProviderError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        ProviderError::Malformed(_) => StatusCode::BAD_GATEWAY,
        _ => OFFLINE,
    }
}

impl Source {
    async fn provider(&self) -> Result<Extras> {
        extras::connected(&self.connections).await.map_err(status)?.ok_or(OFFLINE)
    }

    /// Same rule as Search everywhere, per kind. No outside result is
    /// safe with even one library, label or age restriction.
    async fn outside(&self, jf: &Jellyfin, token: &TokenViewer, access: &Access) -> Result<Vec<&'static str>> {
        if !access.is_everything() {
            return Ok(vec![]);
        }
        let seer = &jf.inner.seer;
        let who = seer.who(token.profile).await.map_err(|_| OFFLINE)?;
        let own = seer.limits().of(token.profile).await.map_err(|_| OFFLINE)?;
        if !limits::may_request(&limits::Who { admin: token.role.is_admin(), ..who }, &own) {
            return Ok(vec![]);
        }
        let asker = automation::Asker { profile: token.profile, access: access.clone() };
        let places = self.automation.places(&asker).await.map_err(|_| OFFLINE)?;
        Ok(places.into_iter().map(|p| automation::library_kind(p.kind)).collect())
    }
}

pub(super) async fn advertise(jf: &Jellyfin, caller: &Caller, result: &mut Value) {
    let Some(source) = jf.inner.moonbase.tmdb.get() else { return };
    if !source.provider().await.is_ok_and(|p| p.ready()) {
        return;
    }
    let access = &caller.limits.access;
    let kinds = source.outside(jf, &caller.token, access).await.unwrap_or_default();
    let outside = !kinds.is_empty();
    // Core offers all movie and TV charts together. Its separate discover
    // switch would also unlock JustWatch with a device's own MDBList key.
    result["tmdbAvailable"] = json!(kinds.contains(&"movies") && kinds.contains(&"shows"));
    let local = local_access(jf, caller).await;
    let visible = match local {
        Ok(local) if local.libraries() == Some(&[]) => false,
        Ok(local) => jf.inner.catalog.seen_count(&local).await.is_ok_and(|(seen, _)| seen > 0),
        Err(_) => false,
    };
    result["tmdbDetailsSupported"] = json!(outside);
    result["tmdbThumbsSupported"] = json!(outside && jf.inner.blobs.is_some());
    result["tmdbReviewsSupported"] = json!(visible);
    result["tmdbPersonLinksSupported"] = json!(visible);
}

async fn local_access(jf: &Jellyfin, caller: &Caller) -> Result<Access> {
    let views = items::libraries(jf, caller).await.map_err(|_| OFFLINE)?;
    Ok(caller.limits.access.narrowed(views.into_iter().map(|l| l.id).collect()))
}

pub(super) struct Read {
    jf: Jellyfin,
    token: TokenViewer,
    presented: String,
    access: Access,
    local: Access,
    provider: Extras,
    q: Q,
}

impl FromRequestParts<Jellyfin> for Read {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, jf: &Jellyfin) -> std::result::Result<Self, Response> {
        let caller = Caller::from_request_parts(parts, jf).await.map_err(IntoResponse::into_response)?;
        let Presented(presented) =
            Presented::from_request_parts(parts, jf).await.map_err(IntoResponse::into_response)?;
        let q = Q::from_request_parts(parts, jf).await.map_err(IntoResponse::into_response)?;
        if ["type", "tmdbId", "imdbId", "language", "season", "episode"].iter().any(|name| q.repeated(name)) {
            return Err(INVALID.into_response());
        }
        for user in q.list("userId") {
            items::check_user(&caller, &user).map_err(IntoResponse::into_response)?;
        }
        let source = jf.inner.moonbase.tmdb.get().ok_or_else(|| OFFLINE.into_response())?;
        let provider = source.provider().await.map_err(IntoResponse::into_response)?;
        let local = local_access(jf, &caller).await.map_err(IntoResponse::into_response)?;
        let access = caller.limits.access;
        Ok(Self { jf: jf.clone(), token: caller.token, presented, access, local, provider, q })
    }
}

fn id(raw: &str) -> Result<u64> {
    extras::parse_id(raw).ok_or(INVALID)
}

fn position(q: &Q, field: &str, range: std::ops::RangeInclusive<u32>) -> Result<u32> {
    let raw = q.get(field).ok_or(INVALID)?;
    let n = raw.parse::<u32>().map_err(|_| INVALID)?;
    (range.contains(&n) && raw == n.to_string()).then_some(n).ok_or(INVALID)
}

fn private(body: impl IntoResponse) -> Response {
    ([(header::CACHE_CONTROL, "private, no-store")], body).into_response()
}

fn list(field: &str, rows: Vec<Value>) -> Response {
    let mut body = json!({"success":true});
    body[field] = Value::Array(rows);
    private(Json(body))
}

impl Read {
    fn source(&self) -> Result<&Source> {
        self.jf.inner.moonbase.tmdb.get().ok_or(OFFLINE)
    }
    fn catalog(&self) -> &catalog::Catalog {
        &self.jf.inner.catalog
    }
    async fn outside(&self) -> Result<Vec<&'static str>> {
        self.source()?.outside(&self.jf, &self.token, &self.access).await
    }
    fn language(&self) -> Result<&str> {
        match self.q.first("language") {
            None | Some("system") => Ok("en-US"),
            Some(lang) if catalog::is_language(lang) => Ok(lang),
            _ => Err(INVALID),
        }
    }
    fn kind(&self) -> Result<Kind> {
        match self.q.get("type") {
            Some("movie") => Ok(Kind::Movie),
            Some("tv") => Ok(Kind::Tv),
            _ => Err(INVALID),
        }
    }
    fn tmdb(&self) -> Result<u64> {
        id(self.q.get("tmdbId").ok_or(INVALID)?)
    }

    // A provider round trip can outlast the sign-in, its limits or the
    // connection. Recheck all three before checking the source again.
    async fn current(&self) -> Result<()> {
        let token = self
            .jf
            .inner
            .accounts
            .jellyfin_token_checked(&self.presented)
            .await
            .map_err(|_| OFFLINE)?
            .filter(|t| t.id == self.token.id && t.profile == self.token.profile)
            .ok_or(StatusCode::UNAUTHORIZED)?;
        let limits = self.jf.limits_of(&token).await.map_err(|_| OFFLINE)?;
        if token.role != self.token.role || limits.access != self.access {
            return Err(MISSING);
        }
        if !self.provider.same_connection(&self.source()?.provider().await?) {
            return Err(OFFLINE);
        }
        Ok(())
    }

    /// A local match always wins, even when hidden or missing its copy.
    async fn matched_work(&self, kind: Kind, provider: &str, value: &str) -> Result<Option<Uuid>> {
        let found = self.catalog().work_by_provider_id(kind.catalog(), provider, value).await.map_err(|_| OFFLINE)?;
        if let Some(work) = found
            && !self.catalog().sees(&self.local, work).await.map_err(|_| OFFLINE)?
        {
            return Err(MISSING);
        }
        Ok(found)
    }

    async fn preview_work(&self, kind: Kind, provider: &str, value: &str) -> Result<Option<Uuid>> {
        let found = self.matched_work(kind, provider, value).await?;
        if found.is_none() {
            let kinds = self.outside().await?;
            if !kinds.contains(&library(kind)) {
                return Err(MISSING);
            }
        }
        Ok(found)
    }

    async fn local_work(&self, kind: Kind, id: u64) -> Result<Uuid> {
        self.matched_work(kind, "tmdb", &id.to_string()).await?.ok_or(MISSING)
    }

    // Bound the wait for a permit as well as the network request.
    async fn ask<T>(&self, request: impl Future<Output = metadata_api::Result<Option<T>>>) -> Result<T> {
        match tokio::time::timeout(metadata::not_here::WAITS_AT_MOST, request).await {
            Ok(Ok(value)) => value.ok_or(MISSING),
            Err(_) | Ok(Err(ProviderError::Unavailable(_))) => {
                self.provider.unavailable();
                Err(OFFLINE)
            }
            Ok(Err(error)) => Err(status(error)),
        }
    }

    async fn title(&self, kind: Kind, id: u64) -> Result<Arc<Title>> {
        let language = metadata::not_here::language(self.catalog()).await.map_err(|_| OFFLINE)?;
        self.ask(self.provider.title(kind, id, &language)).await
    }

    async fn preview(&self, thumb: bool) -> Result<Response> {
        let kind = self.kind()?;
        let (id, imdb) = if self.q.first("tmdbId").is_some() {
            (self.tmdb()?, None)
        } else {
            let imdb = self.q.get("imdbId").filter(|v| metadata_tmdb::is_imdb(v)).ok_or(INVALID)?;
            let local = self.preview_work(kind, "imdb", imdb).await?;
            let id = self.ask(self.provider.by_imdb(kind, imdb)).await?;
            (id, Some((imdb, local)))
        };
        let work = self.preview_work(kind, "tmdb", &id.to_string()).await?;
        if imdb.is_some_and(|(_, local)| local.is_some() && local != work) {
            return Err(MISSING);
        }
        let title = self.title(kind, id).await?;
        if work.is_none() && !title.discoverable {
            return Err(MISSING);
        }
        let response = if thumb {
            self.image(title.thumb.as_ref().ok_or(MISSING)?, false).await?
        } else {
            private(Json(json!({
                "overview":title.overview, "genres":title.genres, "rating":title.rating,
                "runTimeTicks":title.minutes.map(|n| i64::from(n) * 60_000 * items::TICKS_PER_MS),
                "backdropPath":title.backdrop, "logoPath":title.logo, "trailerUrl":title.trailer,
            })))
        };
        self.current().await?;
        if self.preview_work(kind, "tmdb", &id.to_string()).await? != work {
            return Err(MISSING);
        }
        if let Some((imdb, local)) = imdb
            && self.preview_work(kind, "imdb", imdb).await? != local
        {
            return Err(MISSING);
        }
        Ok(response)
    }

    async fn image(&self, picture: &Picture, png: bool) -> Result<Response> {
        let blobs = self.jf.inner.blobs.as_ref().ok_or(OFFLINE)?;
        let hash = picture.blob.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let cached = match hash {
            Some(hash) => blobs.read(&hash).await.map_err(|_| OFFLINE)?,
            None => None,
        };
        let fresh = cached.is_none();
        let bytes = match cached {
            Some(bytes) => bytes,
            None => self.ask(self.provider.picture(picture)).await?,
        };
        let (format, width, height) = metadata::picture::read(&bytes).ok_or(MISSING)?;
        if !matches!(format, metadata::picture::Format::Png | metadata::picture::Format::Jpeg)
            || (png && format != metadata::picture::Format::Png)
            || u64::from(width) * u64::from(height) > metadata::resize::MAX_PIXELS
        {
            return Err(MISSING);
        }
        if fresh {
            let hash = blobs.put(bytes.clone()).await.map_err(|_| OFFLINE)?;
            *picture.blob.lock().unwrap_or_else(PoisonError::into_inner) = Some(hash);
        }
        Ok(private(([(header::CONTENT_TYPE, format.content_type())], bytes)))
    }

    async fn episodes(&self, id: u64, season: u32) -> Result<HashSet<u32>> {
        let show = self.local_work(Kind::Tv, id).await?;
        let (_, episodes) = self
            .catalog()
            .season_episodes(&self.local, show, i64::from(season))
            .await
            .map_err(|_| OFFLINE)?
            .ok_or(MISSING)?;
        Ok(episodes.into_iter().filter_map(|e| u32::try_from(e.number?).ok()).collect())
    }

    async fn ratings(&self, single: bool) -> Result<Response> {
        let id = self.tmdb()?;
        let season = position(&self.q, "season", 0..=9999)?;
        let episode = single.then(|| position(&self.q, "episode", 1..=99999)).transpose()?;
        let visible = self.episodes(id, season).await?;
        if visible.is_empty() || episode.is_some_and(|n| !visible.contains(&n)) {
            return Err(MISSING);
        }
        let ratings = self.ask(self.provider.ratings(id, season)).await?;
        self.current().await?;
        let visible = self.episodes(id, season).await?;
        if visible.is_empty() {
            return Err(MISSING);
        }
        let mut allowed = ratings.iter().filter(|(n, _)| visible.contains(n));
        if let Some(n) = episode {
            let (_, score) = allowed.find(|(e, _)| *e == n).ok_or(MISSING)?;
            return Ok(private(Json(json!({"success":true,"voteAverage":score}))));
        }
        let episodes: Vec<_> = allowed.map(|(n, score)| json!({"episodeNumber":n,"voteAverage":score})).collect();
        Ok(list("episodes", episodes))
    }

    async fn person(&self, id: u64) -> Result<()> {
        self.catalog()
            .sees_person_by_id(&self.local, "tmdb", &id.to_string())
            .await
            .map_err(|_| OFFLINE)?
            .then_some(())
            .ok_or(MISSING)
    }
}

pub(super) async fn details(read: Read) -> Result<Response> {
    read.preview(false).await
}
pub(super) async fn thumb(read: Read) -> Result<Response> {
    read.preview(true).await
}
pub(super) async fn episode_rating(read: Read) -> Result<Response> {
    read.ratings(true).await
}
pub(super) async fn season_ratings(read: Read) -> Result<Response> {
    read.ratings(false).await
}

pub(super) async fn next_episode(read: Read) -> Result<Response> {
    let id = read.tmdb()?;
    read.local_work(Kind::Tv, id).await?;
    let title = read.title(Kind::Tv, id).await?;
    let next = title
        .next
        .as_ref()
        .filter(|n| n.date.len() == 10 && n.date.parse::<jiff::civil::Date>().is_ok())
        .ok_or(MISSING)?;
    read.current().await?;
    if !read.episodes(id, next.season).await?.contains(&next.episode) {
        return Err(MISSING);
    }
    Ok(private(Json(
        json!({"success":true, "airDate":next.date, "seasonNumber":next.season, "episodeNumber":next.episode, "name":next.name}),
    )))
}

pub(super) async fn person_links(read: Read) -> Result<Response> {
    let id = read.tmdb()?;
    read.person(id).await?;
    let links = read.ask(read.provider.links(id)).await?;
    read.current().await?;
    read.person(id).await?;
    Ok(private(Json(json!({"success":true, "imdbId":links.imdb,"homepage":links.homepage,
        "instagram":links.instagram, "twitter":links.twitter, "facebook":links.facebook,
        "tiktok":links.tiktok, "youtube":links.youtube}))))
}

pub(super) async fn reviews(read: Read) -> Result<Response> {
    let (kind, id) = (read.kind()?, read.tmdb()?);
    let language = read.language()?;
    read.local_work(kind, id).await?;
    let reviews = read.ask(read.provider.reviews(kind, id, language)).await?;
    read.current().await?;
    read.local_work(kind, id).await?;
    let reviews:Vec<_> = reviews.iter().map(|r| json!({
        "content":r.content, "rating":r.rating, "author":r.author, "createdAt":r.created.as_ref().filter(|s|s.parse::<jiff::Timestamp>().is_ok()),
        "url":r.url, "avatarUrl":r.avatar,
    })).collect();
    Ok(list("reviews", reviews))
}

fn company(c: &Company) -> Value {
    json!({"id":c.id,"name":c.name,"hasLogo":c.logo.is_some(),"logoUrl":c.logo.as_ref().map(Picture::url)})
}

pub(super) async fn production_companies(read: Read) -> Result<Response> {
    let (kind, id) = (read.kind()?, read.tmdb()?);
    read.local_work(kind, id).await?;
    let title = read.title(kind, id).await?;
    read.current().await?;
    let work = read.local_work(kind, id).await?;
    let companies: Vec<_> = title.companies.iter().map(company).collect();
    {
        let mut studios = read.source()?.studios.lock().unwrap_or_else(PoisonError::into_inner);
        studios.retain(|_, t| t.strong_count() > 0);
        studios.insert((read.token.profile, work), Arc::downgrade(&title));
    }
    Ok(list("companies", companies))
}

impl Read {
    // Recheck both visibility and the current provider match, including
    // after a work is rematched or the connection is replaced.
    async fn studios(&self) -> Result<Vec<Arc<Title>>> {
        let candidates: HashMap<_, _> = self
            .source()?
            .studios
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|&(&(profile, _), _)| profile == self.token.profile)
            .filter_map(|(&(_, work), title)| Some((work, title.upgrade()?)))
            .collect();
        if candidates.is_empty() {
            return Ok(vec![]);
        }
        let query = catalog::WorksQuery {
            kinds: vec!["movie".into(), "show".into()],
            only: Some(candidates.keys().copied().collect()),
            limit: candidates.len() as u32,
            ..Default::default()
        };
        let visible = self.catalog().query_works(&self.local, &query).await.map_err(|_| OFFLINE)?;
        let ids: Vec<_> = visible.items.iter().map(|item| item.id).collect();
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let facts = self.catalog().work_facts(&ids).await.map_err(|_| OFFLINE)?;
        Ok(ids
            .into_iter()
            .filter_map(|work| {
                let title = candidates.get(&work)?;
                let id = title.id.to_string();
                (facts.get(&work)?.ids.iter().any(|(p, v)| p == "tmdb" && v == &id) && self.provider.cached(title))
                    .then(|| title.clone())
            })
            .collect())
    }
}

pub(super) async fn studio_logos(read: Read) -> Result<Response> {
    let mut seen = HashSet::new();
    let companies: Vec<_> = read
        .studios()
        .await?
        .iter()
        .flat_map(|t| &t.companies)
        .filter(|c| c.logo.is_some() && seen.insert(c.id))
        .take(256)
        .map(company)
        .collect();
    Ok(list("companies", companies))
}

pub(super) async fn studio_image(read: Read, Path(raw): Path<String>) -> Result<Response> {
    let id = id(&raw)?;
    let title = read
        .studios()
        .await?
        .into_iter()
        .find(|t| t.companies.iter().any(|c| c.id == id && c.logo.is_some()))
        .ok_or(MISSING)?;
    let picture = title.companies.iter().find(|c| c.id == id).and_then(|c| c.logo.as_ref()).ok_or(MISSING)?;
    let response = read.image(picture, true).await?;
    read.current().await?;
    if !read.studios().await?.iter().any(|t| Arc::ptr_eq(t, &title)) {
        return Err(MISSING);
    }
    Ok(response)
}

pub(super) async fn custom_rows(read: Read) -> Result<Response> {
    let q = &read.q;
    if !q.only(&["source", "type", "params", "language", "refresh", "userId", "api_key", "apikey"])
        || ["source", "params", "refresh", "userId"].iter().any(|name| q.repeated(name))
        || q.first("userId").is_some_and(|id| crate::ids::parse(id).is_none())
    {
        return Err(INVALID);
    }
    let mut row =
        Row::parse(q.get("source").ok_or(INVALID)?, q.get("type").ok_or(INVALID)?, q.get("params").ok_or(INVALID)?)
            .ok_or(INVALID)?;
    let language = read.language()?;
    let refresh = match q.first("refresh") {
        None | Some("false") => false,
        Some("true") => true,
        _ => return Err(INVALID),
    };

    // Core falls back to its previous file on errors. Return an empty
    // success for a denied row so a fresh request won't revive that file.
    let kinds = read.outside().await?;
    if kinds.is_empty() || row.kind().is_some_and(|kind| !kinds.contains(&library(kind))) {
        return Ok(list("items", vec![]));
    }
    if !kinds.contains(&"movies") {
        row.limit_service_to(Kind::Tv);
    } else if !kinds.contains(&"shows") {
        row.limit_service_to(Kind::Movie);
    }
    let cards = read.ask(read.provider.row(read.token.profile, &row, language, refresh)).await?;
    let keys: Vec<_> = cards.iter().map(|c| (c.title.kind, c.title.id.as_str())).collect();
    let matches = read.catalog().tmdb_matches(&keys).await.map_err(|_| OFFLINE)?;
    let ids: Vec<_> = matches.iter().flatten().copied().collect();
    let visible = read.catalog().sees_all(&read.local, &ids).await.map_err(|_| OFFLINE)?;
    match read.current().await {
        Err(MISSING) => return Ok(list("items", vec![])),
        result => result?,
    }
    let kinds = read.outside().await?;
    let mut items = Vec::new();
    for (card, local) in cards.iter().zip(matches) {
        let title = &card.title;
        let (kind, name) = match title.kind {
            "movie" => (Kind::Movie, "Movie"),
            "show" => (Kind::Tv, "Series"),
            _ => continue,
        };
        if !kinds.contains(&library(kind)) || local.is_some_and(|id| !visible.contains(&id)) {
            continue;
        }
        items.push(json!({
            "providerIds":{"Tmdb":title.id}, "name":title.title, "type":name,
            "productionYear":title.year, "posterUrl":title.poster, "backdropUrl":card.backdrop,
            "overview":title.overview, "popularity":card.popularity, "rating":card.rating,
        }));
    }
    Ok(list("items", items))
}

fn library(kind: Kind) -> &'static str {
    match kind {
        Kind::Movie => "movies",
        Kind::Tv => "shows",
    }
}
