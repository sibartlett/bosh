//! Box sets ([api.md](../../../specs/api.md#box-sets),
//! [catalog.md](../../../specs/catalog.md#box-sets)): TMDB's film series,
//! listed in a movie library, on their own page, and on a film's page.
//! Every answer is the profile's view: films it may not see are left out,
//! and a box set with none answers `404`, as a work it can't see does. The
//! films the server doesn't have are given only to a profile that sees the
//! whole server, and a hidden box set only to administrators.

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use catalog::{Access, BoxSetArt, BoxSetPart, BoxSetView, CatalogError};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::artwork::{PictureInfo, PictureQuery, serve_blob};
use crate::error::{ApiError, ErrorCode};
use crate::libraries::{WorkInfo, cards};
use crate::paging;
use crate::pictures::cover_info;
use crate::{AppState, Viewer};

/// A box set, as a listing gives it.
#[derive(Serialize, ToSchema)]
pub(crate) struct BoxSetCard {
    id: Uuid,
    /// TMDB's, as given ("The Hunger Games Collection").
    name: String,
    /// Its cover: the poster chosen, else the set's own from TMDB, else
    /// one composed from its films' posters the profile may see.
    #[serde(skip_serializing_if = "Option::is_none")]
    poster: Option<PictureInfo>,
    /// How many of its films the profile may see, in any library it sees.
    have: i64,
    /// How many films it has in all, TMDB's count: only for a profile that
    /// sees the whole server.
    #[serde(skip_serializing_if = "Option::is_none")]
    of: Option<i64>,
    /// Whether it's hidden: for administrators only, who alone see one.
    #[serde(skip_serializing_if = "Option::is_none")]
    hidden: Option<bool>,
}

/// A page of a library's box sets.
#[derive(Serialize, ToSchema)]
pub(crate) struct BoxSetList {
    /// Those with two of their films in the library that the profile may
    /// see, by name without "The".
    items: Vec<BoxSetCard>,
    /// Passed as `after`, the next page; none at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
    /// Every one listed.
    total: i64,
}

/// A page of a library's box sets.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct BoxSetsQuery {
    /// 1 to 200; 50 unless asked.
    limit: Option<i64>,
    /// A page's `next`: the page after it.
    after: Option<String>,
}

/// The years a box set's films span.
#[derive(Serialize, ToSchema)]
pub(crate) struct YearSpan {
    from: i32,
    to: i32,
}

/// A film TMDB lists in a box set that the server doesn't have.
#[derive(Serialize, ToSchema)]
pub(crate) struct MissingPart {
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<i32>,
}

/// One of a box set's films: one here (`work`), or one the server doesn't
/// have (`missing`), given only to a profile that sees the whole server.
#[derive(Serialize, ToSchema)]
pub(crate) struct BoxSetPartInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    work: Option<WorkInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    missing: Option<MissingPart>,
    /// The film whose page asked: on `/works/{id}/box-set` only.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    current: bool,
}

/// A box set, whole.
#[derive(Serialize, ToSchema)]
pub(crate) struct BoxSetPage {
    #[serde(flatten)]
    card: BoxSetCard,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    /// Its backdrop: the one chosen, else the set's own from TMDB, else its
    /// first film's the profile may see; none when None was chosen.
    #[serde(skip_serializing_if = "Option::is_none")]
    backdrop: Option<PictureInfo>,
    /// The years its films given here span.
    #[serde(skip_serializing_if = "Option::is_none")]
    years: Option<YearSpan>,
    /// The running time of its films here the profile may see, in minutes.
    #[serde(skip_serializing_if = "Option::is_none")]
    runtime_minutes: Option<i64>,
    /// Its films in release order.
    parts: Vec<BoxSetPartInfo>,
    /// Where its page leads back to: the library of its first film here
    /// that the profile sees.
    #[serde(skip_serializing_if = "Option::is_none")]
    library: Option<crate::works::WorkLibrary>,
}

