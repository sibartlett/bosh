//! Rebuild every row and encoded preference from known parts. In particular,
//! a dynamic row can carry its entire definition in a map key.

use super::{BAD, Layer, StatusCode, Value, fields, strict};
use serde_json::json;
use std::collections::HashSet;

const ROWS: &[&str] = &[
    "mediabar",
    "latestmedia",
    "recentlyreleased",
    "smalllibrarytiles",
    "librarybuttons",
    "resume",
    "resumeaudio",
    "resumebook",
    "activerecordings",
    "nextup",
    "playlists",
    "audioartists",
    "audioalbums",
    "audioplaylists",
    "favoritemovies",
    "favoriteseries",
    "favoriteepisodes",
    "favoritepeople",
    "favoriteartists",
    "favoritemusicvideos",
    "favoritealbums",
    "favoritesongs",
    "collections",
    "genres",
    "studios",
    "livetv",
    "onnow",
    "seerr_shortcuts",
    "seerr_recent_requests",
    "seerr_watchlist",
    "seerr_recently_added",
    "seerr_popular_movies",
    "seerr_upcoming_movies",
    "seerr_popular_series",
    "seerr_upcoming_series",
    "seerr_trending",
    "seerr_movie_genres",
    "seerr_studios",
    "seerr_series_genres",
    "seerr_networks",
    "imdb_top_250_movies",
    "imdb_top_250_tv_shows",
    "imdb_most_popular_movies",
    "imdb_most_popular_tv_shows",
    "imdb_lowest_rated_movies",
    "tmdb_popular_movies",
    "tmdb_top_rated_movies",
    "tmdb_now_playing_movies",
    "tmdb_upcoming_movies",
    "tmdb_popular_tv",
    "tmdb_top_rated_tv",
    "tmdb_airing_today_tv",
    "tmdb_on_the_air_tv",
    "tmdb_trending_movie_daily",
    "tmdb_trending_movie_weekly",
    "tmdb_trending_tv_daily",
    "tmdb_trending_tv_weekly",
    "tmdb_trending_all_weekly",
    "mdblist_watching_now",
    "mdblist_most_watched_week_movies",
    "mdblist_most_watched_week_shows",
    "mdblist_most_watched_year_movies",
    "mdblist_most_watched_year_shows",
    "mdblist_anticipated_movies",
    "mdblist_anticipated_shows",
    "mdblist_streaming_charts_movies",
    "mdblist_streaming_charts_shows",
    "justwatch_top_movies",
    "justwatch_top_shows",
    "tmdb_trending_all_daily",
    "tmdb_korean_dramas",
    "tmdb_anime",
    "tmdb_new_digital_movies",
    "tmdb_hidden_gems",
    "tmdb_netflix",
    "tmdb_prime_video",
    "tmdb_disney_plus",
    "tmdb_hbo_max",
    "tmdb_apple_tv",
    "tmdb_paramount_plus",
    "radarr_calendar",
    "sonarr_calendar",
    "sinceyouwatched1",
    "sinceyouwatched2",
    "sinceyouwatched3",
    "sinceyouwatched4",
    "sinceyouwatched5",
    "rewatch",
    "seasonal",
];
const SEERR: &[&str] = &[
    "shortcuts",
    "recent_requests",
    "watchlist",
    "recently_added",
    "trending",
    "popular_movies",
    "movie_genres",
    "upcoming_movies",
    "studios",
    "popular_series",
    "series_genres",
    "upcoming_series",
    "networks",
];
const IMAGES: &[&str] = &["poster", "thumb", "banner"];

type Projected = Result<Option<Value>, StatusCode>;

pub(super) fn seerr(v: &Value) -> Projected {
    let Some(order) = v.as_object().ok_or(BAD)?.get("rowOrder") else { return Ok(None) };
    Ok(Some(json!({"rowOrder":fields::list(order,13,SEERR)?})))
}

pub(super) fn sections(v: &Value) -> Projected {
    let items = fields::array(v, 128)?;
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    for item in items {
        let row = item.as_object().ok_or(BAD)?;
        if let Some(kind) = row.get("kind")
            && kind.as_str().ok_or(BAD)? != "builtin"
        {
            continue;
        }
        let name = item["type"].as_str().ok_or(BAD)?;
        if !ROWS.contains(&name) {
            continue;
        }
        if !seen.insert(name) {
            return Err(BAD);
        }
        let enabled = item["enabled"].as_bool().ok_or(BAD)?;
        let order = item["order"].as_u64().filter(|n| *n <= 1023).ok_or(BAD)?;
        rows.push((order, name, enabled));
    }
    if rows.is_empty() && !items.is_empty() {
        return Ok(None);
    }
    rows.sort_by_key(|r| r.0);
    Ok(Some(Value::from_iter(
        rows.into_iter()
            .enumerate()
            .map(|(order, (_, name, enabled))| json!({"type":name,"enabled":enabled,"order":order})),
    )))
}

