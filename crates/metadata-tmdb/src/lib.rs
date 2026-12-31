//! The `tmdb` integration ([scanning.md](../../../specs/scanning.md#providers)):
//! The Movie Database, a `MetadataProvider` for movies, shows and the
//! people in them. A movie or show is asked for once with its credits, age
//! ratings, pictures, and the titles TMDB recommends with it and finds
//! similar (`append_to_response`); a show's seasons, with
//! their episodes, up to twenty a call, appended to the show's own answer;
//! a person on their own, or with their movies and shows appended. For
//! titles the server doesn't have (automation.md#titles-that-arent-here):
//! a search of movies and shows at once, and a title's own details.
//!
//! A connection takes one secret, the owner's API key: TMDB's v3 key (sent
//! as `api_key`) or its v4 read access token (sent as a bearer token).
//! Without one it uses the project's key, where the build has it
//! (`BOSH_TMDB_KEY`, [Project keys](../../../specs/scanning.md#project-keys)),
//! and without either it doesn't open. Opening asks TMDB for its
//! configuration, so a key it refuses is said at once ("Test").
//!
//! TMDB's answers are untrusted: each is bounded in size, read into types
//! that take only what's used, and their text trimmed
//! ([`metadata_api::bounded`]).

pub mod extras;
#[cfg(feature = "test-util")]
pub mod fake;
mod tv;

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use integrations::{
    BoxFuture, Call, Config, Connection, ConnectionContext, Fact, Health, Integration, Limits, OpenError, Opened,
    OutsideClient, OutsideError, Reason, Role, RoleHandle, Secrets, StatusCode, Summary,
};
use metadata_api::{
    BoxSetFound, CAST_AT_MOST, CREW_AT_MOST, Credit, LIST_AT_MOST, LONG_TEXT_AT_MOST, MetadataProvider, Movie,
    MovieCandidate, MovieSearch, PERSON_TITLES_AT_MOST, PICTURES_AT_MOST, Person, PersonTitle, Picture, ProviderError,
    RELATED_AT_MOST, Related, SEASONS_AT_MOST, Season, Show, TEXT_AT_MOST, TitleFound, TitleList, TitleListPage,
    bounded,
};
use reqwest::header::{AUTHORIZATION, HeaderValue};
use schemars::Schema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use url::Url;
use uuid::Uuid;

/// Where TMDB's API is.
pub const API: &str = "https://api.themoviedb.org/3/";
/// TMDB's genres of shows Popular leaves out, any of them (`|`): News
/// (10763), Reality (10764), Soap (10766) and Talk (10767).
const POPULAR_SHOWS_WITHOUT: &str = "10763|10764|10766|10767";
/// The films of one box set kept, at most.
const BOX_SET_PARTS_AT_MOST: usize = 200;
/// Where TMDB's pictures are, by size.
const IMAGES: &str = "https://image.tmdb.org/t/p/";
/// The secret that holds the owner's key.
pub const API_KEY: &str = "api_key";
/// The id of the connection the server's environment sets, the same at every
/// start.
pub const CONFIGURED: Uuid = Uuid::from_u128(0x626f7368_746d_8462_8000_656e7669726f);
/// The largest answer read from TMDB: a page of results or a person is a
/// few tens of KiB.
const ANSWER_AT_MOST: usize = 1024 * 1024;
/// The largest movie read from TMDB, with its credits, release dates and
/// pictures: a blockbuster's whole crew and untagged backdrops can pass a
/// MiB.
const MOVIE_AT_MOST: usize = 8 * 1024 * 1024;
/// The most seasons asked for in one call: TMDB appends at most 20
/// answers to one.
const SEASONS_A_CALL: usize = 20;
/// The language episodes with no translation are asked for in.
const ENGLISH: &str = "en-US";
/// The size a title that isn't here has its poster fetched at, as a work's
/// is.
const TITLE_POSTER: &str = "w780";
/// TMDB's genres of shows that aren't a person's work, but their guest
/// spots: talk shows and news.
const CHAT_GENRES: [u64; 2] = [10767, 10763];
/// How long one call to TMDB may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(20);

/// The project's key, where the build was given one.
fn project_key() -> Option<&'static str> {
    option_env!("BOSH_TMDB_KEY").map(str::trim).filter(|key| !key.is_empty())
}

/// The `tmdb` integration.
#[derive(Debug, Clone, Default)]
pub struct Tmdb {
    /// Another address than TMDB's own ([`API`]): a test's.
    api: Option<Url>,
}

impl Tmdb {
    /// TMDB at another address, without the project's key: for tests, with
    /// [`fake`] standing in, so they never depend on how they were built.
    pub fn at(api: Url) -> Self {
        Self { api: Some(api) }
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Settings {}

impl Integration for Tmdb {
    fn id(&self) -> &'static str {
        "tmdb"
    }

    fn roles(&self) -> &'static [Role] {
        &[Role::MetadataProvider]
    }

    /// One secret, the owner's key; optional where the build has the
    /// project's. Its title and description are keys of the server's
    /// catalogs, worded in each request's language as the API serves it.
    fn config_schema(&self) -> Schema {
        let schema = serde_json::json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                API_KEY: {
                    "type": "string",
                    "title": "connections.integrations.tmdb.apiKey",
                    "description": "connections.integrations.tmdb.apiKeyHelp",
                    "writeOnly": true,
                }
            },
        });
        match schema {
            serde_json::Value::Object(map) => Schema::from(map),
            _ => Schema::default(),
        }
    }

    /// The key, whose ending tells people which one they set.
    fn secrets_shown_by_ending(&self) -> &'static [&'static str] {
        &[API_KEY]
    }

    /// The project's key, where the build has it; never at a test's
    /// address.
    fn built_in_secrets(&self) -> Vec<&'static str> {
        if self.api.is_none() && project_key().is_some() { vec![API_KEY] } else { Vec::new() }
    }

    /// TMDB asks for at most about 50 requests a second; a little under.
    fn limits(&self) -> Limits {
        Limits { per_window: 40, window: Duration::from_secs(1), at_once: 8 }
    }

    /// TMDB's own address is public; another (a test's) is checked as any
    /// other address.
    fn address(&self, _config: &Config, _secrets: &Secrets) -> Option<Url> {
        self.api.clone()
    }

    fn open<'a>(
        &'a self,
        cx: ConnectionContext,
        config: Config,
        secrets: Secrets,
    ) -> BoxFuture<'a, Result<Opened, OpenError>> {
        Box::pin(async move {
            config.parse::<Settings>().map_err(|_| OpenError::new(Reason::new("settings_invalid")))?;
            let own = secrets.get(API_KEY).map(|key| key.expose().trim().to_owned()).filter(|key| !key.is_empty());
            let project = if self.api.is_none() { project_key() } else { None };
            let (key, which) = match (own, project) {
                (Some(key), _) => (key, "own"),
                (None, Some(key)) => (key.to_owned(), "project"),
                (None, None) => return Err(OpenError::new(Reason::new("tmdb.no_key"))),
            };
            let api = match &self.api {
                Some(api) => api.clone(),
                None => Url::parse(API).map_err(|_| OpenError::new(Reason::new("cant_connect")))?,
            };
            let client = Arc::new(Client {
                http: cx.http,
                api,
                key: Key::of(&key).ok_or_else(|| OpenError::new(Reason::new("tmdb.key_refused")))?,
                refused: AtomicBool::new(false),
                cache: extras::Cache::default(),
            });
            match client.get(&["configuration"], &[], ANSWER_AT_MOST).await {
                Ok(_) => {}
                Err(ProviderError::Refused) => return Err(OpenError::new(Reason::new("tmdb.key_refused"))),
                Err(err) => {
                    cx.log.info(&format!("TMDB can't be reached: {err}"));
                    return Err(OpenError::new(Reason::new("cant_connect")));
                }
            }
            let summary = Summary { facts: vec![Fact::new("tmdb.key").with("which", which)] };
            let roles = cx.roles;
            Ok(Opened { connection: Arc::new(TmdbConnection { client, roles }), summary })
        })
    }
}

struct TmdbConnection {
    client: Arc<Client>,
    roles: Vec<Role>,
}

impl Connection for TmdbConnection {
    /// Offline while TMDB refuses the key; else online, and degraded by
    /// the budget while TMDB asks to slow down.
    fn health(&self) -> BoxFuture<'_, Health> {
        let health = if self.client.refused.load(Ordering::Relaxed) {
            Health::offline(Reason::new("tmdb.key_refused"))
        } else {
            Health::Online
        };
        Box::pin(std::future::ready(health))
    }

    fn controls(&self) -> Option<RoleHandle> {
        self.roles.contains(&Role::MetadataProvider).then(|| extras::handle(&self.client))
    }

    fn role(&self, role: Role) -> Option<RoleHandle> {
        (role == Role::MetadataProvider && self.roles.contains(&role))
            .then(|| metadata_api::provider_handle(self.client.clone()))
    }
}

/// Whether `key` could be TMDB's: a key, or a read access token. Only TMDB
/// can tell whether it takes it.
pub fn valid_key(key: &str) -> bool {
    Key::of(key).is_some()
}

/// How the key goes with each call.
enum Key {
    /// A v3 key, as `api_key`.
    Query(String),
    /// A v4 read access token, as `Authorization: Bearer`.
    Bearer(HeaderValue),
}