/// A change to a box set.
#[derive(Deserialize, ToSchema)]
pub(crate) struct BoxSetChange {
    /// Its poster: TMDB's, the automatic cover, one of its films', or a
    /// picture added.
    #[serde(default)]
    poster: Option<crate::pictures::ArtworkPick>,
    /// Its backdrop: TMDB's, its first film's (automatic), none, or a
    /// picture added.
    #[serde(default)]
    backdrop: Option<crate::pictures::ArtworkPick>,
    /// Whether it's hidden from everyone but administrators.
    hidden: Option<bool>,
    /// Anything else, refused: its name, summary, films and order are
    /// TMDB's.
    #[serde(flatten)]
    #[schema(ignore)]
    other: serde_json::Map<String, serde_json::Value>,
}

/// A box set's poster or backdrop to choose from, and what's chosen.
#[derive(Serialize, ToSchema)]
pub(crate) struct BoxSetArtworkSide {
    /// `tmdb`, `automatic`, `none` (a backdrop's), `work` or `own`.
    chosen: String,
    /// The film whose poster is chosen.
    #[serde(skip_serializing_if = "Option::is_none")]
    work: Option<Uuid>,
    /// The set's own from TMDB, fetched as it's first asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    tmdb: Option<PictureInfo>,
    /// What Automatic shows: the cover composed from its films' posters,
    /// or its first film's backdrop.
    #[serde(skip_serializing_if = "Option::is_none")]
    automatic: Option<PictureInfo>,
    /// The picture of its own chosen, uploaded or fetched from a link.
    #[serde(skip_serializing_if = "Option::is_none")]
    own: Option<PictureInfo>,
    /// Its films' posters, in release order (none for the backdrop).
    works: Vec<crate::collections::ArtworkWork>,
}

/// A box set's artwork: its poster's and its backdrop's choices.
#[derive(Serialize, ToSchema)]
pub(crate) struct BoxSetArtwork {
    poster: BoxSetArtworkSide,
    backdrop: BoxSetArtworkSide,
}

async fn signed_in(state: &AppState, headers: &HeaderMap) -> Result<(Viewer, Access), Box<Response>> {
    let Some(viewer) = state.auth.viewer(headers).await else {
        return Err(Box::new(ApiError::unauthorized().into_response()));
    };
    let effective = crate::profile_limits::effective(state, &viewer).await?;
    Ok((viewer, effective.access))
}

fn internal(err: &CatalogError) -> Response {
    tracing::error!("box sets can't be read or written: {err}");
    ApiError::new(ErrorCode::Internal, "boxSets.unreadable").into_response()
}

pub(crate) fn card(view: &BoxSetView, admin: bool) -> BoxSetCard {
    BoxSetCard {
        id: view.set.id,
        name: view.set.name.clone(),
        poster: view
            .cover
            .clone()
            .map(|cover| cover_info(&format!("/api/v1/box-sets/{}", view.set.id), "poster", cover)),
        have: i64::try_from(view.have).unwrap_or(i64::MAX),
        of: view.of.map(|n| i64::try_from(n).unwrap_or(i64::MAX)),
        hidden: admin.then_some(view.set.hidden),
    }
}