pub(super) fn order(v: &Value) -> Projected {
    names(v, |name| ROWS.contains(&name))
}

pub(super) fn charts(v: &Value) -> Projected {
    names(v, |name| {
        ROWS.contains(&name) && ["imdb_", "tmdb_", "mdblist_", "justwatch_"].iter().any(|p| name.starts_with(p))
    })
}

// Custom rows can also appear in the legacy order as repeated "none" entries.
// Never turn a list of discarded entries into a request to clear a list.
fn names(v: &Value, keep: impl Fn(&str) -> bool) -> Projected {
    let items = fields::array(v, 128)?;
    let mut names = Vec::new();
    for item in items {
        let name = item.as_str().ok_or(BAD)?;
        if keep(name) {
            if names.contains(&name) {
                return Err(BAD);
            }
            names.push(name);
        }
    }
    Ok((!names.is_empty() || items.is_empty()).then(|| Value::from(names)))
}

pub(super) fn reconcile(layer: &mut Layer, source: &Layer) {
    if let Some(rows) = layer.get("homeSections").and_then(Value::as_array) {
        if rows.is_empty() && source.get("homeRowOrder").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
            // Core falls back to a supplied order. If all its rows were
            // discarded, neither representation should clear the layout.
            layer.remove("homeSections");
        } else {
            let order = Value::from_iter(rows.iter().filter(|r| r["enabled"] == true).map(|r| r["type"].clone()));
            layer.insert("homeRowOrder".into(), order);
        }
    } else if source.contains_key("homeSections")
        && layer.get("homeRowOrder").is_some_and(|v| v.as_array().is_some_and(Vec::is_empty))
    {
        // A client with only disabled dynamic rows exports an empty legacy order.
        layer.remove("homeRowOrder");
    }
    if let Some(mode) = layer.get("mediaBarMode") {
        layer.insert("mediaBarEnabled".into(), Value::Bool(mode != "off"));
    } else if let Some(enabled) = layer.get("mediaBarEnabled") {
        layer.insert("mediaBarMode".into(), Value::from(if enabled == true { "moonfin" } else { "off" }));
    }
}

pub(super) fn styles(v: &Value) -> Result<Value, StatusCode> {
    let text = v.as_str().filter(|s| s.len() <= 16 * 1024).ok_or(BAD)?;
    let parsed = strict::parse(text.as_bytes())?;
    let entries = parsed.as_object().filter(|o| o.len() <= 129 && o.contains_key("all")).ok_or(BAD)?;
    let mut out = Layer::new();
    for (key, entry) in entries {
        let all = key == "all";
        if !all && !key.strip_prefix("builtin:").is_some_and(|name| ROWS.contains(&name)) {
            continue;
        }
        let kind = entry["type"].as_str().ok_or(BAD)?;
        if !matches!(kind, "carousel" | "modern" | "classic") && (all || !kind.is_empty()) {
            return Err(BAD);
        }
        let mut row = json!({"type":kind});
        if let Some(details) = entry.get("details") {
            row["details"] = Value::Bool(details.as_bool().ok_or(BAD)?);
        }
        if let Some(image) = entry.get("imageType") {
            row["imageType"] = fields::choice(image, IMAGES)?;
        }
        out.insert(key.clone(), row);
    }
    Ok(Value::String(Value::Object(out).to_string()))
}

pub(super) fn kinds(v: &Value) -> Result<Value, StatusCode> {
    csv(v, 4, |kind| matches!(kind, "newSeries" | "newSeason" | "newEpisodes" | "newMovie").then_some(kind))
}

pub(super) fn actions(v: &Value) -> Result<Value, StatusCode> {
    csv(v, 16, |pair| {
        let (segment, action) = pair.split_once(':')?;
        (matches!(segment, "intro" | "outro" | "preview" | "recap" | "commercial")
            && matches!(action, "doNothing" | "nothing" | "skip" | "askToSkip"))
        .then_some(segment)
    })
}

pub(super) fn images(v: &Value) -> Result<Value, StatusCode> {
    csv(v, 128, |pair| {
        let (row, image) = pair.split_once(':')?;
        (row != "resume" && ROWS.contains(&row) && IMAGES.contains(&image)).then_some(row)
    })
}

fn csv(v: &Value, max: usize, key: impl Fn(&str) -> Option<&str>) -> Result<Value, StatusCode> {
    let text = v.as_str().ok_or(BAD)?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    if !text.is_empty() {
        for item in text.split(',') {
            if out.len() == max || !seen.insert(key(item).ok_or(BAD)?) {
                return Err(BAD);
            }
            out.push(item);
        }
    }
    Ok(Value::String(out.join(",")))
}