impl Key {
    /// A v4 token is a JWT (three parts, with dots); a v3 key is 32 hex
    /// digits. `None` for what can't go in a request.
    fn of(key: &str) -> Option<Self> {
        if key.is_empty() || key.contains(char::is_whitespace) {
            None
        } else if key.contains('.') {
            let mut value = HeaderValue::from_str(&format!("Bearer {key}")).ok()?;
            value.set_sensitive(true);
            Some(Self::Bearer(value))
        } else if key.bytes().all(|b| b.is_ascii_alphanumeric()) {
            Some(Self::Query(key.to_owned()))
        } else {
            None
        }
    }
}

struct Client {
    http: OutsideClient,
    api: Url,
    key: Key,
    /// TMDB refused the key at the last call.
    refused: AtomicBool,
    cache: extras::Cache,
}

impl Client {
    /// GETs `path` (its segments) with `query`, and reads the answer;
    /// `None` for a 404.
    async fn get(
        &self,
        path: &[&str],
        query: &[(&str, &str)],
        at_most: usize,
    ) -> Result<Option<Vec<u8>>, ProviderError> {
        let mut url = self.api.clone();
        {
            let mut segments =
                url.path_segments_mut().map_err(|()| ProviderError::Unavailable("TMDB's address".into()))?;
            segments.pop_if_empty();
            segments.extend(path);
        }
        {
            let mut pairs = url.query_pairs_mut();
            pairs.extend_pairs(query);
            if let Key::Query(key) = &self.key {
                pairs.append_pair(API_KEY, key);
            }
        }
        let mut call = Call::get(url).timeout(CALL_TIMEOUT).at_most(at_most);
        // The API has a fixed origin. Never replay a credential on a redirect.
        call.follow_redirects = false;
        if let Key::Bearer(value) = &self.key {
            call.headers.insert(AUTHORIZATION, value.clone());
        }
        let answer = self.http.send(call).await.map_err(|err| match err {
            OutsideError::TooLarge { .. } => ProviderError::Malformed("the answer is too large".into()),
            err => ProviderError::Unavailable(err.to_string()),
        })?;
        match answer.status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                self.refused.store(true, Ordering::Relaxed);
                Err(ProviderError::Refused)
            }
            StatusCode::NOT_FOUND => {
                self.refused.store(false, Ordering::Relaxed);
                Ok(None)
            }
            StatusCode::TOO_MANY_REQUESTS => Err(ProviderError::RateLimited),
            status if status.is_success() => {
                self.refused.store(false, Ordering::Relaxed);
                Ok(Some(answer.body))
            }
            // A timeout, a conflict or "too early" may pass.
            StatusCode::REQUEST_TIMEOUT | StatusCode::CONFLICT | StatusCode::TOO_EARLY => {
                Err(ProviderError::Unavailable(format!("TMDB answered {}", answer.status.as_u16())))
            }
            // Another refusal is of this request, not the connection: what
            // it asked for won't be answered on the next try either.
            status if status.is_client_error() => {
                Err(ProviderError::Malformed(format!("TMDB answered {}", status.as_u16())))
            }
            status => Err(ProviderError::Unavailable(format!("TMDB answered {}", status.as_u16()))),
        }
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        path: &[&str],
        query: &[(&str, &str)],
    ) -> Result<Option<T>, ProviderError> {
        self.get_json_up_to(path, query, ANSWER_AT_MOST).await
    }

    /// As [`Self::get_json`], reading up to `at_most` bytes.
    async fn get_json_up_to<T: for<'de> Deserialize<'de>>(
        &self,
        path: &[&str],
        query: &[(&str, &str)],
        at_most: usize,
    ) -> Result<Option<T>, ProviderError> {
        match self.get(path, query, at_most).await? {
            Some(body) => serde_json::from_slice(&body)
                .map(Some)
                .map_err(|err| ProviderError::Malformed(format!("{}: {err}", path.join("/")))),
            None => Ok(None),
        }
    }

    /// One season, as TMDB has it in `language`.
    async fn season_in(&self, show: &str, number: u32, language: &str) -> metadata_api::Result<Option<Season>> {
        let season = number.to_string();
        let found: Option<tv::TmdbSeason> =
            self.get_json_up_to(&["tv", show, "season", &season], &[("language", language)], MOVIE_AT_MOST).await?;
        Ok(found.map(|season| season.into_season(number)))
    }

    /// Seasons, as TMDB has them in `language`: up to [`SEASONS_A_CALL`] a
    /// request, appended to the show's own answer; a batch whose answer
    /// can't be read (too large, say) or doesn't come is asked for a season
    /// at a time, as is a season the answer leaves out.
    async fn seasons_in(&self, show: &str, numbers: &[u32], language: &str) -> metadata_api::Result<Vec<Season>> {
        if !is_id(show) {
            return Ok(Vec::new());
        }
        let mut seasons = Vec::new();
        for batch in numbers.chunks(SEASONS_A_CALL) {
            let names: Vec<String> = batch.iter().map(|n| format!("season/{n}")).collect();
            let appended = names.join(",");
            let query = [("language", language), ("append_to_response", appended.as_str())];
            let answer: Option<tv::AppendedSeasons> =
                match self.get_json_up_to(&["tv", show], &query, MOVIE_AT_MOST).await {
                    // Too large to read, or too long to come: a season at a
                    // time, as each of those comes sooner.
                    Err(ProviderError::Malformed(_) | ProviderError::Unavailable(_)) if batch.len() > 1 => {
                        for number in batch {
                            seasons.extend(self.season_in(show, *number, language).await?);
                        }
                        continue;
                    }
                    answer => answer?,
                };
            let Some(tv::AppendedSeasons(mut found)) = answer else { return Ok(seasons) };
            for number in batch {
                if let Some(at) = found.iter().position(|(n, _)| n == number) {
                    let (_, season) = found.swap_remove(at);
                    seasons.push(season.into_season(*number));
                } else {
                    // The show lists it, so one left out is asked for on
                    // its own: a 404 then says it has none.
                    seasons.extend(self.season_in(show, *number, language).await?);
                }
            }
        }
        Ok(seasons)
    }

    /// `seasons`, as TMDB has them in `language`, with English for the
    /// episodes nobody has translated: the seasons with one are asked for
    /// once more, and only what they lack is taken ([`tv::fill`]). A failure
    /// that may pass fails the show, as any of its requests does, so it's
    /// tried again.
    async fn with_english(
        &self,
        show: &str,
        mut seasons: Vec<Season>,
        language: &str,
    ) -> metadata_api::Result<Vec<Season>> {
        let lacking: Vec<u32> = seasons.iter().filter(|s| tv::untranslated(s)).map(|s| s.number).collect();
        if lacking.is_empty() || primary_language(language).eq_ignore_ascii_case(primary_language(ENGLISH)) {
            return Ok(seasons);
        }
        let english = match self.seasons_in(show, &lacking, ENGLISH).await {
            Err(ProviderError::Malformed(why)) => {
                tracing::warn!(show, "the show's seasons in English can't be read: {why}");
                return Ok(seasons);
            }
            found => found?,
        };
        for english in english {
            if let Some(season) = seasons.iter_mut().find(|s| s.number == english.number) {
                tv::fill(season, english);
            }
        }
        Ok(seasons)
    }

    /// The work's original language as its pictures are tagged, with its
    /// logos in that language added to `images` (catalog.md#artwork):
    /// those at `path` (`movie/{id}/images`), asked for only when its own
    /// answer has no logo in the library's language (`primary`) and didn't
    /// ask for the original's (`asked`). None are added when their answer
    /// can't be read, which is logged; a failure that may pass fails the
    /// work, as any of its requests does, so a refresh keeps what it has
    /// and tries again.
    async fn with_original_logos(
        &self,
        path: &[&str],
        original: Option<&str>,
        primary: &str,
        asked: &str,
        images: &mut Option<Images>,
    ) -> Result<Option<String>, ProviderError> {
        let original = image_language(original);
        let has_own = images.as_ref().is_some_and(|images| {
            images.logos.iter().any(|logo| logo.iso_639_1.as_deref() == Some(primary) && logo.logo_path().is_some())
        });
        if !has_own && let Some(language) = original.as_deref().filter(|o| !asked.split(',').any(|a| a == *o)) {
            match self.get_json::<Images>(path, &[("include_image_language", language)]).await {
                Ok(found) => images.get_or_insert_default().logos.extend(found.map(|f| f.logos).unwrap_or_default()),
                Err(ProviderError::Malformed(why)) => {
                    tracing::warn!(%language, "the logos in the work's original language can't be read: {why}");
                }
                Err(err) => return Err(err),
            }
        }
        Ok(original)
    }
}

