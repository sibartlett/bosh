//! Extra title information for apps. Only the open connection can make
//! these requests. Its cache holds provider facts, never a viewer's access.

pub mod rows;

use std::collections::VecDeque;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;

use integrations::{Call, Connections, Role, RoleHandle, StatusCode};
use metadata_api::{
    EPISODES_AT_MOST, LIST_AT_MOST, LONG_TEXT_AT_MOST, MetadataProvider, ProviderError, Result, TEXT_AT_MOST, bounded,
};
use serde_json::Value;
use url::Url;

use crate::{
    ANSWER_AT_MOST, API, CALL_TIMEOUT, Client, ENGLISH, IMAGES, Key, is_imdb_name, is_picture_path, picture_languages,
    primary_language, runtime,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Movie,
    Tv,
}

impl Kind {
    pub fn catalog(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Tv => "show",
        }
    }

    fn path(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Tv => "tv",
        }
    }
}

#[derive(Clone)]
pub struct Extras(Arc<Client>);

pub(super) fn handle(client: &Arc<Client>) -> RoleHandle {
    Arc::new(Extras(client.clone()))
}

/// As for metadata::provider, prefer the first open connection in store
/// order. Don't serve cached data with a refused key or during backoff.
pub async fn connected(connections: &Connections) -> Result<Option<Extras>> {
    let mut paused = false;
    for info in connections.store().list().await.map_err(|_| ProviderError::Unavailable("connections".into()))? {
        if info.integration != "tmdb" || !info.roles.contains(&Role::MetadataProvider) {
            continue;
        }
        let Some(handle) = connections.get(info.id).and_then(|c| c.controls()) else { continue };
        let Some(extras) = handle.downcast_ref::<Extras>() else { continue };
        if extras.0.refused.load(Ordering::Relaxed) {
            continue;
        }
        if extras.0.http.budget().paused().is_some() {
            paused = true;
            continue;
        }
        return Ok(Some(extras.clone()));
    }
    if paused { Err(ProviderError::RateLimited) } else { Ok(None) }
}

#[derive(Default)]
pub(super) struct Cache {
    retry_after: Mutex<Duration>,
    rows: Recent<rows::CacheKey, Vec<rows::Card>>,
    titles: Recent<(Kind, u64, String), Title>,
    ratings: Recent<(u64, u32), Vec<(u32, f64)>>,
    people: Recent<u64, Links>,
    reviews: Recent<(Kind, u64, String), Vec<Review>>,
    imdb: Recent<(Kind, String), u64>,
}

struct Cached<K, V> {
    key: K,
    expires: Duration,
    started: u64,
    value: Option<Arc<V>>,
}

struct Recent<K, V> {
    kept: Mutex<VecDeque<Cached<K, V>>>,
    next: AtomicU64,
}

impl<K, V> Default for Recent<K, V> {
    fn default() -> Self {
        Self { kept: Mutex::default(), next: AtomicU64::new(0) }
    }
}

impl<K: Eq, V> Recent<K, V> {
    async fn read(
        &self,
        now: Duration,
        key: K,
        fetch: impl Future<Output = Result<Option<V>>>,
    ) -> Result<Option<Arc<V>>> {
        self.read_with_refresh(now, key, false, fetch).await
    }

    async fn read_with_refresh(
        &self,
        now: Duration,
        key: K,
        refresh: bool,
        fetch: impl Future<Output = Result<Option<V>>>,
    ) -> Result<Option<Arc<V>>> {
        if !refresh
            && let Some(value) = self
                .kept
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .find(|entry| entry.key == key && entry.expires > now)
                .and_then(|entry| entry.value.clone())
        {
            return Ok(Some(value));
        }
        // The clock may report the same time for overlapping requests.
        let started = self.next.fetch_add(1, Ordering::Relaxed);
        let value = fetch.await?.map(Arc::new);
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(newer) = kept.iter().find(|entry| entry.key == key && entry.started > started) {
            return Ok(newer.value.clone());
        }
        // Remember a deletion on refresh so an older reply can't restore
        // the list. The next ordinary read still checks the provider.
        if refresh || value.is_some() {
            kept.retain(|entry| entry.key != key && entry.expires > now);
            kept.truncate(63);
            kept.push_front(Cached { key, expires: now + Duration::from_secs(3600), started, value: value.clone() });
        }
        Ok(value)
    }
}

