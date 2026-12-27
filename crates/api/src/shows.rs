//! A show's page (the mockup's, before web.md has it; catalog.md#kinds,
//! #availability-and-wants): the show with its
//! facts, credits and seasons, and a season's episodes with their numbers,
//! air dates, stills, copies and the profile's place in each. An episode is
//! a work, so `/works/{id}` has the rest of it (its guest stars and crew,
//! its copies' files and tracks).

use std::collections::HashMap;

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::{Access, CatalogError, NextWhy};
use futures_util::TryFutureExt;
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::artwork::{LogoTone, PictureInfo, TitlePictures};
use crate::error::ApiError;
use crate::formats::FormatsInfo;
use crate::libraries::{ProviderId, ResumeInfo};
use crate::needs_match::show_path;
use crate::people::CreditInfo;
use crate::works::{PageFactsInfo, WorkLibrary, internal};

/// A show, as its page shows it.
#[derive(Serialize, ToSchema)]
pub(crate) struct ShowDetail {
    /// Whether the signed-in profile follows this show.
    #[schema(required = false, nullable)]
    following: bool,
    id: Uuid,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<i64>,
    /// Its title in its own language, once matched.
    #[serde(skip_serializing_if = "Option::is_none")]
    original_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    /// Its genres, in the provider's order.
    genres: Vec<String>,
    /// What its page shows below its hero.
    #[serde(flatten)]
    page: PageFactsInfo,
    /// Its labels: for administrators and accounts' main profiles only,
    /// and empty for everyone else.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    labels: Vec<String>,
    /// Its age rating (`TV-MA`) in the library's country, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    content_rating: Option<String>,
    /// Its providers' ids, by provider and then value.
    ids: Vec<ProviderId>,
    /// Who's in it and who made it: cast in order, then crew by role,
    /// its creators as `creator`. Guest stars are each episode's.
    credits: Vec<CreditInfo>,
    /// `provider` once matched online, `unidentified` while it's titled
    /// as its folders' names say, or `owners_own`.
    origin: String,
    /// Its folder on the server, while it's `unidentified`: for
    /// administrators only. Its location's root, where that's the show's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
    /// `continuing`, `ended` or `canceled`, once matched.
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    /// The order its episodes are numbered and played in: `aired`, `dvd`
    /// or `absolute` (catalog.md#show-orders).
    episode_order: String,
    /// The orders its provider gives, `aired` first: what an
    /// administrator may choose among, where there's more than one.
    episode_orders: Vec<String>,
    /// When it first aired, its own date (what Edit details changes) or else
    /// the first episode's the profile sees, and the last it sees aired so
    /// far, specials aside, `YYYY-MM-DD`.
    #[serde(skip_serializing_if = "Option::is_none")]
    first_aired: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_aired: Option<String>,
    /// When the next episode the profile sees airs, after today.
    #[serde(skip_serializing_if = "Option::is_none")]
    next_aired: Option<String>,
    /// Whether one of its episodes plays now.
    available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    poster: Option<PictureInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    backdrop: Option<PictureInfo>,
    /// Its title logo (catalog.md#artwork), once chosen and fetched.
    #[serde(skip_serializing_if = "Option::is_none")]
    logo: Option<PictureInfo>,
    /// Its logo's tone, once read: over dark art, a client shows the title
    /// as text in place of a `dark` logo.
    #[serde(skip_serializing_if = "Option::is_none")]
    logo_tone: Option<LogoTone>,
    /// The first library it's in, in the libraries' order: where its page
    /// goes back to.
    #[serde(skip_serializing_if = "Option::is_none")]
    library: Option<WorkLibrary>,
    /// Its own episodes aired with a copy here, specials apart: what its
    /// counts ("12 of 24") are of.
    episodes: i64,
    /// Those of them the profile has watched.
    watched_episodes: i64,
    /// What its Play plays: the episode part way through, its next one,
    /// or its first. None when it has no episode to play.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<ShowNextInfo>,
    /// Its seasons in order, specials last.
    seasons: Vec<SeasonInfo>,
    /// What its episodes' copies here hold, summed up: its page's Picture
    /// and sound (web.md#a-works-page).
    formats: FormatsInfo,
}

/// Why a show's Play plays the episode it does.
#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NextReason {
    /// Part way through: Play is Resume.
    Resume,
    /// Its next episode, not begun.
    Next,
    /// The profile hasn't started it: its first episode.
    Start,
    /// The profile is caught up: from the first again, and the line under
    /// Play says when the next arrives (`next_aired`).
    CaughtUp,
}