impl MetadataProvider for Client {
    fn provider(&self) -> &'static str {
        "tmdb"
    }

    fn movie<'a>(&'a self, id: &'a str, language: &'a str) -> BoxFuture<'a, metadata_api::Result<Option<Movie>>> {
        Box::pin(async move {
            if !is_id(id) {
                return Ok(None);
            }
            let primary = primary_language(language);
            let pictures = picture_languages(primary);
            let query = [
                ("language", language),
                ("append_to_response", "credits,release_dates,images,recommendations,similar"),
                ("include_image_language", pictures.as_str()),
            ];
            let found: Option<TmdbMovie> = self.get_json_up_to(&["movie", id], &query, MOVIE_AT_MOST).await?;
            let Some(mut found) = found else { return Ok(None) };
            let path = ["movie", id, "images"];
            let original = self
                .with_original_logos(&path, found.original_language.as_deref(), primary, &pictures, &mut found.images)
                .await?;
            Ok(Some(found.into_movie(primary, original.as_deref())))
        })
    }

    /// The movie's own details, without what's appended to them for
    /// [`Self::movie`], nor the logos asked for besides: a few KiB.
    fn movie_runtime<'a>(&'a self, id: &'a str, language: &'a str) -> BoxFuture<'a, metadata_api::Result<Option<u32>>> {
        Box::pin(async move {
            if !is_id(id) {
                return Ok(None);
            }
            let found: Option<TmdbRuntime> = self.get_json(&["movie", id], &[("language", language)]).await?;
            Ok(found.and_then(|found| found.runtime).and_then(runtime))
        })
    }

    fn box_set<'a>(
        &'a self,
        id: &'a str,
        language: &'a str,
    ) -> BoxFuture<'a, metadata_api::Result<Option<BoxSetFound>>> {
        Box::pin(async move {
            if !is_id(id) {
                return Ok(None);
            }
            let found: Option<TmdbBoxSet> = self
                .get_json_up_to(
                    &["collection", id],
                    &[
                        ("language", language),
                        ("append_to_response", "images"),
                        ("include_image_language", &picture_languages(primary_language(language))),
                    ],
                    MOVIE_AT_MOST,
                )
                .await?;
            Ok(found.map(|set| set.into_box_set(primary_language(language))))
        })
    }

    fn person<'a>(&'a self, id: &'a str, language: &'a str) -> BoxFuture<'a, metadata_api::Result<Option<Person>>> {
        Box::pin(async move {
            if !is_id(id) {
                return Ok(None);
            }
            let found: Option<TmdbPerson> = self.get_json(&["person", id], &[("language", language)]).await?;
            Ok(found.map(TmdbPerson::into_person))
        })
    }

    fn find_movie<'a>(&'a self, provider: &'a str, id: &'a str) -> BoxFuture<'a, metadata_api::Result<Option<String>>> {
        Box::pin(async move {
            let source = match provider {
                "imdb" if is_imdb(id) => "imdb_id",
                _ => return Ok(None),
            };
            let found: Option<Found> = self.get_json(&["find", id], &[("external_source", source)]).await?;
            Ok(found.and_then(|found| found.movie_results.into_iter().next()).map(|movie| movie.id.to_string()))
        })
    }

    fn search_movies<'a>(
        &'a self,
        search: &'a MovieSearch,
    ) -> BoxFuture<'a, metadata_api::Result<Vec<MovieCandidate>>> {
        Box::pin(async move {
            let Some(title) = bounded(&search.title, TEXT_AT_MOST) else {
                return Ok(Vec::new());
            };
            let year = search.year.map(|y| y.to_string());
            let mut query = vec![("query", title.as_str()), ("include_adult", "false"), ("language", &search.language)];
            if let Some(year) = &year {
                query.push(("year", year));
            }
            let page: Option<Page> = self.get_json(&["search", "movie"], &query).await?;
            Ok(page
                .map(|page| page.results.into_iter().filter_map(SearchResult::into_candidate).collect())
                .unwrap_or_default())
        })
    }

    fn show<'a>(&'a self, id: &'a str, language: &'a str) -> BoxFuture<'a, metadata_api::Result<Option<Show>>> {
        Box::pin(async move {
            if !is_id(id) {
                return Ok(None);
            }
            let primary = primary_language(language);
            let pictures = picture_languages(primary);
            let query = [
                ("language", language),
                ("append_to_response", "credits,content_ratings,images,external_ids,recommendations,similar"),
                ("include_image_language", pictures.as_str()),
            ];
            let found: Option<tv::TmdbShow> = self.get_json_up_to(&["tv", id], &query, MOVIE_AT_MOST).await?;
            let Some(mut found) = found else { return Ok(None) };
            let path = ["tv", id, "images"];
            let original = self
                .with_original_logos(&path, found.original_language.as_deref(), primary, &pictures, &mut found.images)
                .await?;
            Ok(Some(found.into_show(primary, original.as_deref())))
        })
    }

    fn season<'a>(
        &'a self,
        show: &'a str,
        number: u32,
        language: &'a str,
    ) -> BoxFuture<'a, metadata_api::Result<Option<Season>>> {
        Box::pin(async move {
            if !is_id(show) {
                return Ok(None);
            }
            let found = self.season_in(show, number, language).await?;
            Ok(self.with_english(show, found.into_iter().collect(), language).await?.pop())
        })
    }

    fn seasons<'a>(
        &'a self,
        show: &'a str,
        numbers: &'a [u32],
        language: &'a str,
    ) -> BoxFuture<'a, metadata_api::Result<Vec<Season>>> {
        Box::pin(async move {
            let found = self.seasons_in(show, numbers, language).await?;
            self.with_english(show, found, language).await
        })
    }

    /// The movie or show asked for with only its lists appended: its own
    /// details are a few KiB.
    fn related<'a>(
        &'a self,
        kind: &'a str,
        id: &'a str,
        language: &'a str,
    ) -> BoxFuture<'a, metadata_api::Result<Option<Related>>> {
        Box::pin(async move {
            let path = match kind {
                "movie" => "movie",
                "show" => "tv",
                _ => return Ok(None),
            };
            if !is_id(id) {
                return Ok(None);
            }
            let query = [("append_to_response", "recommendations,similar"), ("language", language)];
            let found: Option<Appended> = self.get_json(&[path, id], &query).await?;
            Ok(found.map(|found| related(kind_of(path), found.recommendations, found.similar).unwrap_or_default()))
        })
    }

    fn find_show<'a>(&'a self, provider: &'a str, id: &'a str) -> BoxFuture<'a, metadata_api::Result<Option<String>>> {
        Box::pin(async move {
            let source = match provider {
                "imdb" if is_imdb(id) => "imdb_id",
                "tvdb" if is_id(id) => "tvdb_id",
                _ => return Ok(None),
            };
            let found: Option<tv::FoundShows> = self.get_json(&["find", id], &[("external_source", source)]).await?;
            Ok(found.and_then(|found| found.tv_results.into_iter().next()).map(|show| show.id.to_string()))
        })
    }

    fn search_shows<'a>(&'a self, search: &'a MovieSearch) -> BoxFuture<'a, metadata_api::Result<Vec<MovieCandidate>>> {
        Box::pin(async move {
            let Some(title) = bounded(&search.title, TEXT_AT_MOST) else {
                return Ok(Vec::new());
            };
            let year = search.year.map(|y| y.to_string());
            let mut query = vec![("query", title.as_str()), ("include_adult", "false"), ("language", &search.language)];
            if let Some(year) = &year {
                query.push(("first_air_date_year", year));
            }
            let page: Option<tv::ShowPage> = self.get_json(&["search", "tv"], &query).await?;
            Ok(page
                .map(|page| page.results.into_iter().filter_map(tv::ShowResult::into_candidate).collect())
                .unwrap_or_default())
        })
    }

    /// TMDB's search of movies, shows and people at once (`search/multi`),
    /// its people left out.
    fn search_titles<'a>(
        &'a self,
        query: &'a str,
        language: &'a str,
    ) -> BoxFuture<'a, metadata_api::Result<Vec<TitleFound>>> {
        Box::pin(async move {
            let Some(query) = bounded(query, TEXT_AT_MOST) else {
                return Ok(Vec::new());
            };
            let asked = [("query", query.as_str()), ("include_adult", "false"), ("language", language)];
            let page: Option<ListPage> = self.get_json(&["search", "multi"], &asked).await?;
            Ok(titles_listed(page, None))
        })
    }

    fn title<'a>(
        &'a self,
        kind: &'a str,
        id: &'a str,
        language: &'a str,
    ) -> BoxFuture<'a, metadata_api::Result<Option<TitleFound>>> {
        Box::pin(async move {
            let path = match kind {
                "movie" => "movie",
                "show" => "tv",
                _ => return Ok(None),
            };
            if !is_id(id) {
                return Ok(None);
            }
            let found: Option<Value> = self.get_json(&[path, id], &[("language", language)]).await?;
            let Some(found) = found else { return Ok(None) };
            // One without a title, or an adult one, isn't shown.
            let Some(mut title) = listed_title(&found, Some(kind_of(path))) else { return Ok(None) };
            if title.kind == "show" {
                let mut seasons: Vec<u32> = found
                    .get("seasons")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.get("season_number")?.as_u64())
                    .filter_map(|n| u32::try_from(n).ok())
                    .filter(|n| *n > 0)
                    .collect();
                seasons.sort_unstable();
                seasons.dedup();
                seasons.truncate(SEASONS_AT_MOST);
                title.seasons = Some(seasons);
            }
            Ok(Some(title))
        })
    }

    fn title_list<'a>(
        &'a self,
        list: TitleList,
        page: u32,
        language: &'a str,
        region: Option<&'a str>,
    ) -> BoxFuture<'a, metadata_api::Result<TitleListPage>> {
        Box::pin(async move {
            let (path, kind): (&[&str], _) = match list {
                TitleList::Trending => (&["trending", "all", "week"], None),
                TitleList::PopularMovies => (&["discover", "movie"], Some("movie")),
                TitleList::PopularShows => (&["discover", "tv"], Some("show")),
                TitleList::UpcomingMovies => (&["movie", "upcoming"], Some("movie")),
            };
            let mut asked = vec![("language", language)];
            // TMDB's popular lists are the world's, whatever the region: the
            // most popular made in the language asked for (its first
            // subtag, `en` of `en-US`, as TMDB names it) are found instead.
            let original = Some(tmdb_language(primary_language(language)))
                .filter(|l| l.len() == 2 && l.bytes().all(|b| b.is_ascii_lowercase()));
            if matches!(list, TitleList::PopularMovies | TitleList::PopularShows) {
                asked.extend([("sort_by", "popularity.desc"), ("include_adult", "false")]);
                if let Some(original) = original {
                    asked.push(("with_original_language", original));
                }
            }
            // Popular shows are drama, comedy and the like: talk, news,
            // soap and reality TV, which top TMDB's list every day, are left out.
            if matches!(list, TitleList::PopularShows) {
                asked.push(("without_genres", POPULAR_SHOWS_WITHOUT));
            }
            // Only a country's two letters go: anything else asks for anywhere.
            if let Some(region) = region.filter(|r| r.len() == 2 && r.bytes().all(|b| b.is_ascii_alphabetic())) {
                asked.push(("region", region));
            }
            // The first page is TMDB's own without asking for it.
            let page = page.max(1);
            let numbered = page.to_string();
            if page > 1 {
                asked.push(("page", numbered.as_str()));
            }
            let found: Option<ListPage> = self.get_json(path, &asked).await?;
            let more = found.as_ref().is_some_and(|found| page < found.total_pages);
            // People trend too: only movies and shows are kept.
            Ok(TitleListPage { titles: titles_listed(found, kind), more })
        })
    }

    /// The person with their `combined_credits` appended.
    fn person_with_titles<'a>(
        &'a self,
        id: &'a str,
        language: &'a str,
    ) -> BoxFuture<'a, metadata_api::Result<Option<metadata_api::PersonWithTitles>>> {
        Box::pin(async move {
            if !is_id(id) {
                return Ok(None);
            }
            let query = [("language", language), ("append_to_response", "combined_credits")];
            let found: Option<TmdbPersonWithTitles> =
                self.get_json_up_to(&["person", id], &query, MOVIE_AT_MOST).await?;
            Ok(found.map(|found| {
                let titles = found.combined_credits.map(CombinedCredits::into_titles).unwrap_or_default();
                (found.person.into_person(), titles)
            }))
        })
    }

    fn small_picture(&self, file: &str) -> Option<String> {
        small_picture(file)
    }
}

