//! Discover (catalog.md#discover, web.md#requests-and-the-calendar): rows
//! for finding something to watch, composed by the server for the signed-in
//! profile, here and, for a profile shown titles that aren't here, beyond.
//! Which titles each row may hold is worked out once a day, as the first
//! visit after a day asks, in the background; the profile's Access is
//! applied on every visit. None of this reaches the Jellyfin-compatible
//! API.

use std::collections::HashMap;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::{DiscoverEntry, DiscoverKind, DiscoverRow};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::language::Lang;
use crate::libraries::WorkInfo;
use crate::not_here::NotHereCard;
use crate::works::internal;
use crate::{AppState, Viewer};

/// How long a server's first visit waits for its rows to be worked out,
/// TMDB's lists and all, before it shows what it has.
const FIRST_WAITS_AT_MOST: Duration = Duration::from_secs(10);

/// Discover's rows.
#[derive(Serialize, ToSchema)]
pub(crate) struct DiscoverPage {
    /// In order; none when there's too little to discover (fewer than 3
    /// rows of at least 6 titles), and Discover isn't in the navigation.
    rows: Vec<DiscoverRowView>,
}

/// A row of Discover.
#[derive(Serialize, ToSchema)]
pub(crate) struct DiscoverRowView {
    /// What the row is: a list that grows, and a client skips a kind it
    /// doesn't know.
    kind: DiscoverRowKind,
    /// Its title, in the request's language.
    title: String,
    /// The work Because you watched is of.
    #[serde(skip_serializing_if = "Option::is_none")]
    work: Option<Uuid>,
    /// Its titles, 6 to 20, those here and those that aren't in one order.
    items: Vec<DiscoverCard>,
}

/// The kinds of Discover's rows.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DiscoverRowKind {
    /// TMDB's trending this week.
    Trending,
    /// What's like a title the profile finished lately: `work`.
    BecauseYouWatched,
    /// New episodes of the shows the profile follows, and films coming to
    /// cinemas, the soonest first.
    ComingSoon,
    /// The libraries' highest rated that the profile hasn't watched.
    HighlyRated,
    /// TMDB's popular movies and shows.
    Popular,
    /// A genre's works here.
    Genre,
    /// A network's shows here.
    Network,
    /// A studio's films here.
    Studio,
}

/// A title in a row: a work here, or one that isn't here (only for a
/// profile shown them).
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DiscoverCard {
    Work(Box<WorkInfo>),
    NotHere(NotHereCard),
}

/// Whether Discover is in the navigation.
#[derive(Serialize, ToSchema)]
pub(crate) struct DiscoverShown {
    /// It has enough to show: at least 3 rows of at least 6 titles.
    shown: bool,
}