/// `view` whole, for `profile`, with `current` marked.
async fn page(
    state: &AppState,
    viewer: &Viewer,
    access: &Access,
    view: BoxSetView,
    current: Option<Uuid>,
) -> Result<BoxSetPage, CatalogError> {
    let works: Vec<Uuid> =
        view.parts.iter().filter_map(|p| if let BoxSetPart::Here(w) = p { Some(*w) } else { None }).collect();
    let mut summaries = state.catalog.work_summaries(access, &works).await?;
    let ordered: Vec<catalog::WorkSummary> = works.iter().filter_map(|w| summaries.remove(w)).collect();
    let mut cards = cards(state, viewer.profile, access, ordered, false).await?;
    let runtimes = state.catalog.runtimes(&works).await?;
    let durations = state.catalog.durations(&works).await?;
    let minutes: i64 =
        works.iter().filter_map(|w| durations.get(w).or_else(|| runtimes.get(w)).copied()).sum::<i64>() / 60_000;
    let backdrop =
        view.backdrop.clone().map(|b| cover_info(&format!("/api/v1/box-sets/{}", view.set.id), "backdrop", b));
    let library = match works.first() {
        Some(first) => state.catalog.libraries_of(access, *first).await?.into_iter().next().map(Into::into),
        None => None,
    };
    let mut parts = Vec::with_capacity(view.parts.len());
    for part in &view.parts {
        match part {
            BoxSetPart::Here(work) => {
                // A film merged away meanwhile is left out.
                let Some(at) = cards.iter().position(|c| c.id == *work) else { continue };
                let card = cards.remove(at);
                parts.push(BoxSetPartInfo { current: current == Some(card.id), work: Some(card), missing: None });
            }
            BoxSetPart::Missing { title, year } => parts.push(BoxSetPartInfo {
                work: None,
                missing: Some(MissingPart { title: title.clone(), year: *year }),
                current: false,
            }),
        }
    }
    Ok(BoxSetPage {
        card: card(&view, viewer.admin),
        summary: view.set.summary.clone(),
        backdrop,
        years: view.years.map(|(from, to)| YearSpan { from, to }),
        runtime_minutes: (minutes > 0).then_some(minutes),
        parts,
        library,
    })
}