/// Bosh's kind of what's at TMDB's `path` (`movie`, `tv`).
fn kind_of(path: &str) -> &'static str {
    if path == "tv" { "show" } else { "movie" }
}

/// A page of what TMDB lists (a search's results), each entry read on its
/// own ([`listed_title`]).
#[derive(Deserialize)]
struct ListPage {
    #[serde(default, deserialize_with = "whole_entries")]
    results: Vec<Value>,
    /// How many pages the list has, for those that are paged.
    #[serde(default)]
    total_pages: u32,
}

/// A page's movies and shows (of `kind`, when a list is all one), each
/// once, in its order; people and what [`listed_title`] leaves out are
/// left out.
fn titles_listed(page: Option<ListPage>, kind: Option<&'static str>) -> Vec<TitleFound> {
    let mut seen = HashSet::new();
    page.into_iter()
        .flat_map(|p| p.results)
        .filter_map(|entry| listed_title(&entry, kind))
        .filter(|title| seen.insert((title.kind, title.id.clone())))
        .collect()
}

/// A movie or show as one of TMDB's lists gives it (a search's result, a
/// recommendation, a person's credit), or its own details: `kind` where
/// the entry doesn't say (`media_type`). Read field by field, so an entry
/// with a field that isn't what it should be is passed over alone; so is
/// a person, an adult title, or one without an id or a title.
fn listed_title(entry: &Value, kind: Option<&'static str>) -> Option<TitleFound> {
    let mut title = listed_identity(entry, kind)?;
    title.overview = entry["overview"].as_str().and_then(|o| bounded(o, LONG_TEXT_AT_MOST));
    title.poster =
        entry["poster_path"].as_str().filter(|p| is_picture_path(p)).map(|p| format!("{IMAGES}{TITLE_POSTER}{p}"));
    Some(title)
}

// Moonbase returns relative picture paths and shorter overviews.
fn listed_identity(entry: &Value, kind: Option<&'static str>) -> Option<TitleFound> {
    let kind = match entry.get("media_type").and_then(Value::as_str) {
        Some("movie") => "movie",
        Some("tv") => "show",
        Some(_) => return None,
        None => kind?,
    };
    if entry.get("adult").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let id = entry.get("id")?.as_u64()?.to_string();
    let text = |name: &str| entry.get(name).and_then(Value::as_str);
    let (title, original, date) = match kind {
        "movie" => ("title", "original_title", "release_date"),
        _ => ("name", "original_name", "first_air_date"),
    };
    let title = text(title)
        .and_then(|t| bounded(t, TEXT_AT_MOST))
        .or_else(|| text(original).and_then(|t| bounded(t, TEXT_AT_MOST)))?;
    let date = text(date).filter(|d| d.len() == 10 && year_of(d).is_some()).map(str::to_owned);
    Some(TitleFound {
        kind,
        id,
        title,
        year: date.as_deref().and_then(year_of),
        date,
        overview: None,
        poster: None,
        seasons: None,
    })
}

/// A person with their credits appended.
#[derive(Deserialize)]
struct TmdbPersonWithTitles {
    #[serde(flatten)]
    person: TmdbPerson,
    #[serde(default)]
    combined_credits: Option<CombinedCredits>,
}

/// A person's credits in movies and shows, each entry read on its own.
#[derive(Deserialize, Default)]
struct CombinedCredits {
    #[serde(default, deserialize_with = "whole_entries")]
    cast: Vec<Value>,
    #[serde(default, deserialize_with = "whole_entries")]
    crew: Vec<Value>,
}

impl CombinedCredits {
    /// Their parts, cast first then crew in the jobs a work's page shows,
    /// each part once, in at most [`PERSON_TITLES_AT_MOST`] titles; a
    /// talk show's or the news's guest spot isn't their work.
    fn into_titles(self) -> Vec<PersonTitle> {
        let mut parts: Vec<PersonTitle> = Vec::new();
        let cast = self.cast.into_iter().map(|entry| (Some("cast"), entry));
        let crew = self.crew.into_iter().map(|entry| {
            let role = entry.get("job").and_then(Value::as_str).and_then(crew_role);
            (role, entry)
        });
        for (role, entry) in cast.chain(crew) {
            let Some(role) = role else { continue };
            let chat = entry
                .get("genre_ids")
                .and_then(Value::as_array)
                .is_some_and(|genres| genres.iter().filter_map(Value::as_u64).any(|g| CHAT_GENRES.contains(&g)));
            if chat {
                continue;
            }
            let Some(title) = listed_title(&entry, None) else { continue };
            let character = (role == "cast")
                .then(|| entry.get("character").and_then(Value::as_str).and_then(|c| bounded(c, TEXT_AT_MOST)))
                .flatten();
            let same = |p: &PersonTitle| {
                p.title.kind == title.kind && p.title.id == title.id && p.role == role && p.character == character
            };
            if !parts.iter().any(same) {
                parts.push(PersonTitle { title, role, character });
            }
        }
        // The newest titles, where there are more than are kept: TMDB's
        // order isn't by date. Undated ones last.
        let mut titles: Vec<(&str, &str, Option<&str>)> = Vec::new();
        for p in &parts {
            if !titles.iter().any(|(kind, id, _)| *kind == p.title.kind && *id == p.title.id) {
                titles.push((p.title.kind, &p.title.id, p.title.date.as_deref()));
            }
        }
        if titles.len() <= PERSON_TITLES_AT_MOST {
            return parts;
        }
        titles.sort_by(|a, b| b.2.is_some().cmp(&a.2.is_some()).then(b.2.cmp(&a.2)));
        let kept: Vec<(String, String)> = titles
            .into_iter()
            .take(PERSON_TITLES_AT_MOST)
            .map(|(kind, id, _)| (kind.to_owned(), id.to_owned()))
            .collect();
        parts.retain(|p| kept.iter().any(|(kind, id)| kind == p.title.kind && *id == p.title.id));
        parts
    }
}

/// A TMDB id: digits.
fn is_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 12 && id.bytes().all(|b| b.is_ascii_digit())
}