/// Discover's rows for the signed-in profile (catalog.md#discover):
/// Trending this week, Because you watched, Coming soon, Highly rated,
/// Popular, two genres, a network and a studio, each with at least 6
/// titles the profile sees; titles that aren't here among TMDB's rows for
/// a profile shown them, and the libraries' own rows first for one that
/// isn't. None with fewer than 3 such rows.
#[utoipa::path(
    get,
    path = "/discover",
    operation_id = "get_discover",
    tag = "libraries",
    responses(
        (status = 200, description = "Discover's rows", body = DiscoverPage),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn page(State(state): State<AppState>, language: Lang, headers: HeaderMap) -> Response {
    let (viewer, access) = take!(crate::profile_limits::viewer_and_access(&state, &headers).await);
    let rows = match rows(&state, &viewer, &access).await {
        Ok(rows) => rows,
        Err(err) => return internal(&err),
    };
    let ids: Vec<Uuid> = rows
        .iter()
        .flat_map(|row| &row.entries)
        .filter_map(|entry| if let DiscoverEntry::Work(id) = entry { Some(*id) } else { None })
        .collect();
    let works: HashMap<Uuid, WorkInfo> = match crate::collections::in_order(&state, viewer.profile, &access, &ids).await
    {
        Ok(works) => works.into_iter().map(|work| (work.id, work)).collect(),
        Err(err) => return internal(&err),
    };
    let rows = rows
        .into_iter()
        .map(|row| {
            let title = title(language, &row);
            let items = row
                .entries
                .into_iter()
                .filter_map(|entry| match entry {
                    // A work in two rows is the same card in each.
                    DiscoverEntry::Work(id) => works.get(&id).map(|work| DiscoverCard::Work(Box::new(work.clone()))),
                    DiscoverEntry::NotHere(title) => Some(DiscoverCard::NotHere(crate::not_here::card(title))),
                })
                .collect();
            DiscoverRowView { kind: kind(row.kind), title, work: row.work, items }
        })
        .collect();
    Json(DiscoverPage { rows }).into_response()
}

/// Whether Discover is in the signed-in profile's navigation: it has at
/// least 3 rows of at least 6 titles the profile sees.
#[utoipa::path(
    get,
    path = "/discover/shown",
    operation_id = "get_discover_shown",
    tag = "libraries",
    responses(
        (status = 200, description = "Whether Discover is in the navigation", body = DiscoverShown),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn shown(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (viewer, access) = take!(crate::profile_limits::viewer_and_access(&state, &headers).await);
    match rows(&state, &viewer, &access).await {
        Ok(rows) => Json(DiscoverShown { shown: !rows.is_empty() }).into_response(),
        Err(err) => internal(&err),
    }
}

/// The profile's rows, once the day's lists are worked out.
async fn rows(
    state: &AppState,
    viewer: &Viewer,
    access: &catalog::Access,
) -> Result<Vec<DiscoverRow>, catalog::CatalogError> {
    worked_out(state).await;
    let beyond = crate::not_here::shown_beside(state, viewer, access).await;
    state.catalog.discover(access, viewer.profile, beyond).await
}

/// Works out the day's lists when they're due, in the background, one at
/// a time; a server's first visit waits for them a while
/// ([`FIRST_WAITS_AT_MOST`]). What can't be worked out is logged, and the
/// lists kept are shown.
async fn worked_out(state: &AppState) {
    let due = match state.catalog.discover_due().await {
        Ok(due) => due,
        Err(err) => {
            tracing::warn!("whether Discover's lists are due can't be read: {err}");
            return;
        }
    };
    if !due.work_out && !due.fetch {
        return;
    }
    let Ok(working) = state.discover_working.clone().try_lock_owned() else {
        if due.never {
            let _ = tokio::time::timeout(FIRST_WAITS_AT_MOST, state.discover_working.lock()).await;
        }
        return;
    };
    let (catalog, connections) = (state.catalog.clone(), state.connections.clone());
    let task = tokio::spawn(async move {
        let _working = working;
        if let Err(err) = metadata::discover::work_out(&catalog, &connections).await {
            tracing::warn!("Discover's lists can't be worked out: {err}");
        }
    });
    if due.never {
        let _ = tokio::time::timeout(FIRST_WAITS_AT_MOST, task).await;
    }
}

fn kind(kind: DiscoverKind) -> DiscoverRowKind {
    match kind {
        DiscoverKind::Trending => DiscoverRowKind::Trending,
        DiscoverKind::Because => DiscoverRowKind::BecauseYouWatched,
        DiscoverKind::Coming => DiscoverRowKind::ComingSoon,
        DiscoverKind::TopRated => DiscoverRowKind::HighlyRated,
        DiscoverKind::Popular => DiscoverRowKind::Popular,
        DiscoverKind::Genre => DiscoverRowKind::Genre,
        DiscoverKind::Network => DiscoverRowKind::Network,
        DiscoverKind::Studio => DiscoverRowKind::Studio,
    }
}

/// A row's title, in `language`.
fn title(language: Lang, row: &DiscoverRow) -> String {
    let name = row.name.as_deref().unwrap_or_default();
    match row.kind {
        DiscoverKind::Trending => language.t("discoverRows.trending"),
        DiscoverKind::Because => language.t_with("discoverRows.because", &[("title", name)]),
        DiscoverKind::Coming => language.t("discoverRows.coming"),
        DiscoverKind::TopRated => language.t("discoverRows.highlyRated"),
        DiscoverKind::Popular => language.t("discoverRows.popular"),
        DiscoverKind::Genre => name.to_owned(),
        DiscoverKind::Network | DiscoverKind::Studio => language.t_with("discoverRows.from", &[("name", name)]),
    }
}
