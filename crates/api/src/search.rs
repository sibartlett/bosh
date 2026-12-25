//! Search ([catalog.md](../../../specs/catalog.md#search)): what a query
//! finds, grouped by kind. So far, titles (works by their titles, sort and
//! original titles and aliases) and people, by the start of any word of
//! their names. Live TV joins them.

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::{QUERY_AT_MOST, RESULTS, RESULTS_AT_MOST};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::artwork::PictureInfo;
use crate::error::{ApiError, ErrorCode};
use crate::people::PhotoInfo;

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct SearchQuery {
    /// What to find, up to 200 characters: words in any order, each the
    /// start of a word of a name; a year at the end keeps titles of that
    /// year or one either side.
    q: String,
    /// How many of each kind, 1 to 200; 40 if not sent.
    limit: Option<u32>,
}

/// What a search found, grouped by kind, best first in each. More kinds
/// may come (Live TV).
#[derive(Serialize, ToSchema)]
pub(crate) struct SearchResults {
    titles: Vec<TitleFound>,
    /// People credited in the works the profile may see, whose names have
    /// a word starting with each word searched for; those in the most
    /// works first.
    people: Vec<PersonFound>,
    /// Box sets the profile sees a film of, by name (catalog.md#box-sets).
    box_sets: Vec<crate::box_sets::BoxSetCard>,
}

/// A person a search found.
#[derive(Serialize, ToSchema)]
pub(crate) struct PersonFound {
    id: Uuid,
    name: String,
    /// How many of the works the profile may see they're credited in.
    works: i64,
    /// The role they have in the most of them: `cast`, `director`,
    /// `writer`, `producer` or `composer`.
    role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    photo: Option<PhotoInfo>,
}

/// A work a search found.
#[derive(Serialize, ToSchema)]
pub(crate) struct TitleFound {
    id: Uuid,
    /// `movie`, `show` or `episode` so far; the other kinds of work as
    /// they come.
    kind: String,
    /// An episode's show, and its season and number there.
    #[serde(skip_serializing_if = "Option::is_none")]
    show: Option<EpisodeShow>,
    title: String,
    /// The titles of the others in an episode's row, for two episodes in one
    /// file: found by one of those, it's this that's listed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    also_titles: Vec<String>,
    /// Its title in its own language, once matched.
    #[serde(skip_serializing_if = "Option::is_none")]
    original_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<i64>,
    /// Whether a copy of it plays now.
    available: bool,
    /// Whether the profile has watched it.
    watched: bool,
    /// Whether My List can hold it: a work at the top of its tree, not an
    /// extra (catalog.md#peoples-data).
    listable: bool,
    /// Its poster, once fetched.
    #[serde(skip_serializing_if = "Option::is_none")]
    poster: Option<PictureInfo>,
}

/// The show an episode found is in, and where.
#[derive(Serialize, ToSchema)]
pub(crate) struct EpisodeShow {
    id: Uuid,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    season: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    number: Option<i64>,
    /// The numbers of the others in its row, for two episodes in one file
    /// ("S1 E1–2").
    #[serde(skip_serializing_if = "Vec::is_empty")]
    also_numbers: Vec<i64>,
}

impl From<catalog::EpisodePlace> for EpisodeShow {
    fn from(place: catalog::EpisodePlace) -> Self {
        Self {
            id: place.show,
            title: place.show_title,
            season: place.season,
            number: place.number,
            also_numbers: place.also.iter().map(|also| also.number).collect(),
        }
    }
}

/// Finds works by their names, through slips: a word with a letter or two
/// wrong, words written together or apart, a name alike enough. Grouped
/// by kind, each kind best first: a name that is the whole query, then
/// names that begin with it, then a word of the name onwards, then the
/// rest; what slips find comes after what the query finds as typed.
#[utoipa::path(
    get,
    path = "/search",
    operation_id = "search",
    tag = "libraries",
    params(SearchQuery),
    responses(
        (status = 200, description = "What it found", body = SearchResults),
        (status = 400, description = "`q` is missing or too long, or `limit` isn't 1 to 200", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn search(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<SearchQuery>, QueryRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let bad = || ApiError::new(ErrorCode::BadRequest, "search.badQuery").into_response();
    let Ok(Query(query)) = query else {
        return bad();
    };
    let limit = query.limit.unwrap_or(RESULTS);
    if !(1..=RESULTS_AT_MOST).contains(&limit) || query.q.chars().count() > QUERY_AT_MOST {
        return bad();
    }
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    let found = match state.search.works(&query.q, viewer.profile, &effective.access, limit).await {
        Ok(found) => found,
        Err(err) => return internal(&err),
    };
    let ids: Vec<Uuid> = found.iter().map(|w| w.id).collect();
    let mut posters = match state.catalog.chosen_pictures(&ids, "poster").await {
        Ok(posters) => posters,
        Err(err) => return internal(&err),
    };
    let episodes: Vec<Uuid> = found.iter().filter(|w| w.kind == "episode").map(|w| w.id).collect();
    let mut places = if episodes.is_empty() {
        std::collections::HashMap::new()
    } else {
        match state.catalog.episode_places(&effective.access, &episodes).await {
            Ok(places) => places,
            Err(err) => return internal(&err),
        }
    };
    let mut stills = match state.catalog.chosen_pictures(&episodes, "thumb").await {
        Ok(stills) => stills,
        Err(err) => return internal(&err),
    };
    let ids: Vec<Uuid> = found.iter().map(|w| w.id).collect();
    let listable = match state.catalog.listable(&ids).await {
        Ok(listable) => listable,
        Err(err) => return internal(&err),
    };
    let titles = found
        .into_iter()
        .map(|w| {
            let place = places.remove(&w.id);
            TitleFound {
                // An episode's picture is its still.
                poster: posters.remove(&w.id).or_else(|| stills.remove(&w.id)).map(|p| PictureInfo::new(w.id, p)),
                also_titles: place.iter().flat_map(|p| &p.also).map(|also| also.title.clone()).collect(),
                show: place.map(EpisodeShow::from),
                id: w.id,
                kind: w.kind,
                title: w.title,
                original_title: w.original_title,
                year: w.year,
                available: w.available,
                watched: w.watched,
                listable: listable.contains(&w.id),
            }
        })
        .collect();
    let people = match state.catalog.find_people(&effective.access, &query.q, limit).await {
        Ok(people) => people
            .into_iter()
            .map(|p| PersonFound {
                photo: p.photo.map(|photo| PhotoInfo::new(p.id, photo.hash)),
                id: p.id,
                name: p.name,
                works: p.works,
                role: p.role,
            })
            .collect(),
        Err(err) => return internal(&err),
    };
    let box_sets = match state
        .catalog
        .find_box_sets(&effective.access, &query.q, usize::try_from(limit).unwrap_or(usize::MAX))
        .await
    {
        Ok(found) => found.iter().map(|v| crate::box_sets::card(v, false)).collect(),
        Err(err) => return internal(&err),
    };
    Json(SearchResults { titles, people, box_sets }).into_response()
}

fn internal(err: &catalog::CatalogError) -> Response {
    internal_error!("search.failed", "the catalog can't be searched: {err}")
}