/// The episode a show's Play plays (web.md#a-works-page).
#[derive(Serialize, ToSchema)]
pub(crate) struct ShowNextInfo {
    /// The episode: what the play request names, with `from` the show.
    id: Uuid,
    /// Its season's number: 0 for specials.
    season: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    number: Option<i64>,
    /// The numbers of the others in its row, for two episodes in one file
    /// ("S1 E1–2").
    #[serde(skip_serializing_if = "Vec::is_empty")]
    also_numbers: Vec<i64>,
    title: String,
    why: NextReason,
    /// How long it runs: its copy's duration, else the provider's runtime.
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    /// Where it resumes: for `resume`, and for `caught_up` when its first was
    /// left part way the first time. Without it, it begins.
    #[serde(skip_serializing_if = "Option::is_none")]
    resume: Option<ResumeInfo>,
}

/// A season of a show, with its episodes counted.
#[derive(Serialize, ToSchema)]
pub(crate) struct SeasonInfo {
    id: Uuid,
    /// 0 for specials.
    number: i64,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    /// Its first episode's air date.
    #[serde(skip_serializing_if = "Option::is_none")]
    date: Option<String>,
    /// The episodes it has, here or not.
    episodes: i64,
    /// Those aired by today (an episode without a date counts).
    aired: i64,
    /// Those with a copy here, in the libraries the profile sees.
    copied: i64,
    /// Those with a copy that plays now.
    available: i64,
    /// Those aired with no copy here: listed as not in the library.
    missing: i64,
    /// Those the profile has watched.
    watched: i64,
    /// Those aired with a copy here it hasn't watched: what Mark as
    /// watched marks. None left (with some here) is the season watched, and
    /// offers Mark as unwatched.
    left: i64,
    /// Its poster, else none: a client shows the show's.
    #[serde(skip_serializing_if = "Option::is_none")]
    poster: Option<PictureInfo>,
}

/// A season with its episodes.
#[derive(Serialize, ToSchema)]
pub(crate) struct SeasonDetail {
    id: Uuid,
    /// Its show.
    show: Uuid,
    number: i64,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    poster: Option<PictureInfo>,
    /// Its episodes in order; any its files name without a number (by
    /// date, until the show is matched) after.
    episodes: Vec<EpisodeInfo>,
}

/// Whether an episode is here, missing or yet to air.
#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EpisodeState {
    /// It has a copy in a library the profile sees (`available` says
    /// whether it plays now).
    Here,
    /// It has aired (or has no date) but has no copy here: not in the
    /// library.
    Missing,
    /// It airs after today.
    ToAir,
}

/// Another episode a row's file holds: a double episode's second.
#[derive(Serialize, ToSchema)]
pub(crate) struct JoinedEpisode {
    id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    number: Option<i64>,
    title: String,
    /// How long it runs, as the provider says.
    #[serde(skip_serializing_if = "Option::is_none")]
    runtime_ms: Option<i64>,
    /// Whether the profile has watched it.
    watched: bool,
}

/// An episode, as a season's list shows it.
#[derive(Serialize, ToSchema)]
pub(crate) struct EpisodeInfo {
    /// The work: what `/works/{id}` and a play request name.
    id: Uuid,
    /// Its number in its season, in the aired order.
    #[serde(skip_serializing_if = "Option::is_none")]
    number: Option<i64>,
    /// Here, missing or yet to air.
    state: EpisodeState,
    /// The other episodes its file holds (`S01E01-E02`), in order: one
    /// row covers them all ("1–2"), and plays them as one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    also: Vec<JoinedEpisode>,
    /// Its number counted from the show's first episode, specials aside.
    #[serde(skip_serializing_if = "Option::is_none")]
    absolute: Option<f64>,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    /// When it aired (or airs), `YYYY-MM-DD`.
    #[serde(skip_serializing_if = "Option::is_none")]
    date: Option<String>,
    /// How long it runs, as the provider says: with `also`, theirs added.
    #[serde(skip_serializing_if = "Option::is_none")]
    runtime_ms: Option<i64>,
    /// Its newest copy's duration that's known.
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    /// Its copies that the profile sees: none for one not here (missing,
    /// or yet to air).
    copies: i64,
    /// Whether one of them plays now.
    available: bool,
    /// Its still, once fetched or found beside its file.
    #[serde(skip_serializing_if = "Option::is_none")]
    still: Option<PictureInfo>,
    /// Whether the profile has watched it.
    watched: bool,
    /// Where the profile may resume it, if anywhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    resume: Option<ResumeInfo>,
}