#[cfg(test)]
#[tokio::test]
async fn a_slow_read_cannot_overwrite_a_refresh_or_restore_a_deleted_list() {
    let cache = Recent::default();
    for newer in [Some(2), None] {
        let now = Duration::ZERO;
        let slow = cache.read(now, newer, async {
            cache.read_with_refresh(now, newer, true, async { Ok(newer) }).await?;
            Ok(Some(1))
        });
        assert_eq!(slow.await.unwrap().as_deref(), newer.as_ref());
        let next = cache.read(now, newer, async { Ok(Some(3)) }).await.unwrap();
        assert_eq!(next.as_deref(), Some(&newer.unwrap_or(3)));
    }
}

pub struct Title {
    pub id: u64,
    pub discoverable: bool,
    pub overview: Option<String>,
    pub rating: Option<f64>,
    pub genres: Vec<String>,
    pub minutes: Option<u32>,
    pub backdrop: Option<String>,
    pub logo: Option<String>,
    pub trailer: Option<String>,
    pub thumb: Option<Picture>,
    pub companies: Vec<Company>,
    pub next: Option<Next>,
}

pub struct Next {
    pub season: u32,
    pub episode: u32,
    pub date: String,
    pub name: Option<String>,
}

pub struct Company {
    pub id: u64,
    pub name: String,
    pub logo: Option<Picture>,
}

/// Only constructed from a checked TMDB image path and a fixed size.
/// The blob can be reclaimed, so a missing file is fetched again.
pub struct Picture {
    file: String,
    pub blob: Mutex<Option<String>>,
}

impl Picture {
    fn new(size: &str, path: &str) -> Self {
        Self { file: format!("{size}{path}"), blob: Mutex::default() }
    }

    pub fn url(&self) -> String {
        format!("{IMAGES}{}", self.file)
    }
}

pub struct Links {
    pub imdb: Option<String>,
    pub homepage: Option<String>,
    pub instagram: Option<String>,
    pub twitter: Option<String>,
    pub facebook: Option<String>,
    pub tiktok: Option<String>,
    pub youtube: Option<String>,
}

pub struct Review {
    pub author: Option<String>,
    pub content: String,
    pub rating: Option<f64>,
    pub created: Option<String>,
    pub avatar: Option<String>,
    pub url: Option<String>,
}

fn malformed() -> ProviderError {
    ProviderError::Malformed("TMDB".into())
}

impl Extras {
    /// A transient failure takes these features out of discovery for one
    /// call timeout. Direct reads can retry without waiting.
    pub fn unavailable(&self) {
        *self.0.cache.retry_after.lock().unwrap_or_else(|e| e.into_inner()) = self.now() + CALL_TIMEOUT;
    }

    pub fn ready(&self) -> bool {
        self.now() >= *self.0.cache.retry_after.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn cached(&self, title: &Arc<Title>) -> bool {
        let now = self.now();
        self.0
            .cache
            .titles
            .kept
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|entry| entry.expires > now && entry.value.as_ref().is_some_and(|t| Arc::ptr_eq(t, title)))
    }