/// An IMDb title id: `tt` and digits.
pub fn is_imdb(id: &str) -> bool {
    id.strip_prefix("tt")
        .is_some_and(|digits| (1..=12).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// A page of search results.
#[derive(Deserialize)]
struct Page {
    #[serde(default, deserialize_with = "whole_entries")]
    results: Vec<SearchResult>,
}

#[derive(Deserialize)]
struct Found {
    #[serde(default, deserialize_with = "whole_entries")]
    movie_results: Vec<SearchResult>,
}

#[derive(Deserialize)]
struct SearchResult {
    id: u64,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    original_title: Option<String>,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    popularity: Option<f64>,
    #[serde(default)]
    vote_count: Option<u32>,
    #[serde(default)]
    poster_path: Option<String>,
}

impl SearchResult {
    fn into_candidate(self) -> Option<MovieCandidate> {
        let title = bounded(self.title.as_deref()?, TEXT_AT_MOST)?;
        Some(MovieCandidate {
            id: self.id.to_string(),
            original_title: self.original_title.as_deref().and_then(|t| bounded(t, TEXT_AT_MOST)),
            year: self.release_date.as_deref().and_then(year_of),
            popularity: self.popularity.filter(|p| p.is_finite()).unwrap_or(0.0),
            votes: self.vote_count.unwrap_or(0),
            poster: self
                .poster_path
                .as_deref()
                .filter(|p| is_picture_path(p))
                .map(|path| format!("{IMAGES}w185{path}")),
            title,
        })
    }
}

#[derive(Deserialize)]
struct Named {
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct Country {
    #[serde(default)]
    iso_3166_1: Option<String>,
}

#[derive(Deserialize)]
struct TmdbMovie {
    id: u64,
    #[serde(default)]
    imdb_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    original_title: Option<String>,
    #[serde(default)]
    original_language: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    tagline: Option<String>,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    runtime: Option<u32>,
    #[serde(default, deserialize_with = "whole_entries")]
    genres: Vec<Named>,
    #[serde(default, deserialize_with = "whole_entries")]
    production_companies: Vec<Named>,
    #[serde(default, deserialize_with = "whole_entries")]
    production_countries: Vec<Country>,
    #[serde(default)]
    vote_average: Option<f64>,
    #[serde(default)]
    vote_count: Option<u32>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    backdrop_path: Option<String>,
    #[serde(default)]
    credits: Option<Credits>,
    #[serde(default)]
    release_dates: Option<ReleaseDates>,
    #[serde(default)]
    images: Option<Images>,
    #[serde(default)]
    belongs_to_collection: Option<Collection>,
    #[serde(default)]
    recommendations: Option<RelatedPage>,
    #[serde(default)]
    similar: Option<RelatedPage>,
}

/// A page of the works TMDB relates one to (`recommendations`, `similar`),
/// as appended, each entry read on its own: an entry without a number
/// for its id is passed over.
#[derive(Deserialize, Default)]
pub(crate) struct RelatedPage {
    #[serde(default, deserialize_with = "whole_entries")]
    results: Vec<Value>,
}

/// A movie or show with only its lists appended
/// ([`MetadataProvider::related`]).
#[derive(Deserialize)]
struct Appended {
    #[serde(default)]
    recommendations: Option<RelatedPage>,
    #[serde(default)]
    similar: Option<RelatedPage>,
}

/// The works TMDB relates a movie or show (`kind`) to, each once, in its
/// order, at most [`RELATED_AT_MOST`] of each, with what the
/// recommendations say of each of their titles of its kind; `None` when
/// neither list was answered.
pub(crate) fn related(
    kind: &'static str,
    recommendations: Option<RelatedPage>,
    similar: Option<RelatedPage>,
) -> Option<Related> {
    if recommendations.is_none() && similar.is_none() {
        return None;
    }
    // A recommendation for adults is left out, as its reference would be:
    // it's never wanted as one missing.
    let ids = |page: &Option<RelatedPage>, recommended: bool| {
        let mut ids: Vec<String> = Vec::new();
        let entries = page.iter().flat_map(|p| &p.results);
        let entries = entries.filter(|entry| !recommended || entry.get("adult").and_then(Value::as_bool) != Some(true));
        for id in entries.filter_map(|entry| entry.get("id")?.as_u64()) {
            let id = id.to_string();
            if ids.len() < RELATED_AT_MOST && !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    };
    let recommended = ids(&recommendations, true);
    let mut recommended_titles: Vec<TitleFound> = Vec::new();
    for title in recommendations.iter().flat_map(|p| &p.results).filter_map(|entry| listed_title(entry, Some(kind))) {
        if title.kind == kind && recommended.contains(&title.id) && !recommended_titles.iter().any(|t| t.id == title.id)
        {
            recommended_titles.push(title);
        }
    }
    Some(Related { recommended, similar: ids(&similar, false), recommended_titles })
}

/// A collection (a box set) as `/collection/{id}` gives it.
#[derive(Deserialize)]
struct TmdbBoxSet {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    backdrop_path: Option<String>,
    #[serde(default, deserialize_with = "whole_entries")]
    parts: Vec<TmdbBoxSetPart>,
    #[serde(default)]
    images: Option<Images>,
}

/// One of a collection's films.
#[derive(Deserialize)]
struct TmdbBoxSetPart {
    id: u64,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    original_title: Option<String>,
    #[serde(default)]
    release_date: Option<String>,
}

impl TmdbBoxSet {
    fn into_box_set(self, primary: &str) -> BoxSetFound {
        let images = self.images.unwrap_or_default();
        let pictures = work_pictures(self.poster_path.as_ref(), self.backdrop_path.as_ref(), images, primary, None);
        let urls = |kind: &str| pictures.iter().filter(|p| p.kind == kind).map(|p| p.url.clone()).collect();
        BoxSetFound {
            // None given: empty, and the set keeps the name its films gave.
            name: self.name.as_deref().and_then(|n| bounded(n, TEXT_AT_MOST)).unwrap_or_default(),
            summary: self.overview.as_deref().and_then(|o| bounded(o, LONG_TEXT_AT_MOST)),
            posters: urls("poster"),
            backdrops: urls("backdrop"),
            parts: self
                .parts
                .into_iter()
                .take(BOX_SET_PARTS_AT_MOST)
                .filter_map(|p| {
                    let title = p.title.or(p.original_title).as_deref().and_then(|t| bounded(t, TEXT_AT_MOST))?;
                    let date = p.release_date.filter(|d| year_of(d).is_some() && d.len() == 10);
                    Some((p.id.to_string(), title, date))
                })
                .collect(),
        }
    }
}

/// The collection a movie belongs to (a box set).
#[derive(Deserialize)]
struct Collection {
    id: u64,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize, Default)]
struct Credits {
    #[serde(default, deserialize_with = "whole_entries")]
    cast: Vec<CastMember>,
    #[serde(default, deserialize_with = "whole_entries")]
    crew: Vec<CrewMember>,
}

/// One of TMDB's lists without the entries that can't be read, and empty
/// where it says `null`. One such entry must not cost the rest: a few credits
/// lack their person's id and name, and a search can find a film without its
/// id.
fn whole_entries<'de, D: Deserializer<'de>, T: DeserializeOwned>(deserializer: D) -> Result<Vec<T>, D::Error> {
    let listed = Option::<Vec<Value>>::deserialize(deserializer)?.unwrap_or_default();
    let read = |entry| {
        serde_json::from_value(entry).inspect_err(|err| tracing::debug!("an entry from TMDB left out: {err}")).ok()
    };
    Ok(listed.into_iter().filter_map(read).collect())
}

#[derive(Deserialize)]
struct CastMember {
    id: u64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    character: Option<String>,
    #[serde(default)]
    order: Option<u32>,
    #[serde(default)]
    profile_path: Option<String>,
}

#[derive(Deserialize)]
struct CrewMember {
    id: u64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    job: Option<String>,
    #[serde(default)]
    profile_path: Option<String>,
}

#[derive(Deserialize, Default)]
struct ReleaseDates {
    #[serde(default, deserialize_with = "whole_entries")]
    results: Vec<CountryReleases>,
}

#[derive(Deserialize)]
struct CountryReleases {
    #[serde(default)]
    iso_3166_1: Option<String>,
    #[serde(default, deserialize_with = "whole_entries")]
    release_dates: Vec<Release>,
}

#[derive(Deserialize)]
struct Release {
    #[serde(default)]
    certification: Option<String>,
    /// 1 premiere, 2 limited, 3 theatrical, 4 digital, 5 physical, 6 TV.
    #[serde(default, rename = "type")]
    kind: Option<u8>,
}

#[derive(Deserialize, Default)]
pub(crate) struct Images {
    #[serde(default, deserialize_with = "whole_entries")]
    posters: Vec<Image>,
    #[serde(default, deserialize_with = "whole_entries")]
    backdrops: Vec<Image>,
    #[serde(default, deserialize_with = "whole_entries")]
    pub(crate) logos: Vec<Image>,
}

#[derive(Deserialize)]
pub(crate) struct Image {
    #[serde(default)]
    file_path: Option<String>,
    #[serde(default)]
    iso_639_1: Option<String>,
}

impl Image {
    /// Where a logo is fetched from: its path, an SVG's asked for as a PNG
    /// (`.png` in place of `.svg`), which TMDB makes at the size asked
    /// with its see-through parts kept, as only JPEG, PNG, WebP and GIF
    /// are kept. `None` for a path that isn't a picture's.
    fn logo_path(&self) -> Option<String> {
        let path = self.file_path.as_deref().filter(|p| is_picture_path(p))?;
        // A picture's path is ASCII, so cut anywhere.
        let stem = path.len().saturating_sub(4);
        Some(if path[stem..].eq_ignore_ascii_case(".svg") { format!("{}.png", &path[..stem]) } else { path.to_owned() })
    }
}

#[derive(Deserialize)]
struct TmdbPerson {
    id: u64,
    #[serde(default)]
    imdb_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    biography: Option<String>,
    #[serde(default)]
    birthday: Option<String>,
    #[serde(default)]
    deathday: Option<String>,
    #[serde(default)]
    place_of_birth: Option<String>,
    #[serde(default)]
    profile_path: Option<String>,
}

impl TmdbPerson {
    fn into_person(self) -> Person {
        let mut ids = vec![("tmdb", self.id.to_string())];
        if let Some(imdb) = self.imdb_id.filter(|id| is_imdb_name(id)) {
            ids.push(("imdb", imdb));
        }
        let date = |d: Option<String>| d.filter(|d| d.len() == 10 && year_of(d).is_some());
        Person {
            ids,
            name: self.name.as_deref().and_then(|n| bounded(n, TEXT_AT_MOST)).unwrap_or_else(|| self.id.to_string()),
            biography: self.biography.as_deref().and_then(|t| bounded(t, LONG_TEXT_AT_MOST)),
            born: date(self.birthday),
            died: date(self.deathday),
            birthplace: self.place_of_birth.as_deref().and_then(|t| bounded(t, TEXT_AT_MOST)),
            photo: photo_url(self.profile_path.as_deref()),
        }
    }
}

/// Where a person's photo is, at the size the server serves from.
fn photo_url(path: Option<&str>) -> Option<String> {
    path.filter(|p| is_picture_path(p)).map(|p| format!("{IMAGES}w185{p}"))
}

/// The role a crew job is credited as, for the jobs a work's page shows.
fn crew_role(job: &str) -> Option<&'static str> {
    match job {
        "Director" => Some("director"),
        "Screenplay" | "Writer" | "Story" | "Novel" | "Author" | "Characters" => Some("writer"),
        "Producer" => Some("producer"),
        "Original Music Composer" | "Music" => Some("composer"),
        _ => None,
    }
}

impl Credits {
    /// Cast in their order, then crew, each person once in each role.
    fn into_credits(self) -> Vec<Credit> {
        let mut cast: Vec<CastMember> = self.cast;
        cast.sort_by_key(|c| c.order.unwrap_or(u32::MAX));
        let mut credits: Vec<Credit> = Vec::new();
        for member in cast {
            if credits.len() >= CAST_AT_MOST {
                break;
            }
            let Some(name) = member.name.as_deref().and_then(|n| bounded(n, TEXT_AT_MOST)) else { continue };
            let person = member.id.to_string();
            if credits.iter().any(|c| c.person == person) {
                continue;
            }
            credits.push(Credit {
                order: u32::try_from(credits.len()).unwrap_or(u32::MAX),
                person,
                name,
                role: "cast",
                character: member.character.as_deref().and_then(|c| bounded(c, TEXT_AT_MOST)),
                photo: photo_url(member.profile_path.as_deref()),
            });
        }
        // Directors first, then writers, producers and composers, each in
        // TMDB's order: the cap leaves out the least of them.
        let mut members: Vec<(&'static str, CrewMember)> =
            self.crew.into_iter().filter_map(|m| m.job.as_deref().and_then(crew_role).map(|role| (role, m))).collect();
        members.sort_by_key(|(role, _)| ["director", "writer", "producer", "composer"].iter().position(|r| r == role));
        let mut crew = 0_usize;
        for (role, member) in members {
            if crew >= CREW_AT_MOST {
                break;
            }
            let Some(name) = member.name.as_deref().and_then(|n| bounded(n, TEXT_AT_MOST)) else { continue };
            let person = member.id.to_string();
            if credits.iter().any(|c| c.person == person && c.role == role) {
                continue;
            }
            let order = credits.iter().filter(|c| c.role == role).count();
            credits.push(Credit {
                order: u32::try_from(order).unwrap_or(u32::MAX),
                person,
                name,
                role,
                character: None,
                photo: photo_url(member.profile_path.as_deref()),
            });
            crew += 1;
        }
        credits
    }
}

impl ReleaseDates {
    /// Each country's age rating: its theatrical release's, else the
    /// first it has.
    fn into_ratings(self) -> Vec<(String, String)> {
        let mut ratings: Vec<(String, String)> = Vec::new();
        for country in self.results {
            let Some(code) = country.iso_3166_1.filter(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase()))
            else {
                continue;
            };
            let rated = |r: &&Release| r.certification.as_deref().is_some_and(|c| !c.trim().is_empty());
            let release = country
                .release_dates
                .iter()
                .filter(rated)
                .find(|r| r.kind == Some(3))
                .or_else(|| country.release_dates.iter().find(rated));
            let Some(rating) = release.and_then(|r| r.certification.as_deref()).and_then(|c| bounded(c, 16)) else {
                continue;
            };
            if !ratings.iter().any(|(known, _)| *known == code) && ratings.len() < 100 {
                ratings.push((code, rating));
            }
        }
        ratings
    }
}

impl TmdbMovie {
    /// The movie, its pictures ordered for a library in `primary`'s
    /// language and the movie's `original` one, as pictures are tagged.
    fn into_movie(self, primary: &str, original: Option<&str>) -> Movie {
        let mut ids = vec![("tmdb", self.id.to_string())];
        if let Some(imdb) = self.imdb_id.filter(|id| is_imdb(id)) {
            ids.push(("imdb", imdb));
        }
        let names = |list: Vec<Named>| -> Vec<String> {
            let mut names: Vec<String> = Vec::new();
            for name in list.into_iter().filter_map(|n| n.name.as_deref().and_then(|n| bounded(n, TEXT_AT_MOST))) {
                if names.len() < LIST_AT_MOST && !names.iter().any(|known| known.eq_ignore_ascii_case(&name)) {
                    names.push(name);
                }
            }
            names
        };
        let date = self.release_date.filter(|d| year_of(d).is_some() && d.len() == 10);
        let pictures = work_pictures(
            self.poster_path.as_ref(),
            self.backdrop_path.as_ref(),
            self.images.unwrap_or_default(),
            primary,
            original,
        );
        let title = self.title.as_deref().and_then(|t| bounded(t, TEXT_AT_MOST));
        let original_title = self.original_title.as_deref().and_then(|t| bounded(t, TEXT_AT_MOST));
        Movie {
            ids,
            // A movie TMDB has no title for in this language goes by its
            // original one.
            title: title.or_else(|| original_title.clone()).unwrap_or_else(|| self.id.to_string()),
            original_title,
            original_language: original_language(self.original_language.as_deref()),
            summary: self.overview.as_deref().and_then(|t| bounded(t, LONG_TEXT_AT_MOST)),
            tagline: self.tagline.as_deref().and_then(|t| bounded(t, TEXT_AT_MOST)),
            year: date.as_deref().and_then(year_of),
            date,
            runtime: self.runtime.and_then(runtime),
            genres: names(self.genres),
            studios: names(self.production_companies),
            countries: {
                let mut codes: Vec<String> = Vec::new();
                for code in self.production_countries.into_iter().filter_map(|c| c.iso_3166_1) {
                    if code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase()) && !codes.contains(&code) {
                        codes.push(code);
                    }
                }
                codes.truncate(LIST_AT_MOST);
                codes
            },
            rating: self.vote_average.filter(|r| r.is_finite() && (0.0..=10.0).contains(r)),
            votes: self.vote_count,
            pictures,
            content_ratings: self.release_dates.map(ReleaseDates::into_ratings).unwrap_or_default(),
            credits: self.credits.map(Credits::into_credits).unwrap_or_default(),
            collection: self.belongs_to_collection.and_then(|c| {
                let name = c.name.as_deref().and_then(|n| bounded(n, TEXT_AT_MOST))?;
                Some((c.id.to_string(), name))
            }),
            related: related("movie", self.recommendations, self.similar),
        }
    }
}

/// A language tag's language: `fr` of `fr-CA`.
fn primary_language(language: &str) -> &str {
    language.split('-').next().unwrap_or_default()
}

/// A language as TMDB names it in a work's `original_language`: Norwegian's
/// written forms (`nb`, `nn`) are its `no`, and the old codes for Hebrew,
/// Indonesian and Yiddish (`iw`, `in`, `ji`) its `he`, `id` and `yi`,
/// Cantonese (`yue`) its `cn`, and Filipino (`fil`) its `tl`.
fn tmdb_language(language: &str) -> &str {
    match language {
        "nb" | "nn" => "no",
        "iw" => "he",
        "in" => "id",
        "ji" => "yi",
        "yue" => "cn",
        "fil" => "tl",
        other => other,
    }
}

/// The languages a work's pictures are asked in (`include_image_language`):
/// the library's, then without text, then English's, which most have.
fn picture_languages(primary: &str) -> String {
    if primary == "en" { "en,null".to_owned() } else { format!("{primary},null,en") }
}

/// The size a logo is fetched at: as uploaded (an SVG's made 2000 pixels
/// wide), so a 4K screen's is sharp; smaller ones are made from it.
const LOGO_SIZE: &str = "original";

/// A logo's language tier (catalog.md#artwork): 0 the library's language
/// (`primary`), 1 the work's `original` one, 2 any.
fn logo_tier(language: Option<&str>, primary: &str, original: Option<&str>) -> u8 {
    match language {
        Some(l) if l == primary => 0,
        Some(l) if Some(l) == original => 1,
        _ => 2,
    }
}

/// A work's pictures, each kind's best first: TMDB's own choice of poster
/// and backdrop, then the rest as it ranks them. Logos have no choice of
/// TMDB's and carry words, so they go by language: the library's, then the
/// work's original one, then any (catalog.md#artwork), each with its tier.
/// An SVG logo is asked for as a PNG ([`Image::logo_path`]).
fn work_pictures(
    poster: Option<&String>,
    backdrop: Option<&String>,
    images: Images,
    primary: &str,
    original: Option<&str>,
) -> Vec<Picture> {
    let mut logos: Vec<Image> = images
        .logos
        .iter()
        .filter_map(|logo| Some(Image { file_path: Some(logo.logo_path()?), iso_639_1: logo.iso_639_1.clone() }))
        .collect();
    logos.sort_by_key(|logo| logo_tier(logo.iso_639_1.as_deref(), primary, original));
    let mut pictures = Vec::new();
    for (kind, chosen, others, size) in [
        ("poster", poster, &images.posters, "w780"),
        ("backdrop", backdrop, &images.backdrops, "w1280"),
        ("logo", None, &logos, LOGO_SIZE),
    ] {
        let tagged = |path: &str| others.iter().find(|i| i.file_path.as_deref() == Some(path));
        let language_of = |path: &str| {
            tagged(path)
                .and_then(|i| i.iso_639_1.clone())
                .filter(|l| (2..=3).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_lowercase()))
        };
        let paths = chosen.into_iter().chain(others.iter().filter_map(|i| i.file_path.as_ref()));
        let mut seen: Vec<&str> = Vec::new();
        for path in paths.filter(|p| is_picture_path(p)) {
            if seen.len() >= PICTURES_AT_MOST {
                break;
            }
            if seen.contains(&path.as_str()) {
                continue;
            }
            seen.push(path);
            let tier = (kind == "logo")
                .then(|| logo_tier(tagged(path).and_then(|i| i.iso_639_1.as_deref()), primary, original));
            pictures.push(Picture { kind, url: format!("{IMAGES}{size}{path}"), language: language_of(path), tier });
        }
    }
    pictures
}

