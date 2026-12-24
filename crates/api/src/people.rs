//! People (catalog.md#people, web.md#a-works-page): a person with their
//! works the profile may see and their part in each, their photo, and the
//! credits a work's page shows.
//!
//! A person's biography and dates are fetched from the provider the first
//! time their page is opened, waiting a few seconds at most; without them
//! the page shows what's known. For a profile shown titles that aren't
//! here, their other credits come in the same call, and again when the
//! page is opened a week after (automation.md#titles-that-arent-here).

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::{CatalogError, Credit};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::artwork::{PictureQuery, serve_blob};
use crate::error::{ApiError, ErrorCode};
use crate::libraries::{WorkInfo, cards};

/// A person's photo, as a listing gives it.
#[derive(Serialize, ToSchema)]
pub(crate) struct PhotoInfo {
    /// Where to fetch it.
    address: String,
    /// Its SHA-256: a changed photo has a new one.
    hash: String,
}

impl PhotoInfo {
    pub(crate) fn new(person: Uuid, hash: String) -> Self {
        Self { address: format!("/api/v1/people/{person}/photo?v={hash}"), hash }
    }
}

/// A person's part in a work.
#[derive(Serialize, ToSchema)]
pub(crate) struct CreditInfo {
    /// The person's id: their page.
    person: Uuid,
    name: String,
    /// `cast`, `guest` (an episode's guest star), `director`, `writer`,
    /// `creator` (a show's), `producer` or `composer`; a list that grows.
    role: String,
    /// Whom they play, for cast and guest stars.
    #[serde(skip_serializing_if = "Option::is_none")]
    character: Option<String>,
    /// Their photo, once fetched.
    #[serde(skip_serializing_if = "Option::is_none")]
    photo: Option<PhotoInfo>,
}

impl From<Credit> for CreditInfo {
    fn from(credit: Credit) -> Self {
        Self {
            photo: credit.photo.map(|p| PhotoInfo::new(credit.person, p.hash)),
            person: credit.person,
            name: credit.name,
            role: credit.role,
            character: Some(credit.character).filter(|c| !c.is_empty()),
        }
    }
}

/// A person, as their page shows them.
#[derive(Serialize, ToSchema)]
pub(crate) struct PersonDetail {
    id: Uuid,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    biography: Option<String>,
    /// `YYYY-MM-DD`.
    #[serde(skip_serializing_if = "Option::is_none")]
    born: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    died: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    birthplace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    photo: Option<PhotoInfo>,
    /// Their works the profile may see, newest first, each with their part.
    works: Vec<PersonWorkInfo>,
    /// Their other work, titles that aren't here, newest first, each with
    /// their part, for a profile shown them
    /// (automation.md#titles-that-arent-here).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    not_here: Vec<PersonTitleInfo>,
}

/// A title that isn't here a person is credited in, and their part in it.
#[derive(Serialize, ToSchema)]
pub(crate) struct PersonTitleInfo {
    title: crate::not_here::NotHereCard,
    /// Their roles in it, cast first.
    roles: Vec<RoleInfo>,
}

/// One of a person's works, and their part in it.
#[derive(Serialize, ToSchema)]
pub(crate) struct PersonWorkInfo {
    work: WorkInfo,
    /// Their roles in it, cast first.
    roles: Vec<RoleInfo>,
}

/// A role a person had in a work.
#[derive(Serialize, ToSchema)]
pub(crate) struct RoleInfo {
    /// `cast`, `guest` (an episode's guest star), `director`, `writer`,
    /// `creator` (a show's), `producer` or `composer`; a list that grows.
    role: String,
    /// Whom they play, for cast and guest stars.
    #[serde(skip_serializing_if = "Option::is_none")]
    character: Option<String>,
}