    pub fn same_connection(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    fn now(&self) -> Duration {
        self.0.http.context().clock().elapsed()
    }

    /// Even a successful answer must never relay the connection's key.
    async fn object(
        &self,
        path: &[&str],
        query: &[(&str, &str)],
        (field, expected): (&str, u64),
    ) -> Result<Option<Value>> {
        let Some(value) = self.checked(path, query).await? else { return Ok(None) };
        if value[field].as_u64() != Some(expected) {
            return Err(malformed());
        }
        Ok(Some(value))
    }

    async fn checked(&self, path: &[&str], query: &[(&str, &str)]) -> Result<Option<Value>> {
        let Some(value) = self.0.get_json::<Value>(path, query).await? else { return Ok(None) };
        let key = match &self.0.key {
            Key::Query(key) => key,
            Key::Bearer(value) => value.to_str().ok().and_then(|v| v.strip_prefix("Bearer ")).ok_or_else(malformed)?,
        };
        if contains_secret(&value, key) {
            return Err(malformed());
        }
        Ok(Some(value))
    }

    pub async fn by_imdb(&self, kind: Kind, imdb: &str) -> Result<Option<u64>> {
        let found = self
            .0
            .cache
            .imdb
            .read(self.now(), (kind, imdb.to_owned()), async {
                let id = match kind {
                    Kind::Movie => self.0.find_movie("imdb", imdb).await?,
                    Kind::Tv => self.0.find_show("imdb", imdb).await?,
                };
                Ok(id.and_then(|id| id.parse().ok()).filter(|id| valid_id(*id)))
            })
            .await?;
        Ok(found.as_deref().copied())
    }

    pub async fn title(&self, kind: Kind, id: u64, language: &str) -> Result<Option<Arc<Title>>> {
        self.0
            .cache
            .titles
            .read(self.now(), (kind, id, language.to_owned()), async {
                let primary = primary_language(language);
                let languages = picture_languages(primary);
                let query = [
                    ("language", language),
                    ("append_to_response", "images,videos"),
                    ("include_image_language", &languages),
                    ("include_video_language", &languages),
                ];
                let Some(v) = self.object(&[kind.path(), &id.to_string()], &query, ("id", id)).await? else {
                    return Ok(None);
                };
                Ok(Some(title(kind, id, &v, primary)))
            })
            .await
    }

    /// Both readers share one season. No separate call per episode.
    pub async fn ratings(&self, id: u64, season: u32) -> Result<Option<Arc<Vec<(u32, f64)>>>> {
        self.0
            .cache
            .ratings
            .read(self.now(), (id, season), async {
                let Some(v) = self
                    .object(
                        &["tv", &id.to_string(), "season", &season.to_string()],
                        &[],
                        ("season_number", u64::from(season)),
                    )
                    .await?
                else {
                    return Ok(None);
                };
                let episodes = v["episodes"].as_array().ok_or_else(malformed)?;
                Ok(Some(
                    episodes
                        .iter()
                        .take(EPISODES_AT_MOST)
                        .filter_map(|e| {
                            if number(&e["season_number"]) != Some(season)
                                || e.get("show_id").is_some_and(|n| n.as_u64() != Some(id))
                            {
                                return None;
                            }
                            Some((episode(e)?, score(&e["vote_average"])?))
                        })
                        .collect(),
                ))
            })
            .await
    }

    pub async fn links(&self, id: u64) -> Result<Option<Arc<Links>>> {
        self.0
            .cache
            .people
            .read(self.now(), id, async {
                let Some(v) = self
                    .object(&["person", &id.to_string()], &[("append_to_response", "external_ids")], ("id", id))
                    .await?
                else {
                    return Ok(None);
                };
                let ids = &v["external_ids"];
                let social = |key: &str| {
                    ids[key]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| {
                            let handle = s.strip_prefix('@').unwrap_or(s);
                            (1..=100).contains(&handle.len())
                                && handle.bytes().any(|c| c.is_ascii_alphanumeric())
                                && handle.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                        })
                        .map(str::to_owned)
                };
                Ok(Some(Links {
                    imdb: v["imdb_id"]
                        .as_str()
                        .or_else(|| ids["imdb_id"].as_str())
                        .filter(|s| is_imdb_name(s))
                        .map(str::to_owned),
                    homepage: v["homepage"].as_str().and_then(homepage),
                    instagram: social("instagram_id"),
                    twitter: social("twitter_id"),
                    facebook: social("facebook_id"),
                    tiktok: social("tiktok_id"),
                    youtube: social("youtube_id"),
                }))
            })
            .await
    }