/// An IMDb name id: `nm` and digits.
fn is_imdb_name(id: &str) -> bool {
    id.strip_prefix("nm")
        .is_some_and(|digits| (1..=12).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// Where TMDB keeps the picture named `file`, small.
fn small_picture(file: &str) -> Option<String> {
    let path = format!("/{file}");
    is_picture_path(&path).then(|| format!("{IMAGES}w185{path}"))
}

/// A picture's path as TMDB gives it: `/` and a file name, nothing that
/// could lead elsewhere.
fn is_picture_path(path: &str) -> bool {
    path.len() <= 100
        && path.strip_prefix('/').is_some_and(|name| {
            !name.is_empty()
                && !name.starts_with('.')
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
        })
}

/// The year of a `YYYY-MM-DD` date.
fn year_of(date: &str) -> Option<i32> {
    let year = date.get(..4)?;
    if !year.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    year.parse().ok().filter(|y| (1870..=2200).contains(y))
}

/// A runtime in minutes, as TMDB gives it: 0 for one it doesn't know,
/// and none longer than 100 hours.
fn runtime(minutes: u32) -> Option<u32> {
    (minutes > 0 && minutes < 100 * 60).then_some(minutes)
}

/// A movie's details, for its runtime alone.
#[derive(Deserialize)]
struct TmdbRuntime {
    runtime: Option<u32>,
}

/// TMDB's original language, ISO 639-1 (`en`, `ja`), as playback compares
/// tracks' languages; none for its `xx` (no language), or a code that
/// isn't one. TMDB's `cn` is Cantonese (`yue`).
pub(crate) fn original_language(code: Option<&str>) -> Option<String> {
    image_language(code).map(|code| if code == "cn" { "yue".to_owned() } else { code })
}

/// TMDB's original language as its pictures are tagged (`cn` kept as
/// it is); none for `xx`, or a code that isn't one.
fn image_language(code: Option<&str>) -> Option<String> {
    let code = code?.trim().to_ascii_lowercase();
    let ok = (2..=3).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase()) && code != "xx";
    ok.then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recommendation_for_adults_isnt_one() {
        let page = |results: Value| Some(RelatedPage { results: serde_json::from_value(results).unwrap() });
        // Held apart, as the check for words in a settings schema reads a
        // quoted title as one.
        let (one, two) = ("One", "Two");
        let found = related(
            "movie",
            page(serde_json::json!([{"id": 1, "title": one}, {"id": 2, "title": two, "adult": true}, {"id": 3}])),
            page(serde_json::json!([{"id": 2, "adult": true}])),
        )
        .unwrap();
        assert_eq!((found.recommended, found.similar), (vec!["1".to_owned(), "3".to_owned()], vec!["2".to_owned()]));
        assert_eq!(found.recommended_titles.len(), 1);
    }

    #[test]
    fn a_persons_guest_spots_on_talk_shows_and_the_news_arent_their_work() {
        // Titles as variables: a settings schema's check reads quoted ones
        // in this file as words.
        let (adult, no_id, kept) = ("Adult", "No id", "Kept");
        let credits: CombinedCredits = serde_json::from_value(serde_json::json!({
            "cast": [
                {"id": 1, "media_type": "tv", "name": "Late Night", "genre_ids": [10767], "character": "Self"},
                {"id": 2, "media_type": "tv", "name": "The News", "genre_ids": [10763, 99], "character": "Self"},
                {"id": 3, "media_type": "tv", "name": "A Drama", "genre_ids": [18], "character": "Ann"},
                {"id": 4, "media_type": "movie", "title": adult, "adult": true},
                {"id": "five", "media_type": "movie", "title": no_id},
                {"id": 6, "media_type": "movie", "title": 7},
                {"id": 8, "media_type": "movie", "title": kept, "release_date": "2001-02-03", "genre_ids": "odd"},
            ],
            "crew": [{"id": 3, "media_type": "tv", "name": "A Drama", "job": "Producer"}],
        }))
        .unwrap();
        let titles = credits.into_titles();
        let parts: Vec<(&str, &str)> = titles.iter().map(|p| (p.title.id.as_str(), p.role)).collect();
        assert_eq!(parts, [("3", "cast"), ("8", "cast"), ("3", "producer")], "an odd entry is passed over alone");
    }

    #[test]
    fn keys_go_by_their_shape() {
        assert!(matches!(Key::of("0123456789abcdef0123456789abcdef"), Some(Key::Query(_))));
        assert!(matches!(Key::of("eyJhbGciOiJIUzI1NiJ9.eyJhdWQiOiIxIn0.c2ln"), Some(Key::Bearer(_))));
        assert!(Key::of("a key&with=stuff").is_none());
    }

    #[test]
    fn an_original_language_is_a_language_code() {
        assert_eq!(original_language(Some("en")).as_deref(), Some("en"));
        assert_eq!(original_language(Some(" JA ")).as_deref(), Some("ja"));
        assert_eq!(original_language(Some("cn")).as_deref(), Some("yue"), "TMDB's Cantonese");
        for none in [None, Some(""), Some("xx"), Some("english"), Some("e1")] {
            assert_eq!(original_language(none), None, "{none:?}");
        }
    }

    /// A logo in `language`, named after it.
    fn logo(name: &str, language: Option<&str>) -> Image {
        Image { file_path: Some(format!("/{name}")), iso_639_1: language.map(str::to_owned) }
    }

    fn logos(pictures: &[Picture]) -> Vec<(&str, Option<&str>)> {
        pictures
            .iter()
            .filter(|p| p.kind == "logo")
            .map(|p| (p.url.strip_prefix("https://image.tmdb.org/t/p/original/").unwrap(), p.language.as_deref()))
            .collect()
    }

    #[test]
    fn logos_go_by_the_librarys_language_then_the_works_then_any() {
        let images = || Images {
            posters: Vec::new(),
            backdrops: Vec::new(),
            logos: vec![
                logo("none.png", None),
                logo("de.png", Some("de")),
                logo("ja.png", Some("ja")),
                logo("en.png", Some("en")),
                logo("en2.png", Some("en")),
            ],
        };
        let pictures = work_pictures(None, None, images(), "en", Some("ja"));
        assert_eq!(
            logos(&pictures),
            [
                ("en.png", Some("en")),
                ("en2.png", Some("en")),
                ("ja.png", Some("ja")),
                ("none.png", None),
                ("de.png", Some("de")),
            ],
            "the library's, then the work's, then the rest in TMDB's order",
        );
        let tiers: Vec<Option<u8>> = pictures.iter().map(|p| p.tier).collect();
        assert_eq!(tiers, [Some(0), Some(0), Some(1), Some(2), Some(2)]);
        let pictures = work_pictures(None, None, images(), "ja", Some("ja"));
        assert_eq!(logos(&pictures)[0], ("ja.png", Some("ja")));
        let pictures = work_pictures(None, None, images(), "fr", None);
        assert_eq!(logos(&pictures)[0], ("none.png", None), "TMDB's order, with none in either language");
    }

    #[test]
    fn svg_logos_are_asked_for_as_pngs_and_posters_stay_first() {
        let images = Images {
            posters: vec![logo("p.jpg", Some("en"))],
            backdrops: Vec::new(),
            logos: vec![logo("a.svg", Some("en")), logo("b.SVG", None), logo("c.png", Some("en"))],
        };
        let pictures = work_pictures(Some(&"/p.jpg".to_owned()), None, images, "en", None);
        let kinds: Vec<&str> = pictures.iter().map(|p| p.kind).collect();
        assert_eq!(kinds, ["poster", "logo", "logo", "logo"]);
        assert_eq!(pictures[0].tier, None, "only logos have a tier");
        assert_eq!(logos(&pictures), [("a.png", Some("en")), ("c.png", Some("en")), ("b.png", None)]);
        let svg = |path: &str| Image { file_path: Some(path.to_owned()), iso_639_1: None }.logo_path();
        assert_eq!(svg("/x.svg").as_deref(), Some("/x.png"));
        assert_eq!(svg("/svg").as_deref(), Some("/svg"), "no extension");
        assert_eq!(svg("/x.svg/").as_deref(), None, "not a picture's path");
    }

    #[test]
    fn pictures_are_asked_in_the_librarys_language_then_none_then_english() {
        assert_eq!(picture_languages(primary_language("fr-CA")), "fr,null,en");
        assert_eq!(picture_languages("en"), "en,null");
        assert_eq!(image_language(Some("cn")).as_deref(), Some("cn"), "as pictures are tagged");
        assert_eq!(image_language(Some("xx")), None);
    }

    #[test]
    fn only_picture_paths_that_stay_put() {
        assert!(is_picture_path("/kXz8.jpg"));
        for bad in ["", "/", "kXz8.jpg", "/../x.jpg", "/a/b.jpg", "//host/x.jpg", "/x.jpg?y"] {
            assert!(!is_picture_path(bad), "{bad}");
        }
    }

    #[test]
    fn years_come_from_dates() {
        assert_eq!(year_of("1995-12-15"), Some(1995));
        assert_eq!(year_of(""), None);
        assert_eq!(year_of("abcd-01-01"), None);
        assert_eq!(year_of("0001-01-01"), None);
    }

    #[test]
    fn crew_keeps_the_jobs_a_page_shows_each_person_once_a_role() {
        let credits = Credits {
            cast: vec![
                CastMember {
                    id: 2,
                    name: Some("B".into()),
                    character: Some("Two".into()),
                    order: Some(1),
                    profile_path: None,
                },
                CastMember {
                    id: 1,
                    name: Some("A".into()),
                    character: None,
                    order: Some(0),
                    profile_path: Some("/a.jpg".into()),
                },
                CastMember { id: 1, name: Some("A".into()), character: None, order: Some(5), profile_path: None },
            ],
            crew: vec![
                CrewMember { id: 1, name: Some("A".into()), job: Some("Director".into()), profile_path: None },
                CrewMember { id: 1, name: Some("A".into()), job: Some("Screenplay".into()), profile_path: None },
                CrewMember { id: 1, name: Some("A".into()), job: Some("Writer".into()), profile_path: None },
                CrewMember { id: 3, name: Some("C".into()), job: Some("Gaffer".into()), profile_path: None },
            ],
        }
        .into_credits();
        let roles: Vec<(&str, &str, u32)> = credits.iter().map(|c| (c.person.as_str(), c.role, c.order)).collect();
        assert_eq!(roles, [("1", "cast", 0), ("2", "cast", 1), ("1", "director", 0), ("1", "writer", 0)]);
        assert_eq!(credits[0].photo.as_deref(), Some("https://image.tmdb.org/t/p/w185/a.jpg"));
    }

    #[test]
    fn credits_without_their_person_are_left_out() {
        let credits: Credits = serde_json::from_value(serde_json::json!({
            "cast": [
                {"character": "Nobody", "credit_id": "a", "order": 0},
                {"id": 1, "name": "Keanu Reeves", "character": "Neo", "order": 1},
            ],
            "crew": [
                {"job": "Director", "department": "Directing", "person_id": "b", "credit_id": "b"},
                {"id": null, "name": null, "job": "Director"},
                {"id": 11, "name": "Lana Wachowski", "job": "Director"},
            ],
        }))
        .unwrap();
        let people: Vec<String> = credits.into_credits().into_iter().map(|c| c.person).collect();
        assert_eq!(people, ["1", "11"]);

        let none: Credits = serde_json::from_value(serde_json::json!({"cast": null, "crew": null})).unwrap();
        assert!(none.into_credits().is_empty());
        let none: CombinedCredits = serde_json::from_value(serde_json::json!({"cast": null, "crew": null})).unwrap();
        assert!(none.into_titles().is_empty());
    }

    #[test]
    fn found_movies_and_a_box_sets_films_without_an_id_are_left_out() {
        let films = serde_json::json!([
            {"original_title": "No Number"},
            {"id": null, "original_title": "Null"},
            {"id": 603, "original_title": "The Matrix", "release_date": "1999-03-30"},
        ]);
        let ids = |found: Vec<SearchResult>| found.into_iter().map(|r| r.id).collect::<Vec<_>>();
        let page: Page = serde_json::from_value(serde_json::json!({"results": films})).unwrap();
        assert_eq!(ids(page.results), [603]);
        let found: Found = serde_json::from_value(serde_json::json!({"movie_results": films})).unwrap();
        assert_eq!(ids(found.movie_results), [603]);
        let set = serde_json::json!({"name": "The Matrix Collection", "parts": films});
        let set = serde_json::from_value::<TmdbBoxSet>(set).unwrap().into_box_set("en");
        assert_eq!(set.parts, [("603".to_owned(), "The Matrix".to_owned(), Some("1999-03-30".to_owned()))]);
    }

    #[test]
    fn a_null_list_is_an_empty_one() {
        let none: Page = serde_json::from_value(serde_json::json!({"results": null})).unwrap();
        assert!(none.results.is_empty());
        let none: Found = serde_json::from_value(serde_json::json!({"movie_results": null})).unwrap();
        assert!(none.movie_results.is_empty());
        let none: ListPage = serde_json::from_value(serde_json::json!({"results": null})).unwrap();
        assert!(titles_listed(Some(none), None).is_empty());
        let set = serde_json::json!({"name": "The Matrix Collection", "parts": null, "images": null});
        let set = serde_json::from_value::<TmdbBoxSet>(set).unwrap().into_box_set("en");
        assert_eq!((set.name.as_str(), set.parts.len()), ("The Matrix Collection", 0));

        let movie: TmdbMovie = serde_json::from_value(serde_json::json!({
            "id": 603, "original_title": "The Matrix",
            "genres": null, "production_companies": null, "production_countries": null,
            "release_dates": {"results": [
                {"iso_3166_1": "DE", "release_dates": null},
                {"iso_3166_1": "US", "release_dates": [{"certification": "R", "type": 3}]},
            ]},
            "images": {"posters": null, "backdrops": null, "logos": null},
            "recommendations": {"results": null}, "similar": {"results": null},
        }))
        .unwrap();
        let movie = movie.into_movie("en", None);
        assert_eq!(movie.title, "The Matrix");
        assert!(movie.genres.is_empty() && movie.pictures.is_empty());
        let none: ReleaseDates = serde_json::from_value(serde_json::json!({"results": null})).unwrap();
        assert!(none.results.is_empty());
    }

    #[test]
    fn directors_are_kept_however_many_crew_come_before_them() {
        let mut crew: Vec<CrewMember> = (0..40)
            .map(|i| CrewMember {
                id: 100 + i,
                name: Some(format!("W{i}")),
                job: Some("Characters".into()),
                profile_path: None,
            })
            .collect();
        crew.push(CrewMember { id: 7, name: Some("D".into()), job: Some("Director".into()), profile_path: None });
        let credits = Credits { cast: Vec::new(), crew }.into_credits();
        assert_eq!(credits.len(), CREW_AT_MOST);
        assert_eq!((credits[0].person.as_str(), credits[0].role), ("7", "director"));
        assert_eq!(credits.iter().filter(|c| c.role == "writer").count(), CREW_AT_MOST - 1);
    }

    #[test]
    fn a_countrys_rating_is_its_theatrical_releases() {
        let dates: ReleaseDates = serde_json::from_value(serde_json::json!({"results": [
            {"iso_3166_1": "US", "release_dates": [
                {"certification": "", "type": 1}, {"certification": "PG-13", "type": 4}, {"certification": "R", "type": 3}]},
            {"iso_3166_1": "GB", "release_dates": [{"certification": "15", "type": 5}]},
            {"iso_3166_1": "FR", "release_dates": [{"certification": "", "type": 3}]},
            {"iso_3166_1": "usa", "release_dates": [{"certification": "X", "type": 3}]},
        ]}))
        .unwrap();
        assert_eq!(dates.into_ratings(), [("US".to_owned(), "R".to_owned()), ("GB".to_owned(), "15".to_owned())]);
    }

    #[test]
    fn ids_are_checked_before_they_go_in_an_address() {
        assert!(is_id("949"));
        assert!(!is_id("949/../x"));
        assert!(is_imdb("tt0113277"));
        assert!(!is_imdb("tt"));
        assert!(!is_imdb("nm0000158"));
    }

    #[test]
    fn a_small_picture_is_only_one_tmdb_names() {
        assert_eq!(small_picture("abc.jpg").as_deref(), Some("https://image.tmdb.org/t/p/w185/abc.jpg"));
        for bad in ["", ".hidden", "a/b.jpg", "a?b.jpg"] {
            assert_eq!(small_picture(bad), None, "{bad}");
        }
    }
}
