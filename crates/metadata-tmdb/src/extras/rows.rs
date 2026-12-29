//! Moonbase 3.2.0's TMDB presets. Only the literals below can select a
//! path. A custom reference is a different namespace from a title ID.

use super::{Extras, Kind, Result, malformed, number, path, score, valid_id};
use metadata_api::TitleFound;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;
use uuid::Uuid;

pub(super) type CacheKey = (Uuid, Row, String, Option<i64>);

const MAX_ITEMS: usize = 500;
const CHARTS: &[(&str, Option<Kind>)] = &[
    ("movie/popular", Some(Kind::Movie)),
    ("movie/top_rated", Some(Kind::Movie)),
    ("movie/now_playing", Some(Kind::Movie)),
    ("movie/upcoming", Some(Kind::Movie)),
    ("tv/popular", Some(Kind::Tv)),
    ("tv/top_rated", Some(Kind::Tv)),
    ("tv/airing_today", Some(Kind::Tv)),
    ("tv/on_the_air", Some(Kind::Tv)),
    ("trending/movie/day", Some(Kind::Movie)),
    ("trending/movie/week", Some(Kind::Movie)),
    ("trending/tv/day", Some(Kind::Tv)),
    ("trending/tv/week", Some(Kind::Tv)),
    ("trending/all/day", None),
    ("trending/all/week", None),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum List {
    User(u64),
    Collection(u64),
}

impl List {
    pub fn parse(name: &str, id: &str) -> Option<Self> {
        if id.is_empty() || id.len() > 18 || id.starts_with('0') || !id.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let id = id.parse().ok()?;
        match name {
            "user_list" => Some(Self::User(id)),
            "movie_collection" => Some(Self::Collection(id)),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Params {
    Empty {},
    Id { id: String },
    Region { region: String },
}

#[derive(Clone, PartialEq, Eq)]
enum Preset {
    Chart(&'static str, Option<Kind>),
    List(List),
    Drama,
    Anime,
    Digital(String),
    Gems,
    Service(&'static str, String, Option<Kind>),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Row(Preset);

impl Row {
    pub fn parse(source: &str, name: &str, params: &str) -> Option<Self> {
        if params.len() > 256 || !params.trim_start().starts_with('{') {
            return None;
        }
        let params = serde_json::from_str::<Params>(params).ok()?;
        let preset = match (source, name, params) {
            ("tmdb", _, Params::Id { id }) => Preset::List(List::parse(name, &id)?),
            ("tmdb_chart", _, Params::Empty {}) => {
                let &(path, kind) = CHARTS.iter().find(|(p, _)| *p == name)?;
                Preset::Chart(path, kind)
            }
            ("tmdb_discover", "korean_dramas", Params::Empty {}) => Preset::Drama,
            ("tmdb_discover", "anime", Params::Empty {}) => Preset::Anime,
            ("tmdb_discover", "hidden_gems", Params::Empty {}) => Preset::Gems,
            ("tmdb_discover", _, params) => {
                let region = match params {
                    Params::Empty {} => "US".to_owned(),
                    Params::Region { region }
                        if region.len() == 2 && region.bytes().all(|b| b.is_ascii_alphabetic()) =>
                    {
                        region.to_ascii_uppercase()
                    }
                    _ => return None,
                };
                match name {
                    "new_digital_movies" => Preset::Digital(region),
                    "provider_netflix" => Preset::Service("8", region, None),
                    "provider_prime_video" => Preset::Service("9|119", region, None),
                    "provider_disney_plus" => Preset::Service("337", region, None),
                    "provider_hbo_max" => Preset::Service("1899|384", region, None),
                    "provider_apple_tv" => Preset::Service("350", region, None),
                    "provider_paramount_plus" => Preset::Service("531|2303", region, None),
                    _ => return None,
                }
            }
            _ => return None,
        };
        Some(Self(preset))
    }

    // These presets have separate movie and TV feeds. Include the
    // chosen feed in the cache key when only one can be requested.
    pub fn limit_service_to(&mut self, kind: Kind) {
        if let Preset::Service(_, _, feed) = &mut self.0 {
            *feed = Some(kind);
        }
    }

    pub fn kind(&self) -> Option<Kind> {
        match self.0 {
            Preset::Chart(_, kind) | Preset::Service(_, _, kind) => kind,
            Preset::List(List::User(_)) => None,
            Preset::List(List::Collection(_)) | Preset::Gems | Preset::Digital(_) => Some(Kind::Movie),
            Preset::Drama | Preset::Anime => Some(Kind::Tv),
        }
    }
}

pub struct Card {
    pub title: TitleFound,
    pub backdrop: Option<String>,
    pub popularity: Option<f64>,
    pub rating: Option<f64>,
}

fn card(entry: &Value, expected: Option<Kind>) -> Option<Card> {
    if !valid_id(entry["id"].as_u64()?)
        || entry.get("adult").is_some_and(|v| v != false)
        || entry.get("media_type").is_some_and(|v| !v.is_string())
    {
        return None;
    }
    let mut title = crate::listed_identity(entry, expected.map(Kind::catalog))?;
    if expected.is_some_and(|k| k.catalog() != title.kind) {
        return None;
    }
    title.overview = super::text(&entry["overview"]);
    title.poster = path(&entry["poster_path"]).map(str::to_owned);
    Some(Card {
        title,
        backdrop: path(&entry["backdrop_path"]).map(str::to_owned),
        popularity: entry["popularity"].as_f64().filter(|p| *p >= 0.),
        rating: score(&entry["vote_average"]),
    })
}

impl Extras {
    pub async fn row(&self, profile: Uuid, row: &Row, language: &str, refresh: bool) -> Result<Option<Arc<Vec<Card>>>> {
        let day = self.0.http.context().now_ms().div_euclid(86_400_000);
        let key = (profile, row.clone(), language.to_owned(), matches!(row.0, Preset::Digital(_)).then_some(day));
        self.0.cache.rows.read_with_refresh(self.now(), key, refresh, self.fetch_row(row, language, day)).await
    }

    async fn fetch_row(&self, row: &Row, language: &str, day: i64) -> Result<Option<Vec<Card>>> {
        let mut query = vec![("language", language)];
        let mut cards = Vec::new();
        let mut seen = HashSet::new();
        let mut append = |items: &Value, kind| -> Result<bool> {
            let entries = items.as_array().ok_or_else(malformed)?;
            for entry in entries.iter().take(MAX_ITEMS) {
                // The plugin treats untyped list entries as movies. Our
                // movie parser still requires a movie title, never a name.
                let expected = if matches!(row.0, Preset::List(List::User(_))) && entry.get("media_type").is_none() {
                    Some(Kind::Movie)
                } else {
                    kind
                };
                if let Some(card) = card(entry, expected)
                    && seen.insert((card.title.kind, card.title.id.clone()))
                {
                    cards.push(card);
                }
                if cards.len() == MAX_ITEMS {
                    break;
                }
            }
            Ok(cards.len() == MAX_ITEMS)
        };
        let (start, end);
        let mut sort = "popularity.desc";
        match &row.0 {
            Preset::List(list) => {
                let (segment, id, field, pages) = match list {
                    List::User(id) => ("list", *id, "items", 25),
                    List::Collection(id) => ("collection", *id, "parts", 1),
                };
                // The plugin reads at most 500 entries, 20 per page. Bound
                // pages independently, even for duplicates or bad entries.
                for page in 1..=pages {
                    let page_no = page.to_string();
                    let mut q = query.clone();
                    if page > 1 {
                        q.push(("page", &page_no));
                    }
                    let Some(v) = self.object(&[segment, &id.to_string()], &q, ("id", id)).await? else {
                        return Ok(None);
                    };
                    if v.get("page").is_some_and(|n| number(n) != Some(page)) {
                        return Err(malformed());
                    }
                    if append(&v[field], row.kind())?
                        || v[field].as_array().is_some_and(Vec::is_empty)
                        || page >= number(&v["total_pages"]).unwrap_or(1)
                    {
                        break;
                    }
                }
                return Ok(Some(cards));
            }
            Preset::Chart(chart, kind) => {
                let parts: Vec<_> = chart.split('/').collect();
                let Some(v) = self.checked(&parts, &query).await? else { return Ok(None) };
                append(&v["results"], *kind)?;
                return Ok(Some(cards));
            }
            Preset::Drama => query.extend([("with_original_language", "ko"), ("with_genres", "18")]),
            Preset::Anime => query.extend([("with_original_language", "ja"), ("with_genres", "16")]),
            Preset::Digital(region) => {
                start = context::time::date(day - 60);
                end = context::time::date(day);
                query.extend([
                    ("with_release_type", "4"),
                    ("region", region.as_str()),
                    ("release_date.gte", &start),
                    ("release_date.lte", &end),
                ]);
            }
            Preset::Gems => {
                sort = "vote_average.desc";
                query.extend([
                    ("vote_average.gte", "7.5"),
                    ("vote_count.gte", "300"),
                    ("vote_count.lte", "2000"),
                    ("without_genres", "99,10770"),
                ]);
            }
            Preset::Service(ids, region, _) => query.extend([
                ("with_watch_providers", *ids),
                ("watch_region", region.as_str()),
                ("with_watch_monetization_types", "flatrate"),
            ]),
        }
        query.extend([("sort_by", sort), ("include_adult", "false")]);
        for kind in [Kind::Movie, Kind::Tv] {
            if row.kind().is_some_and(|k| k != kind) {
                continue;
            }
            let Some(v) = self.checked(&["discover", kind.path()], &query).await? else { return Ok(None) };
            if append(&v["results"], Some(kind))? {
                break;
            }
        }
        if row.kind().is_none() {
            cards.sort_by(|a, b| b.popularity.unwrap_or_default().total_cmp(&a.popularity.unwrap_or_default()));
        }
        Ok(Some(cards))
    }
}