/// A person, with their works the profile may see.
#[utoipa::path(
    get,
    path = "/people/{id}",
    operation_id = "get_person",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The person's id")),
    responses(
        (status = 200, description = "The person", body = PersonDetail),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such person", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let failed = |err: CatalogError| {
        tracing::error!("the catalog can't be read: {err}");
        ApiError::new(ErrorCode::Internal, "errors.catalogUnreadable").into_response()
    };
    // Someone with nothing the profile can see isn't there for it
    // (catalog.md#people), and isn't asked of the provider.
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    let mut person = match detail(&state, viewer.profile, &effective.access, id).await {
        Ok(Some(person)) if !person.works.is_empty() => person,
        Ok(_) => return ApiError::not_found().into_response(),
        Err(err) => return failed(err),
    };
    let not_here = crate::not_here::shown_beside(&state, &viewer, &effective.access).await;
    // What the provider says of them, the first time, with their other
    // credits for a profile shown them: the page shows what's known
    // without it.
    match metadata::people::fetch_person(&state.catalog, &state.connections, id, not_here).await {
        Ok(true) => match state.catalog.person(id).await {
            Ok(Some(known)) => {
                person.name = known.name;
                person.biography = known.biography;
                person.born = known.born;
                person.died = known.died;
                person.birthplace = known.birthplace;
                person.photo = known.photo.map(|p| PhotoInfo::new(id, p.hash));
            }
            Ok(None) => return ApiError::not_found().into_response(),
            Err(err) => return failed(err),
        },
        Ok(false) => {}
        Err(err) => tracing::info!(person = %id, "a person's facts can't be fetched now: {err}"),
    }
    if not_here {
        match state.catalog.person_titles(id).await {
            Ok(titles) => {
                person.not_here = titles
                    .into_iter()
                    .map(|t| PersonTitleInfo { title: crate::not_here::card(t.title), roles: roles(t.roles) })
                    .collect();
            }
            Err(err) => return failed(err),
        }
    }
    Json(person).into_response()
}

/// A person's parts in a title, as (role, character).
fn roles(parts: Vec<(String, String)>) -> Vec<RoleInfo> {
    parts
        .into_iter()
        .map(|(role, character)| RoleInfo { role, character: Some(character).filter(|c| !c.is_empty()) })
        .collect()
}

async fn detail(
    state: &AppState,
    profile: Uuid,
    access: &catalog::Access,
    id: Uuid,
) -> Result<Option<PersonDetail>, CatalogError> {
    let Some(person) = state.catalog.person(id).await? else {
        return Ok(None);
    };
    let works = state.catalog.person_works(access, id).await?;
    let ids: Vec<Uuid> = works.iter().map(|w| w.work).collect();
    let mut summaries = state.catalog.work_summaries(access, &ids).await?;
    let ordered: Vec<catalog::WorkSummary> = ids.iter().filter_map(|id| summaries.remove(id)).collect();
    let mut cards: std::collections::HashMap<Uuid, WorkInfo> =
        cards(state, profile, access, ordered, false).await?.into_iter().map(|c| (c.id, c)).collect();
    let works = works
        .into_iter()
        .filter_map(|w| {
            let work = cards.remove(&w.work)?;
            Some(PersonWorkInfo { work, roles: roles(w.roles) })
        })
        .collect();
    Ok(Some(PersonDetail {
        id: person.id,
        name: person.name,
        biography: person.biography,
        born: person.born,
        died: person.died,
        birthplace: person.birthplace,
        photo: person.photo.map(|p| PhotoInfo::new(person.id, p.hash)),
        works,
        not_here: Vec::new(),
    }))
}

/// A person's photo, as it was fetched (a JPEG, PNG, WebP or GIF), or
/// made smaller as `width` asks.
#[utoipa::path(
    get,
    path = "/people/{id}/photo",
    operation_id = "get_person_photo",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The person's id"), PictureQuery),
    responses(
        (status = 200, description = "The photo", content_type = "image/*", body = crate::artwork::PictureBytes),
        (status = 304, description = "The photo is the one the client has"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such person, or no photo of them yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn photo(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<PictureQuery>, QueryRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    // Someone in nothing the profile sees isn't there for it.
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    match state.catalog.people_counts(&effective.access, &[id]).await {
        Ok(counts) if counts.get(&id).is_some_and(|n| *n > 0) => {}
        Ok(_) => return ApiError::not_found().into_response(),
        Err(err) => {
            tracing::error!(person = %id, "can't read a person's works: {err}");
            return ApiError::new(ErrorCode::Internal, "errors.internal").into_response();
        }
    }
    let picture = match state.catalog.person_photo(id).await {
        Ok(Some(picture)) => picture,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => {
            tracing::error!(person = %id, "can't read a person's photo: {err}");
            return ApiError::new(ErrorCode::Internal, "errors.internal").into_response();
        }
    };
    serve_blob(&state, &headers, &picture.hash, &PictureQuery::of(query)).await
}