/// A show with its seasons.
#[utoipa::path(
    get,
    path = "/shows/{id}",
    operation_id = "get_show",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The show's id")),
    responses(
        (status = 200, description = "The show", body = ShowDetail),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such show", body = ApiError),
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
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    let labels = take!(crate::profile_limits::sees_labels(&state, &viewer).await);
    match show(&state, viewer.profile, viewer.admin, labels, &effective.access, id).await {
        Ok(Some(detail)) => Json(detail).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

/// Whether `access` sees `show`, a show: as if there were none otherwise.
async fn sees_show(state: &AppState, access: &Access, show: Uuid) -> Result<bool, CatalogError> {
    Ok(state.catalog.work_summaries(access, &[show]).await?.get(&show).is_some_and(|w| w.kind == "show"))
}

/// The folder of `show`, not yet matched: its first file's, as the scanner
/// names a show's.
async fn folder_of(state: &AppState, access: &Access, show: Uuid) -> Result<Option<String>, CatalogError> {
    let Some((root, path)) = state.catalog.show_first_file(access, show).await? else {
        return Ok(None);
    };
    let name = scan::episodes::parse_episode(&path, context::time::max_year(state.context.clock().now()));
    Ok(Some(show_path(&root, &name.show_folder)))
}

async fn show(
    state: &AppState,
    profile: Uuid,
    admin: bool,
    with_labels: bool,
    access: &Access,
    id: Uuid,
) -> Result<Option<ShowDetail>, CatalogError> {
    let catalog = &state.catalog;
    let Some(work) = catalog.work_summaries(access, &[id]).await?.remove(&id).filter(|w| w.kind == "show") else {
        return Ok(None);
    };
    let ids = [id];
    let (mut facts, own) = tokio::try_join!(catalog.work_facts(&ids), catalog.show_facts(access, id))?;
    let (Some(facts), Some(own)) = (facts.remove(&id), own) else {
        return Ok(None);
    };
    let (page, libraries, credits) =
        tokio::try_join!(catalog.page_facts(id), catalog.libraries_of(access, id), catalog.credits(id))?;
    let page = page.unwrap_or_default();
    let library = libraries.into_iter().next();
    let credits = credits.into_iter().map(CreditInfo::from).collect();
    // Keep only the next episode while the other two reads finish.
    let (seasons, next, formats) = tokio::try_join!(
        catalog.show_seasons(access, profile, id),
        catalog.show_episodes(access, profile, id).map_ok(|episodes| catalog::show_next(&episodes)),
        catalog.show_formats(access, id),
    )?;
    let season_ids: Vec<Uuid> = seasons.iter().map(|s| s.id).collect();
    let (mut posters, pictures, labels) =
        tokio::try_join!(catalog.chosen_pictures(&season_ids, "poster"), TitlePictures::read(catalog, id), async {
            if with_labels { catalog.work_labels(id).await } else { Ok(Vec::new()) }
        },)?;
    let counts = catalog.show_counts(access, profile, &[id]).await?.remove(&id);
    let (episodes, watched_episodes) = counts.map_or((0, 0), |c| (c.episodes, c.episodes_watched));
    let next = match next {
        Some(next) => {
            let durations = catalog.durations(access, &[next.episode.id]).await?;
            let also = catalog.also_in_row(access, &[next.episode.id]).await?.remove(&next.episode.id);
            Some(ShowNextInfo {
                id: next.episode.id,
                season: next.episode.season,
                number: next.episode.number,
                also_numbers: also.unwrap_or_default().iter().map(|also| also.number).collect(),
                duration_ms: durations.get(&next.episode.id).copied().or(next.episode.runtime),
                resume: next.episode.resume.filter(|_| next.resumes).map(ResumeInfo::from),
                title: next.episode.title,
                why: match next.why {
                    NextWhy::Resume => NextReason::Resume,
                    NextWhy::Next => NextReason::Next,
                    NextWhy::Start => NextReason::Start,
                    NextWhy::CaughtUp => NextReason::CaughtUp,
                },
            })
        }
        None => None,
    };
    let folder = if admin && facts.origin == "unidentified" { folder_of(state, access, id).await? } else { None };
    let formats = FormatsInfo::of_show(formats, page.original_language.as_deref());
    Ok(Some(ShowDetail {
        following: catalog.follows_show(profile, id).await?,
        formats,
        episodes,
        watched_episodes,
        next,
        id,
        title: work.title,
        year: work.year,
        original_title: facts.original_title,
        summary: facts.summary,
        genres: facts.genres,
        page: PageFactsInfo::new(page, library.as_ref()),
        labels,
        content_rating: facts.content_rating,
        ids: facts.ids.into_iter().map(|(provider, value)| ProviderId { provider, value }).collect(),
        credits,
        origin: facts.origin,
        folder,
        status: facts.status,
        episode_order: own.episode_order,
        episode_orders: own.episode_orders,
        first_aired: own.first_aired,
        last_aired: own.last_aired,
        next_aired: own.next_aired,
        available: work.reachable > 0,
        poster: pictures.poster,
        backdrop: pictures.backdrop,
        logo: pictures.logo,
        logo_tone: pictures.logo_tone,
        library: library.map(WorkLibrary::from),
        seasons: seasons
            .into_iter()
            .map(|s| SeasonInfo {
                poster: posters.remove(&s.id).map(|p| PictureInfo::new(s.id, p)),
                id: s.id,
                number: s.number,
                title: s.title,
                summary: s.summary,
                date: s.date,
                episodes: s.episodes,
                aired: s.aired,
                copied: s.copied,
                available: s.reachable,
                missing: s.missing,
                watched: s.watched,
                left: s.left,
            })
            .collect(),
    }))
}

/// A season of a show, with its episodes and the profile's place in each.
#[utoipa::path(
    get,
    path = "/shows/{id}/seasons/{number}",
    operation_id = "get_season",
    tag = "libraries",
    params(
        ("id" = Uuid, Path, description = "The show's id"),
        ("number" = i64, Path, description = "The season's number: 0 for specials"),
    ),
    responses(
        (status = 200, description = "The season", body = SeasonDetail),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such show or season", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn season(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, i64)>, PathRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path((id, number))) = path else {
        return ApiError::not_found().into_response();
    };
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    match season_detail(&state, viewer.profile, &effective.access, id, number).await {
        Ok(Some(detail)) => Json(detail).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

async fn season_detail(
    state: &AppState,
    profile: Uuid,
    access: &Access,
    show: Uuid,
    number: i64,
) -> Result<Option<SeasonDetail>, CatalogError> {
    let catalog = &state.catalog;
    if !sees_show(state, access, show).await? {
        return Ok(None);
    }
    let Some((id, episodes)) = catalog.season_episodes(access, show, number).await? else {
        return Ok(None);
    };
    let Some(season) = catalog.show_seasons(access, profile, show).await?.into_iter().find(|s| s.id == id) else {
        return Ok(None);
    };
    let ids: Vec<Uuid> = episodes.iter().map(|e| e.id).collect();
    let mut stills = catalog.chosen_pictures(&ids, "thumb").await?;
    let mut data = catalog.people_data(profile, &ids).await?;
    // A double episode's second joins its first's row.
    let mut joined: HashMap<Uuid, Vec<JoinedEpisode>> = HashMap::new();
    let mut rows = Vec::new();
    for e in episodes {
        match e.follows.filter(|first| ids.contains(first)) {
            Some(first) => joined.entry(first).or_default().push(JoinedEpisode {
                watched: data.get(&e.id).is_some_and(|d| d.watched),
                runtime_ms: e.runtime,
                id: e.id,
                number: e.number,
                title: e.title,
            }),
            None => rows.push(e),
        }
    }
    Ok(Some(SeasonDetail {
        id,
        show,
        number: season.number,
        title: season.title,
        summary: season.summary,
        poster: catalog.chosen_picture(id, "poster").await?.map(|p| PictureInfo::new(id, p)),
        episodes: rows
            .into_iter()
            .map(|e| {
                let data = data.remove(&e.id).unwrap_or_default();
                let state = if e.copies > 0 {
                    EpisodeState::Here
                } else if e.to_air {
                    EpisodeState::ToAir
                } else {
                    EpisodeState::Missing
                };
                let also = joined.remove(&e.id).unwrap_or_default();
                // Two episodes in one file: their runtimes add up.
                let runtime = if also.is_empty() {
                    e.runtime
                } else {
                    also.iter().filter_map(|a| a.runtime_ms).chain(e.runtime).reduce(|a, b| a + b)
                };
                EpisodeInfo {
                    still: stills.remove(&e.id).map(|p| PictureInfo::new(e.id, p)),
                    also,
                    state,
                    id: e.id,
                    number: e.number,
                    absolute: e.absolute,
                    title: e.title,
                    summary: e.summary,
                    date: e.date,
                    runtime_ms: runtime,
                    duration_ms: e.duration,
                    copies: e.copies,
                    available: e.reachable > 0,
                    watched: data.watched,
                    resume: data.resume.map(ResumeInfo::from),
                }
            })
            .collect(),
    }))
}