/// A movie library's box sets, as the signed-in profile sees them, a page
/// at a time: those with two of their films there that it may see.
/// Administrators see hidden ones too, marked.
#[utoipa::path(
    get,
    path = "/libraries/{id}/box-sets",
    operation_id = "list_box_sets",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The library's id"), BoxSetsQuery),
    responses(
        (status = 200, description = "A page of its box sets", body = BoxSetList),
        (status = 400, description = "`limit` or `after` can't be used", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such library, or the profile doesn't see it", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<BoxSetsQuery>, QueryRejection>,
) -> Response {
    let (viewer, access) = match signed_in(&state, &headers).await {
        Ok(signed_in) => signed_in,
        Err(response) => return *response,
    };
    let Ok(Path(library)) = id else {
        return ApiError::not_found().into_response();
    };
    let Ok(Query(query)) = query else { return paging::bad_query() };
    let limit = match paging::limit(query.limit) {
        Ok(limit) => usize::try_from(limit).unwrap_or(usize::MAX),
        Err(response) => return *response,
    };
    // Where the page before ended: its last set's sort name, and its id.
    let after = match paging::after::<String>(query.after.as_deref()) {
        Ok(after) => after,
        Err(response) => return *response,
    };
    match state.catalog.library(library).await {
        Ok(Some(_)) if access.sees_library(library) => {}
        Ok(_) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    }
    let page = state
        .catalog
        .library_box_sets_after(
            &access,
            library,
            viewer.admin,
            after.as_ref().map(|(id, name)| (name.as_str(), *id)),
            limit,
        )
        .await;
    match page {
        Ok(page) => Json(BoxSetList {
            items: page.items.iter().map(|v| card(v, viewer.admin)).collect(),
            next: page.next.map(|(name, id)| paging::write_keys(id, &name)),
            total: page.total,
        })
        .into_response(),
        Err(err) => internal(&err),
    }
}

/// One box set, as the signed-in profile sees it: its films it may see in
/// release order and, for a profile that sees the whole server, those the
/// server doesn't have. `404` when it sees none of its films, or it's
/// hidden and the profile isn't an administrator.
#[utoipa::path(
    get,
    path = "/box-sets/{id}",
    operation_id = "get_box_set",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The box set's id")),
    responses(
        (status = 200, description = "The box set", body = BoxSetPage),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such box set for the profile", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let (viewer, access) = match signed_in(&state, &headers).await {
        Ok(signed_in) => signed_in,
        Err(response) => return *response,
    };
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let view = match state.catalog.box_set(&access, id, viewer.admin).await {
        Ok(Some(view)) => view,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    match page(&state, &viewer, &access, view, None).await {
        Ok(page) => Json(page).into_response(),
        Err(err) => internal(&err),
    }
}

/// The box set a movie is in, its films trimmed to those here the profile
/// may see, this one marked `current`. `204` when it's in none, the box set
/// is hidden, or the profile sees no other of its films and doesn't see
/// the whole server.
#[utoipa::path(
    get,
    path = "/works/{id}/box-set",
    operation_id = "get_work_box_set",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    responses(
        (status = 200, description = "Its box set", body = BoxSetPage),
        (status = 204, description = "None to show"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such work for the profile", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn of_work(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let (viewer, access) = match signed_in(&state, &headers).await {
        Ok(signed_in) => signed_in,
        Err(response) => return *response,
    };
    let Ok(Path(work)) = id else {
        return ApiError::not_found().into_response();
    };
    if let Err(response) = crate::profile_limits::seen(&state, &viewer, work).await {
        return *response;
    }
    let view = match state.catalog.work_box_set(&access, work).await {
        Ok(Some(view)) => view,
        Ok(None) => return StatusCode::NO_CONTENT.into_response(),
        Err(err) => return internal(&err),
    };
    match page(&state, &viewer, &access, view, Some(work)).await {
        Ok(page) => Json(page).into_response(),
        Err(err) => internal(&err),
    }
}

/// Changes a box set: its poster and backdrop, and whether it's hidden. Nothing else is
/// a field: its name, summary, films and order are TMDB's.
#[utoipa::path(
    patch,
    path = "/box-sets/{id}",
    operation_id = "change_box_set",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The box set's id")),
    request_body = BoxSetChange,
    responses(
        (status = 200, description = "Changed", body = BoxSetPage),
        (status = 400, description = "The body isn't a change, or names a field that can't be changed", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such box set", body = ApiError),
        (status = 422, description = "A choice isn't one of the box set's", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn change(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<BoxSetChange>, JsonRejection>,
) -> Response {
    let viewer = match crate::libraries::manager(&state, &headers).await {
        Ok(viewer) => viewer,
        Err(response) => return *response,
    };
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "boxSets.notAChange").into_response();
    };
    if let Some(field) = request.other.keys().next() {
        let field = match field.as_str() {
            "name" => "name",
            "summary" => "summary",
            "parts" => "parts",
            "films" => "films",
            "works" => "works",
            "order" => "order",
            "sort" => "sort",
            _ => "body",
        };
        return ApiError::bad_field(field, "boxSets.tmdbKeepsIt").into_response();
    }
    match state.catalog.box_set_entry(id).await {
        Ok(Some(_)) => {}
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    }
    let changing = request.poster.is_some() || request.backdrop.is_some();
    // Every pick is checked before any is written: a change is whole or
    // refused.
    let mut picks = Vec::new();
    for (kind, pick) in [("poster", request.poster), ("backdrop", request.backdrop)] {
        let Some(pick) = pick else { continue };
        let Some(art) = box_set_art(&state, pick).await else {
            return ApiError::invalid(kind, "boxSets.noSuchArtwork").into_response();
        };
        match state.catalog.box_set_art_fits(id, kind, &art).await {
            Ok(true) => picks.push((kind, art)),
            Ok(false) => return ApiError::invalid(kind, "boxSets.noSuchArtwork").into_response(),
            Err(err) => return internal(&err),
        }
    }
    for (kind, art) in picks {
        match state.catalog.set_box_set_art(id, kind, art).await {
            Ok(true) => {}
            Ok(false) => return ApiError::invalid(kind, "boxSets.noSuchArtwork").into_response(),
            Err(err) => {
                state.hub.publish(crate::events::Event::box_set_changed(id));
                return internal(&err);
            }
        }
    }
    if changing && let Err(err) = metadata::artwork::queue(&state.jobs, jobs::Class::Waiting).await {
        // TMDB's chosen again may not be fetched yet.
        tracing::warn!("fetching pictures can't be queued: {err}");
    }
    let hidden = match request.hidden {
        Some(hidden) => state.catalog.hide_box_set(id, hidden).await.map(drop),
        None => Ok(()),
    };
    if changing || request.hidden.is_some() {
        state.hub.publish(crate::events::Event::box_set_changed(id));
    }
    if let Err(err) = hidden {
        return internal(&err);
    }
    let access = Access::everything();
    let view = match state.catalog.box_set(&access, id, true).await {
        Ok(Some(view)) => view,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    match page(&state, &viewer, &access, view, None).await {
        Ok(page) => Json(page).into_response(),
        Err(err) => internal(&err),
    }
}

/// A pick as the catalog takes it; `None` when it names a picture that
/// isn't one added, or isn't a box set's choice (Plex's).
async fn box_set_art(state: &AppState, pick: crate::pictures::ArtworkPick) -> Option<BoxSetArt> {
    use crate::pictures::ArtworkPick;
    Some(match pick {
        ArtworkPick::Tmdb => BoxSetArt::Tmdb,
        ArtworkPick::Automatic => BoxSetArt::Automatic,
        ArtworkPick::None => BoxSetArt::None,
        ArtworkPick::Work { work } => BoxSetArt::Film(work),
        ArtworkPick::Plex => return None,
        ArtworkPick::Picture { picture, .. } => {
            let (width, height) = crate::pictures::added(state, &picture).await?;
            BoxSetArt::Own { hash: picture, width: Some(width), height: Some(height) }
        }
    })
}

/// A box set's poster and backdrop to choose from, and what's chosen: its
/// editor's tiles.
#[utoipa::path(
    get,
    path = "/box-sets/{id}/artwork",
    operation_id = "list_box_set_artwork",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The box set's id")),
    responses(
        (status = 200, description = "Its artwork's choices", body = BoxSetArtwork),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such box set", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn artwork_choices(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    if let Err(response) = crate::libraries::manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    match choices(&state, id).await {
        Ok(Some(choices)) => Json(choices).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

async fn choices(state: &AppState, id: Uuid) -> Result<Option<BoxSetArtwork>, CatalogError> {
    let catalog = &state.catalog;
    if catalog.box_set_entry(id).await?.is_none() {
        return Ok(None);
    }
    let access = Access::everything();
    let mut sides = Vec::with_capacity(2);
    for kind in ["poster", "backdrop"] {
        let pictures = catalog.box_set_pictures(id, kind).await?;
        let works: Vec<Uuid> = pictures.films.iter().map(|(w, _)| *w).collect();
        let summaries = catalog.work_summaries(&access, &works).await?;
        let automatic = if kind == "poster" {
            let posters: std::collections::HashMap<Uuid, catalog::Picture> = pictures.films.iter().cloned().collect();
            let first: Vec<Uuid> = works.iter().take(catalog::COVER_WORKS).copied().collect();
            let hashes: Vec<String> = first.iter().filter_map(|w| posters.get(w).map(|p| p.hash.clone())).collect();
            if hashes.is_empty() {
                None
            } else {
                let composed =
                    catalog::ComposedCover { key: catalog::cover_key(&hashes), posters: hashes, works: first };
                catalog.remember_covers(&[&composed]).await?;
                Some(crate::pictures::cover_admin_info(&composed, kind))
            }
        } else {
            pictures.films.first().map(|(w, p)| PictureInfo::new(*w, p.clone()))
        };
        let tmdb = pictures.tmdb.map(|t| {
            let address = match &t.hash {
                Some(hash) => format!("/api/v1/box-sets/{id}/posters/{}?v={hash}", t.id),
                None => format!("/api/v1/box-sets/{id}/posters/{}", t.id),
            };
            let picture = catalog::Picture {
                kind: kind.to_owned(),
                hash: t.hash.clone().unwrap_or_default(),
                width: t.width,
                height: t.height,
            };
            PictureInfo::at(address, picture)
        });
        let films = if kind == "poster" {
            pictures
                .films
                .iter()
                .map(|(w, p)| {
                    crate::collections::ArtworkWork::new(
                        *w,
                        summaries.get(w).map(|s| s.title.clone()).unwrap_or_default(),
                        PictureInfo::new(*w, p.clone()),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        sides.push(BoxSetArtworkSide {
            chosen: if pictures.chosen == "film" { "work".to_owned() } else { pictures.chosen.clone() },
            work: pictures.film,
            tmdb,
            automatic,
            own: pictures.own.map(crate::pictures::admin_info),
            works: films,
        });
    }
    let backdrop = sides.pop();
    let poster = sides.pop();
    Ok(poster.zip(backdrop).map(|(poster, backdrop)| BoxSetArtwork { poster, backdrop }))
}

/// One of a box set's own pictures from TMDB (its poster or backdrop),
/// fetched the first time it's asked for.
#[utoipa::path(
    get,
    path = "/box-sets/{id}/posters/{option}",
    operation_id = "get_box_set_poster",
    tag = "libraries",
    params(
        ("id" = Uuid, Path, description = "The box set's id"),
        ("option" = Uuid, Path, description = "The poster's id, as its choices list it"),
        PictureQuery,
    ),
    responses(
        (status = 200, description = "The picture", content_type = "image/*", body = crate::artwork::PictureBytes),
        (status = 304, description = "The picture is the one the client has"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such poster, or it can't be fetched now", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn poster(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, Uuid)>, PathRejection>,
    query: Result<Query<PictureQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = crate::libraries::manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path((id, option))) = path else {
        return ApiError::not_found().into_response();
    };
    let asked = PictureQuery::of(query);
    let mut found = None;
    for kind in ["poster", "backdrop"] {
        match state.catalog.box_set_pictures(id, kind).await {
            Ok(pictures) => {
                if let Some(tmdb) = pictures.tmdb.filter(|t| t.id == option) {
                    found = Some(tmdb);
                }
            }
            Err(err) => return internal(&err),
        }
    }
    let Some(option) = found else {
        return ApiError::not_found().into_response();
    };
    if let Some(hash) = &option.hash {
        return serve_blob(&state, &headers, hash, &asked).await;
    }
    let (Some(url), Some(fetcher)) = (&option.url, state.fetcher.get()) else {
        return ApiError::not_found().into_response();
    };
    match fetcher.fetch_now(url).await {
        Ok((hash, width, height)) => {
            if let Err(err) = state.catalog.box_set_option_fetched(id, url, &hash, width, height).await {
                tracing::warn!(box_set = %id, "a poster fetched to choose from can't be kept: {err}");
            }
            let asked = PictureQuery { v: None, ..asked };
            serve_blob(&state, &headers, &hash, &asked).await
        }
        Err(why) => {
            tracing::info!(box_set = %id, "a poster to choose from can't be fetched: {why}");
            ApiError::not_found().into_response()
        }
    }
}

/// A box set's own chosen picture: `poster` or `backdrop`. `404` where the
/// profile doesn't see the box set, as its page does.
#[utoipa::path(
    get,
    path = "/box-sets/{id}/artwork/{kind}",
    operation_id = "get_box_set_artwork",
    tag = "libraries",
    params(
        ("id" = Uuid, Path, description = "The box set's id"),
        ("kind" = String, Path, description = "`poster` or `backdrop`"),
        PictureQuery,
    ),
    responses(
        (status = 200, description = "The picture", content_type = "image/*", body = crate::artwork::PictureBytes),
        (status = 304, description = "The picture is the one the client has"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such box set for the profile, or no picture of that kind yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn artwork(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, String)>, PathRejection>,
    query: Result<Query<PictureQuery>, QueryRejection>,
) -> Response {
    let (viewer, access) = match signed_in(&state, &headers).await {
        Ok(signed_in) => signed_in,
        Err(response) => return *response,
    };
    let Ok(Path((id, kind))) = path else {
        return ApiError::not_found().into_response();
    };
    if !matches!(kind.as_str(), "poster" | "backdrop") {
        return ApiError::not_found().into_response();
    }
    let view = match state.catalog.box_set(&access, id, viewer.admin).await {
        Ok(Some(view)) => view,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    // As this profile sees it: a film's poster an administrator chose
    // isn't served to a profile that may not see that film.
    let cover = if kind == "poster" { view.cover } else { view.backdrop };
    crate::pictures::serve_cover(&state, &headers, cover, PictureQuery::of(query)).await
}