    pub async fn reviews(&self, kind: Kind, id: u64, language: &str) -> Result<Option<Arc<Vec<Review>>>> {
        self.0
            .cache
            .reviews
            .read(self.now(), (kind, id, language.to_owned()), async {
                let mut lang = language;
                loop {
                    let Some(v) = self
                        .object(&[kind.path(), &id.to_string(), "reviews"], &[("language", lang)], ("id", id))
                        .await?
                    else {
                        return Ok(None);
                    };
                    let rows = v["results"].as_array().ok_or_else(malformed)?;
                    if rows.is_empty() && !primary_language(lang).eq_ignore_ascii_case("en") {
                        lang = ENGLISH;
                        continue;
                    }
                    return Ok(Some(rows.iter().take(20).filter_map(review).collect()));
                }
            })
            .await
    }

    /// Artwork never carries credentials. An alternate API origin is a test
    /// fixture and must never cause traffic to the real image host.
    pub async fn picture(&self, picture: &Picture) -> Result<Option<Vec<u8>>> {
        let url = if self.0.api.as_str() == API {
            Url::parse(&picture.url())
        } else {
            self.0.api.join(&format!("/t/p/{}", picture.file))
        }
        .map_err(|_| malformed())?;
        let mut call = Call::get(url).timeout(CALL_TIMEOUT).at_most(4 * ANSWER_AT_MOST);
        call.follow_redirects = false;
        let answer = self.0.http.send(call).await.map_err(|_| ProviderError::Unavailable("image".into()))?;
        match answer.status {
            StatusCode::OK => Ok(Some(answer.body)),
            StatusCode::NOT_FOUND => Ok(None),
            StatusCode::TOO_MANY_REQUESTS => Err(ProviderError::RateLimited),
            _ => Err(ProviderError::Unavailable("image".into())),
        }
    }
}

fn contains_secret(v: &Value, key: &str) -> bool {
    match v {
        Value::String(s) => s.contains(key),
        Value::Array(rows) => rows.iter().any(|v| contains_secret(v, key)),
        Value::Object(object) => object.values().any(|v| contains_secret(v, key)),
        _ => false,
    }
}

pub fn parse_id(raw: &str) -> Option<u64> {
    if !crate::is_id(raw) || raw.starts_with('0') {
        return None;
    }
    raw.parse().ok()
}

fn valid_id(id: u64) -> bool {
    (1..=999_999_999_999).contains(&id)
}
fn number(v: &Value) -> Option<u32> {
    u32::try_from(v.as_u64()?).ok()
}
fn episode(v: &Value) -> Option<u32> {
    number(&v["episode_number"]).filter(|n| (1..=99999).contains(n))
}
fn score(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| *n > 0. && *n <= 10.)
}
fn text(v: &Value) -> Option<String> {
    bounded(v.as_str()?, TEXT_AT_MOST)
}
fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten().take(LIST_AT_MOST)
}
fn path(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| is_picture_path(s) && (s.ends_with(".jpg") || s.ends_with(".png")))
}

fn title(kind: Kind, id: u64, v: &Value, language: &str) -> Title {
    let image = |kind: &str, lang: Option<&str>| {
        rows(&v["images"][kind]).filter(|i| i["iso_639_1"].as_str() == lang).find_map(|i| path(&i["file_path"]))
    };
    let main = path(&v["backdrop_path"]);
    let trailer = rows(&v["videos"]["results"])
        .filter(|t| t["site"] == "YouTube" && matches!(t["type"].as_str(), Some("Trailer" | "Teaser")))
        .filter_map(|t| {
            let key = t["key"].as_str()?;
            (key.len() == 11 && key.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)))
                .then_some((t, key))
        })
        .min_by_key(|(t, _)| (t["type"] != "Trailer", t["official"] != true, t["iso_639_1"] != language))
        .map(|(_, key)| format!("https://www.youtube.com/watch?v={key}"));
    let next = &v["next_episode_to_air"];
    let upcoming = || {
        Some(Next {
            season: number(&next["season_number"]).filter(|n| *n <= 9999)?,
            episode: episode(next)?,
            date: text(&next["air_date"])?,
            name: text(&next["name"]),
        })
    };
    Title {
        id,
        discoverable: crate::listed_title(v, Some(kind.catalog())).is_some_and(|t| t.kind == kind.catalog()),
        overview: v["overview"].as_str().and_then(|s| bounded(s, LONG_TEXT_AT_MOST)),
        rating: score(&v["vote_average"]).filter(|_| v["vote_count"].as_u64().is_some_and(|n| n > 0)),
        minutes: number(&v["runtime"]).or_else(|| rows(&v["episode_run_time"]).find_map(number)).and_then(runtime),
        genres: rows(&v["genres"]).filter_map(|g| text(&g["name"])).collect(),
        backdrop: image("backdrops", None).or(main).map(str::to_owned),
        thumb: image("backdrops", Some(language)).or(main).map(|p| Picture::new("w1280", p)),
        logo: [Some(language), Some("en"), None].into_iter().find_map(|l| image("logos", l)).map(str::to_owned),
        trailer,
        companies: rows(&v["production_companies"])
            .filter_map(|c| {
                Some(Company {
                    id: c["id"].as_u64().filter(|n| valid_id(*n))?,
                    name: text(&c["name"])?,
                    logo: path(&c["logo_path"]).filter(|p| p.ends_with(".png")).map(|p| Picture::new("w300", p)),
                })
            })
            .collect(),
        next: upcoming().filter(|_| next.get("show_id").is_none_or(|n| n.as_u64() == Some(id))),
    }
}

fn homepage(s: &str) -> Option<String> {
    if s.len() > TEXT_AT_MOST || s.contains(['\\', '@']) || s.chars().any(char::is_control) {
        return None;
    }
    let url = Url::parse(s).ok()?;
    let host = url.domain()?.trim_end_matches('.');
    (url.scheme() == "https"
        && url.port().is_none()
        && host.contains('.')
        && ![".local", ".localhost", ".internal", ".home.arpa"].iter().any(|suffix| host.ends_with(suffix))
        && url.query().is_none()
        && url.fragment().is_none())
    .then(|| url.to_string())
}

fn review(v: &Value) -> Option<Review> {
    let a = &v["author_details"];
    // The app renders Markdown. Leave no embedded images, HTML or links.
    let content = bounded(v["content"].as_str()?, LONG_TEXT_AT_MOST)?.replace(['<', '>', '[', ']', '\\', '&'], " ");
    let content = content
        .split_inclusive(char::is_whitespace)
        .filter(|word| {
            let lower = word.to_ascii_lowercase();
            !lower.contains("://") && !lower.contains("www.") && !lower.contains("mailto:")
        })
        .collect::<String>();
    let link = v["url"].as_str().and_then(|s| s.strip_prefix("https://www.themoviedb.org/review/"));
    Some(Review {
        author: text(&a["name"]).or_else(|| text(&v["author"])).or_else(|| text(&a["username"])),
        content: bounded(&content, LONG_TEXT_AT_MOST)?,
        rating: score(&a["rating"]),
        created: text(&v["created_at"]),
        avatar: path(&a["avatar_path"]).map(|p| format!("{IMAGES}w185{p}")),
        url: link
            .filter(|id| (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric()))
            .map(|id| format!("https://www.themoviedb.org/review/{id}")),
    })
}
