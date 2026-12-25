//! What the web client's watching pages read (web.md#home,
//! web.md#a-works-page): Home's rows as the server composes them
//! (catalog.md#home-and-rows), and a work with its facts, its credits, its
//! copies and what each offers to choose before it plays (and, for
//! administrators, each copy's files).
//!
//! Home has Continue Watching, Because you watched, Coming soon, My List,
//! then the collections administrators pin, a built-in Recently Added left untouched being a
//! row for each library; Live TV joins as it comes. A library's home has
//! its Continue Watching, then the collections pinned there.

use std::collections::{HashMap, HashSet};

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::{Access, CatalogError, WorkSummary};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::artwork::{LogoTone, PictureInfo, logo_of};
use crate::downloads::DownloadSize;
use crate::error::ApiError;
use crate::language::Lang;
use futures_util::FutureExt;

use crate::libraries::{ProviderId, ResumeInfo, WorkInfo, cards, cards_with};
use crate::people::CreditInfo;
use crate::play::SubtitleTrackInfo;
use crate::search::EpisodeShow;

/// How many arrivals Home's carousel shows.
const FEATURED_AT_MOST: usize = 6;
/// How many works Continue Watching holds.
pub(crate) const CONTINUE_AT_MOST: u32 = 20;
/// How many works Home's My List holds: its newest (catalog.md#home-and-rows).
const MY_LIST_ON_HOME: u32 = 20;
/// How many works a row of a collection holds (catalog.md#pinned-rows).
const ROW_AT_MOST: u32 = 30;

/// Home: its rows, in order, empty ones left out.
#[derive(Serialize, ToSchema)]
pub(crate) struct Home {
    rows: Vec<HomeRow>,
    /// The latest arrivals that play and that the profile hasn't watched or
    /// got on Continue Watching, at most six, its libraries taking turns.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    featured: Vec<HomeFeature>,
    /// The line above the rows while a move from Plex runs
    /// (moving-in.md#progress-and-the-report): for administrators, the
    /// move's step and state; for a profile whose history is coming, only
    /// that it is. Left out otherwise, and on a library's Home.
    #[serde(skip_serializing_if = "Option::is_none")]
    moving_in: Option<moving_in::HomeLine>,
}

#[derive(Serialize, ToSchema)]
struct HomeFeature {
    work: WorkInfo,
    library: Uuid,
    /// A show's latest added episode's season, when numbered.
    #[serde(skip_serializing_if = "Option::is_none")]
    season: Option<i64>,
}

/// A row of Home.
#[derive(Default, Serialize, ToSchema)]
pub(crate) struct HomeRow {
    /// What the row is: a list that grows, and a client skips a kind it
    /// doesn't know.
    kind: RowKind,
    /// Its title, in the request's language.
    title: String,
    /// The library whose works it holds, for a library's row: its whole
    /// list is that library.
    #[serde(skip_serializing_if = "Option::is_none")]
    library: Option<Uuid>,
    /// The collection it shows, for a collection's row: its whole list is
    /// that collection (the first, for a row of several libraries'
    /// collections of one name).
    #[serde(skip_serializing_if = "Option::is_none")]
    collection: Option<Uuid>,
    /// Its first works; Continue Watching's with their backdrops (an
    /// episode's, its show's), where they have one.
    items: Vec<WorkInfo>,
    /// My List's titles that aren't here, after its works, the latest
    /// added first, for a profile shown them
    /// (automation.md#titles-that-arent-here).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    not_here: Vec<crate::not_here::NotHereCard>,
    /// The work Because you watched is from, which its title names.
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<Uuid>,
    /// Coming soon's episodes, in place of `items`, the soonest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    episodes: Vec<ComingEpisodeCard>,
}

/// An episode on Coming soon: a card in Continue Watching's shape, which
/// opens its season; nothing plays until it's here.
#[derive(Serialize, ToSchema)]
pub(crate) struct ComingEpisodeCard {
    /// The episode.
    id: Uuid,
    /// Its show's card, with its backdrop: the card's picture where the
    /// episode has no still, the poster only where there's no backdrop.
    show: WorkInfo,
    /// The episode's own still, where it has one: the card's picture.
    #[serde(skip_serializing_if = "Option::is_none")]
    still: Option<PictureInfo>,
    /// Its season's number, as aired: 0 for specials.
    #[serde(skip_serializing_if = "Option::is_none")]
    season: Option<i64>,
    /// Its number in its season, as aired.
    #[serde(skip_serializing_if = "Option::is_none")]
    number: Option<i64>,
    title: String,
    /// When it airs, `YYYY-MM-DD`, by the server's time zone.
    airs: String,
}

/// The kinds of Home's rows.
#[derive(Serialize, ToSchema, Default)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RowKind {
    /// Movies and episodes part way through, and each show's next
    /// episode (its card's `episode.next`), the most recent first; an
    /// episode's card names its show.
    #[default]
    ContinueWatching,
    /// What's here like the movie or show the profile finished last
    /// (`from`), that it hasn't watched; no whole list.
    BecauseYouWatched,
    /// The next episode of each show the profile follows, airing today or
    /// in the next 90 days (`episodes`); no whole list.
    ComingSoon,
    /// The profile's My List, the latest added first: its whole list is
    /// `/my-list`.
    MyList,
    /// A library's works, the latest to arrive first: its built-in
    /// Recently Added, left untouched.
    RecentlyAdded,
    /// A collection administrators put on Home or a library's home.
    Collection,
}

/// Home's rows for the signed-in profile (catalog.md#home-and-rows):
/// Continue Watching, Because you watched, Coming soon, My List's newest, then the collections put on Home
/// in their order (catalog.md#pinned-rows): a built-in Recently Added left
/// untouched is a row for each library, in the profile's own order of the
/// libraries (or the shared one it follows), and collections of one name
/// in several libraries are one row. Libraries the profile hides are left
/// out (and Continue Watching's and My List's works found only in them).
/// Rows with nothing in them are left out.
#[utoipa::path(
    get,
    path = "/home",
    operation_id = "get_home",
    tag = "libraries",
    responses(
        (status = 200, description = "Home's rows", body = Home),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn home(State(state): State<AppState>, language: Lang, headers: HeaderMap) -> Response {
    let (viewer, access) = take!(crate::profile_limits::viewer_and_access(&state, &headers).await);
    let libraries = match state.catalog.profile_libraries(viewer.profile).await {
        Ok(libraries) => libraries,
        Err(err) => return internal(&err),
    };
    // Shown titles that aren't here, as its whole access says, before Home hides any library.
    let beyond = crate::not_here::shown_beside(&state, &viewer, &access).await;
    let access = RowAccess { here: without_hidden(&libraries, &access), all: access };
    // The rows' libraries, in the profile's order: those it sees and shows.
    let shown: Vec<_> = libraries
        .into_iter()
        .filter(|l| !l.hidden && access.here.sees_library(l.library.id))
        .map(|l| l.library)
        .collect();
    let moving_in = match state.moving_in.get() {
        Some(mi) => mi.home_line(viewer.profile, viewer.admin).await.unwrap_or_else(|err| {
            tracing::warn!("Home can't say how moving in from Plex is going: {err}");
            None
        }),
        None => None,
    };
    // What Continue Watching holds, read once: its row shows it, and the
    // carousel leaves it out.
    let continuing = Continued::default();
    // The carousel's arrivals, read once beside the rows: the carousel
    // shows them, and Because you watched leaves them out.
    let arrivals = async {
        let of: Vec<Uuid> = shown.iter().map(|library| library.id).collect();
        let read = async {
            let continuing = continuing.read(&state, viewer.profile, &access).await?;
            state.catalog.home_arrivals(&access.all, viewer.profile, &of, continuing, FEATURED_AT_MOST).await
        };
        read.await.unwrap_or_else(|err| {
            tracing::warn!("Home can't read the latest arrivals: {err}");
            Vec::new()
        })
    }
    .shared();
    let (row, rows, featured) = tokio::join!(
        async {
            let continuing = continuing.read(&state, viewer.profile, &access).await?;
            continue_watching(&state, language, viewer.profile, &access, continuing).await
        },
        rows(&state, language, viewer.profile, &access, &shown, beyond, arrivals.clone()),
        async { home_features(&state, viewer.profile, &access, arrivals.clone().await).await }
    );
    let featured = featured.unwrap_or_else(|err| {
        tracing::warn!("Home can't feature the latest arrivals: {err}");
        Vec::new()
    });
    match (row, rows) {
        (Ok(row), Ok(rows)) => {
            let rows = row.into_iter().chain(rows).collect();
            Json(Home { rows, featured, moving_in }).into_response()
        }
        (Err(err), _) | (_, Err(err)) => internal(&err),
    }
}

/// What a profile's rows are read through, on Home or a library's home.
struct RowAccess {
    /// The libraries whose works the rows hold: those Home doesn't hide,
    /// or the one whose home it is.
    here: Access,
    /// All the profile sees, by which a work in them is judged, whichever
    /// rows it's in: a smart collection finds what its own page does
    /// (catalog.md#a-shows-watch-state), and a card says what it says
    /// elsewhere, of what's been watched and whether it plays
    /// (catalog.md#availability-and-wants).
    all: Access,
}

/// What Continue Watching holds, for one request: read by whichever asks
/// first.
#[derive(Default)]
struct Continued(tokio::sync::OnceCell<Vec<catalog::Continuing>>);

impl Continued {
    async fn read(
        &self,
        state: &AppState,
        profile: Uuid,
        access: &RowAccess,
    ) -> Result<&[catalog::Continuing], CatalogError> {
        let read = || state.catalog.continue_watching(&access.here, &access.all, profile, CONTINUE_AT_MOST);
        Ok(self.0.get_or_try_init(read).await?)
    }
}

/// `access` without the libraries the profile hides from its Home: their
/// rows, and Continue Watching's works found only in them, leave Home,
/// though they stay open to it (catalog.md#peoples-data).
fn without_hidden(libraries: &[catalog::ProfileLibrary], access: &Access) -> Access {
    if !libraries.iter().any(|l| l.hidden) {
        return access.clone();
    }
    let shown = libraries.iter().filter(|l| !l.hidden && access.sees_library(l.library.id)).map(|l| l.library.id);
    Access::new(Some(shown.collect()), access.rules().to_vec())
}

async fn home_features(
    state: &AppState,
    profile: Uuid,
    access: &RowAccess,
    arrivals: Vec<catalog::HomeArrival>,
) -> Result<Vec<HomeFeature>, CatalogError> {
    if arrivals.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<_> = arrivals.iter().map(|arrival| arrival.work).collect();
    let mut summaries = state.catalog.work_summaries(&access.all, &ids).await?;
    let works = ids.iter().filter_map(|id| summaries.remove(id)).collect();
    let mut items: HashMap<_, _> =
        cards(state, profile, &access.all, works, true).await?.into_iter().map(|work| (work.id, work)).collect();
    Ok(arrivals
        .into_iter()
        .filter_map(|arrival| {
            items.remove(&arrival.work).map(|work| HomeFeature {
                work,
                library: arrival.library,
                season: arrival.season,
            })
        })
        .collect())
}

/// Home's rows after Continue Watching, in order.
async fn rows(
    state: &AppState,
    language: Lang,
    profile: Uuid,
    access: &RowAccess,
    libraries: &[catalog::Library],
    beyond: bool,
    carousel: impl Future<Output = Vec<catalog::HomeArrival>>,
) -> Result<Vec<HomeRow>, CatalogError> {
    // Each row reads on its own, so they're read together, then put in
    // Home's order.
    let (because, coming, listed, pinned) = tokio::try_join!(
        async {
            let carousel: HashSet<Uuid> = carousel.await.into_iter().map(|a| a.work).collect();
            because_you_watched(state, language, profile, access, &carousel).await
        },
        coming_soon(state, language, profile, access),
        my_list(state, language, profile, access, beyond),
        pinned_rows(state, language, profile, access, libraries),
    )?;
    Ok([because, coming, listed].into_iter().flatten().chain(pinned).collect())
}

/// Continue Watching's row of `continuing`, none when nothing's part way
/// through.
async fn continue_watching(
    state: &AppState,
    language: Lang,
    profile: Uuid,
    access: &RowAccess,
    continuing: &[catalog::Continuing],
) -> Result<Option<HomeRow>, CatalogError> {
    let ids: Vec<Uuid> = continuing.iter().map(|c| c.work).collect();
    let mut found = state.catalog.work_summaries(&access.all, &ids).await?;
    let works = ids.iter().filter_map(|id| found.remove(id)).collect();
    let next: HashSet<Uuid> = continuing.iter().filter(|c| c.next).map(|c| c.work).collect();
    let items = cards_with(state, profile, &access.all, works, true, &next).await?;
    Ok((!items.is_empty()).then(|| HomeRow {
        kind: RowKind::ContinueWatching,
        title: language.t("rows.continueWatching"),
        items,
        ..HomeRow::default()
    }))
}

/// Home's My List: its newest works, then, for a profile shown them, its
/// titles that aren't here; none when it's empty.
async fn my_list(
    state: &AppState,
    language: Lang,
    profile: Uuid,
    access: &RowAccess,
    beyond: bool,
) -> Result<Option<HomeRow>, CatalogError> {
    let listed = state.catalog.my_list(&access.here, profile, None, MY_LIST_ON_HOME, false).await?;
    let listed: Vec<Uuid> = listed.items.iter().map(|w| w.id).collect();
    let items = crate::collections::in_order(state, profile, &access.all, &listed).await?;
    let room = usize::try_from(MY_LIST_ON_HOME).unwrap_or(usize::MAX).saturating_sub(items.len());
    let not_here: Vec<_> = if beyond && room > 0 {
        state.catalog.listed_titles(profile).await?.into_iter().take(room).map(crate::not_here::card).collect()
    } else {
        Vec::new()
    };
    Ok((!items.is_empty() || !not_here.is_empty()).then(|| HomeRow {
        kind: RowKind::MyList,
        title: language.t("rows.myList"),
        items,
        not_here,
        ..HomeRow::default()
    }))
}

/// Because you watched (catalog.md#because-you-watched-and-coming-soon):
/// what's like the title the profile finished last, without what Home's
/// carousel shows or what can't play now; none when nothing's left.
async fn because_you_watched(
    state: &AppState,
    language: Lang,
    profile: Uuid,
    access: &RowAccess,
    carousel: &HashSet<Uuid>,
) -> Result<Option<HomeRow>, CatalogError> {
    let Some(because) = state.catalog.because_you_watched(&access.here, &access.all, profile, carousel).await? else {
        return Ok(None);
    };
    let items = crate::collections::in_order(state, profile, &access.all, &because.works).await?;
    Ok((!items.is_empty()).then(|| HomeRow {
        kind: RowKind::BecauseYouWatched,
        title: language.t_with("rows.becauseYouWatched", &[("title", &because.title)]),
        items,
        from: Some(because.work),
        ..HomeRow::default()
    }))
}

/// Coming soon (catalog.md#because-you-watched-and-coming-soon): the next
/// episode of each show the profile follows, airing soon; none when none
/// does.
async fn coming_soon(
    state: &AppState,
    language: Lang,
    profile: Uuid,
    access: &RowAccess,
) -> Result<Option<HomeRow>, CatalogError> {
    let coming = state.catalog.coming_soon(&access.here, profile).await?;
    if coming.is_empty() {
        return Ok(None);
    }
    let shows: Vec<Uuid> = coming.iter().map(|c| c.show).collect();
    // Shows' cards with their backdrops: a card is 16:9, as Continue Watching's.
    let summaries = state.catalog.work_summaries(&access.all, &shows).await?.into_values().collect();
    let shows: HashMap<Uuid, WorkInfo> = crate::libraries::cards(state, profile, &access.all, summaries, true)
        .await?
        .into_iter()
        .map(|w| (w.id, w))
        .collect();
    let ids: Vec<Uuid> = coming.iter().map(|c| c.episode).collect();
    let mut stills = state.catalog.chosen_pictures(&ids, "thumb").await?;
    let episodes: Vec<ComingEpisodeCard> = coming
        .into_iter()
        .filter_map(|c| {
            Some(ComingEpisodeCard {
                id: c.episode,
                show: shows.get(&c.show)?.clone(),
                still: stills.remove(&c.episode).map(|p| PictureInfo::new(c.episode, p)),
                season: c.season,
                number: c.number,
                title: c.title,
                airs: c.airs,
            })
        })
        .collect();
    Ok((!episodes.is_empty()).then(|| HomeRow {
        kind: RowKind::ComingSoon,
        title: language.t("rows.comingSoon"),
        episodes,
        ..HomeRow::default()
    }))
}

/// The rows of the collections put on Home, as `access` sees them, in
/// their order: a built-in Recently Added left untouched is a row for each
/// library (in `libraries`' order, where the first of them is), and
/// collections of one name are one row, each work once, merged into the
/// order they share, else one collection's after the other's. A library of
/// a kind without built-in collections keeps a Recently Added row of its
/// own.
async fn pinned_rows(
    state: &AppState,
    language: Lang,
    profile: Uuid,
    access: &RowAccess,
    libraries: &[catalog::Library],
) -> Result<Vec<HomeRow>, CatalogError> {
    let kinds: HashMap<Uuid, &str> = libraries.iter().map(|l| (l.id, l.kind.as_str())).collect();
    let pinned: Vec<catalog::Collection> = state
        .catalog
        .row_collections(catalog::RowPlace::Home)
        .await?
        .into_iter()
        .filter(|c| kinds.contains_key(&c.library))
        .collect();
    let untouched = |c: &catalog::Collection| kinds.get(&c.library).is_some_and(|k| c.untouched_recently_added(k));
    let untouched_in: HashSet<Uuid> = pinned.iter().filter(|c| untouched(c)).map(|c| c.library).collect();
    let without_built_in = |l: &catalog::Library| !matches!(l.kind.as_str(), "movies" | "shows");
    let with_recent = libraries.iter().filter(|l| untouched_in.contains(&l.id) || without_built_in(l));
    let others: Vec<catalog::Collection> = pinned.iter().filter(|c| !untouched(c)).cloned().collect();
    let ((mut recent, read), mut works) = tokio::try_join!(
        recently_added(state, language, &access.all, with_recent),
        state.catalog.row_works(&access.all, profile, &others, ROW_AT_MOST),
    )?;
    let mut rows = Vec::new();
    let mut titles: HashSet<String> = HashSet::new();
    for collection in &pinned {
        if untouched(collection) {
            // All of them where the first is.
            rows.append(&mut recent);
            continue;
        }
        let title = crate::collections::title_of(collection, language);
        if !titles.insert(title.clone()) {
            continue;
        }
        let group: Vec<&catalog::Collection> =
            others.iter().filter(|c| crate::collections::title_of(c, language) == title).collect();
        let lists: Vec<Vec<catalog::RowWork>> = group.iter().map(|c| works.remove(&c.id).unwrap_or_default()).collect();
        // Merged into the order they share, when they share one
        // (catalog.md#pinned-rows); else one collection after the other.
        let order = group.first().and_then(|c| c.shared_order());
        let mut ids: Vec<Uuid> = match order.filter(|o| group.iter().all(|c| c.shared_order().as_ref() == Some(o))) {
            Some((_, descending)) if group.len() > 1 => catalog::merge_in_order(&lists, descending),
            _ => {
                let mut ids = Vec::new();
                for work in lists.into_iter().flatten() {
                    if !ids.contains(&work.id) {
                        ids.push(work.id);
                    }
                }
                ids
            }
        };
        ids.truncate(ROW_AT_MOST as usize);
        let row = HomeRow {
            kind: RowKind::Collection,
            title,
            library: (group.len() == 1).then_some(collection.library),
            collection: Some(collection.id),
            ..HomeRow::default()
        };
        rows.push((row, ids));
    }
    rows.append(&mut recent);
    with_cards(state, profile, access, rows, read).await
}

/// Each of `libraries`' Recently Added rows, in order, with its works; and
/// those works, as read.
async fn recently_added(
    state: &AppState,
    language: Lang,
    access: &Access,
    libraries: impl Iterator<Item = &catalog::Library>,
) -> Result<(Vec<(HomeRow, Vec<Uuid>)>, HashMap<Uuid, WorkSummary>), CatalogError> {
    let mut rows = Vec::new();
    let mut read = HashMap::new();
    for library in libraries {
        let works = state.catalog.recently_added(access, library.id, ROW_AT_MOST).await?;
        let row = HomeRow {
            kind: RowKind::RecentlyAdded,
            title: language.t_with("rows.recentlyAddedIn", &[("library", &library.name)]),
            library: Some(library.id),
            ..HomeRow::default()
        };
        rows.push((row, works.iter().map(|w| w.id).collect()));
        read.extend(works.into_iter().map(|w| (w.id, w)));
    }
    Ok((rows, read))
}

/// `rows` with the cards of their works, in each one's order, without those
/// left empty. Every row's cards are read together, each work once however
/// many rows show it; `read` are the works already read.
async fn with_cards(
    state: &AppState,
    profile: Uuid,
    access: &RowAccess,
    rows: Vec<(HomeRow, Vec<Uuid>)>,
    mut read: HashMap<Uuid, WorkSummary>,
) -> Result<Vec<HomeRow>, CatalogError> {
    let unread: HashSet<Uuid> =
        rows.iter().flat_map(|(_, works)| works).copied().filter(|id| !read.contains_key(id)).collect();
    if !unread.is_empty() {
        let unread: Vec<Uuid> = unread.into_iter().collect();
        read.extend(state.catalog.work_summaries(&access.all, &unread).await?);
    }
    if read.is_empty() {
        return Ok(Vec::new());
    }
    let cards = cards(state, profile, &access.all, read.into_values().collect(), false).await?;
    let cards: HashMap<Uuid, WorkInfo> = cards.into_iter().map(|card| (card.id, card)).collect();
    let filled = rows.into_iter().map(|(row, works)| {
        let items = works.iter().filter_map(|id| cards.get(id).cloned()).collect();
        HomeRow { items, ..row }
    });
    Ok(filled.filter(|row| !row.items.is_empty()).collect())
}

/// A library's home for the signed-in profile (catalog.md#home-and-rows):
/// Continue Watching for that library, then the collections put on its
/// home, in their order. Rows with nothing in them are left out.
#[utoipa::path(
    get,
    path = "/libraries/{id}/home",
    operation_id = "get_library_home",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The library's id")),
    responses(
        (status = 200, description = "The library's rows", body = Home),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such library", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn library_home(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(library)) = id else { return ApiError::not_found().into_response() };
    let effective = take!(crate::profile_limits::effective_in(&state, &viewer, library).await);
    let detail = match state.catalog.library(library).await {
        Ok(Some(detail)) => detail,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    let here = Access::new(Some(vec![library]), effective.access.rules().to_vec());
    let access = RowAccess { here, all: effective.access };
    match library_rows(&state, language, viewer.profile, &access, &detail.library).await {
        Ok(rows) => Json(Home { rows, featured: Vec::new(), moving_in: None }).into_response(),
        Err(err) => internal(&err),
    }
}

/// A library's rows: Continue Watching and its pinned collections, read
/// together, then put in order.
async fn library_rows(
    state: &AppState,
    language: Lang,
    profile: Uuid,
    access: &RowAccess,
    library: &catalog::Library,
) -> Result<Vec<HomeRow>, CatalogError> {
    let continuing = async {
        if !matches!(library.kind.as_str(), "movies" | "shows" | "videos") {
            return Ok(None);
        }
        let continuing = state.catalog.continue_watching(&access.here, &access.all, profile, CONTINUE_AT_MOST).await?;
        let row = continue_watching(state, language, profile, access, &continuing).await?;
        Ok(row.map(|row| HomeRow { library: Some(library.id), ..row }))
    };
    let (continuing, pinned) =
        tokio::try_join!(continuing, library_pinned_rows(state, language, profile, access, library))?;
    Ok(continuing.into_iter().chain(pinned).collect())
}

/// The rows of the collections put on `library`'s home, in their order.
async fn library_pinned_rows(
    state: &AppState,
    language: Lang,
    profile: Uuid,
    access: &RowAccess,
    library: &catalog::Library,
) -> Result<Vec<HomeRow>, CatalogError> {
    let pinned = state.catalog.row_collections(catalog::RowPlace::Library(library.id)).await?;
    let mut works = state.catalog.row_works(&access.all, profile, &pinned, ROW_AT_MOST).await?;
    let rows = pinned.iter().map(|collection| {
        let row = HomeRow {
            kind: RowKind::Collection,
            title: crate::collections::title_of(collection, language),
            library: Some(library.id),
            collection: Some(collection.id),
            ..HomeRow::default()
        };
        let works = works.remove(&collection.id).unwrap_or_default();
        (row, works.into_iter().map(|work| work.id).collect())
    });
    with_cards(state, profile, access, rows.collect(), HashMap::new()).await
}

/// A work, as its page shows it.
#[derive(Serialize, ToSchema)]
pub(crate) struct WorkDetail {
    id: Uuid,
    /// `movie`, `show`, `artist`, `book`, `podcast` or `video_group`.
    kind: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<i64>,
    /// Its title in its own language, once matched.
    #[serde(skip_serializing_if = "Option::is_none")]
    original_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    /// Its release, `YYYY-MM-DD`, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    date: Option<String>,
    /// Its genres, in the provider's order.
    genres: Vec<String>,
    /// What its page shows below its hero.
    #[serde(flatten)]
    page: PageFactsInfo,
    /// Its labels: for administrators and accounts' main profiles only,
    /// and empty for everyone else.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    labels: Vec<String>,
    /// Its age rating (`PG-13`) in the library's country, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    content_rating: Option<String>,
    /// Its providers' ids, by provider and then value.
    ids: Vec<ProviderId>,
    /// Who's in it and who made it: cast in order, then crew by role. A
    /// person with several jobs has a credit for each.
    credits: Vec<CreditInfo>,
    /// `provider` once matched online, `unidentified` while it's titled
    /// as its files' names say, or `owners_own`.
    origin: String,
    /// Whether one of its copies plays now.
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
    /// An episode's show, and its season and number there: where its row
    /// is on the show's page.
    #[serde(skip_serializing_if = "Option::is_none")]
    show: Option<EpisodeShow>,
    /// Whether the profile has watched it.
    watched: bool,
    /// Where the profile may resume it, if anywhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    resume: Option<ResumeInfo>,
    /// Its place from before it was marked watched, held: marking it
    /// unwatched makes it `resume` again.
    #[serde(skip_serializing_if = "Option::is_none")]
    held: Option<ResumeInfo>,
    /// How long it runs: its newest copy's duration that's known.
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    /// Whether it's in the profile's My List. Only a work at the top of
    /// its tree (a movie, a show) can be.
    in_my_list: bool,
    /// On shows, whether the signed-in profile follows this show.
    #[serde(skip_serializing_if = "Option::is_none")]
    following: Option<bool>,
    /// Whether My List can hold it: a work at the top of its tree, not an
    /// extra (catalog.md#peoples-data).
    listable: bool,
    /// The profile's own rating, 1 to 10 (shown as five stars, halves
    /// allowed); null when it hasn't rated it.
    rating: Option<i64>,
    /// Its copies, newest first.
    copies: Vec<CopyInfo>,
    /// What its copies hold, summed up: its page's Picture and sound.
    formats: FormatsInfo,
    /// The sizes a converted download of it can be made at, the largest
    /// first, `original` before the ladder's: none where none of its
    /// copies can be downloaded.
    downloads: Vec<DownloadSizeInfo>,
    /// The same with languages asked for, where any size then comes of
    /// another copy, or can't be made: each audio alone, then with the
    /// subtitles that change it again. What isn't listed changes nothing: an
    /// audio with subtitles that aren't is as that audio alone, and an audio
    /// that isn't, as none.
    downloads_for: Vec<DownloadLanguagesInfo>,
}

/// A size a work's download can be made at (playback.md#converted-downloads).
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadSizeInfo {
    size: DownloadSize,
    /// The copy it's made of, where the request names none.
    copy: Uuid,
    /// Its bitrate, picture and sound, in kbit/s: its file's size is about
    /// this for as long as the work runs.
    kbps: u32,
}

impl From<playback::downloads::SizeOffered> for DownloadSizeInfo {
    fn from(offered: playback::downloads::SizeOffered) -> Self {
        Self { size: DownloadSize::of(offered.size), copy: offered.copy, kbps: offered.kbps }
    }
}

/// The sizes a work's download can be made at in languages asked for
/// (playback.md#converted-downloads).
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadLanguagesInfo {
    /// The audio's, as one of the copies' tracks names it; null with none
    /// asked for.
    audio: Option<String>,
    /// The subtitles', as one of the copies' `download_subtitles` names
    /// them: the same with any one of these. Empty with none asked for.
    subtitles: Vec<String>,
    /// As the work's `downloads`.
    downloads: Vec<DownloadSizeInfo>,
}

impl From<playback::downloads::OfferedIn> for DownloadLanguagesInfo {
    fn from(offered: playback::downloads::OfferedIn) -> Self {
        Self {
            audio: offered.audio,
            subtitles: offered.subtitles,
            downloads: offered.sizes.into_iter().map(Into::into).collect(),
        }
    }
}

/// Subtitles a download of a copy can ask for.
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadSubtitlesInfo {
    /// As the file names it (`eng`, `fre`…).
    language: String,
    /// Pictures, drawn into the download's own: it can't be the `original`
    /// size with them.
    burned: bool,
}

/// The subtitles a download has unless others are asked for, over one audio.
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadUsualInfo {
    /// The audio's language as asked for, one of the copy's tracks'; null
    /// with none asked for.
    audio: Option<String>,
    subtitles: UsualSubtitlesInfo,
}

impl From<playback::offered::DownloadUsual> for DownloadUsualInfo {
    fn from(usual: playback::offered::DownloadUsual) -> Self {
        Self { audio: usual.audio, subtitles: usual.subtitles.into() }
    }
}

/// Subtitles a download has with none asked for.
#[derive(Serialize, ToSchema)]
pub(crate) struct UsualSubtitlesInfo {
    /// As the file names it (`eng`, `fre`…); null when undetermined.
    language: Option<String>,
    /// Forced ones: only the lines in another language than the audio's.
    forced: bool,
    /// Pictures, drawn into the download's own: it can't be the `original`
    /// size with them.
    burned: bool,
}

impl From<playback::offered::UsualSubtitles> for UsualSubtitlesInfo {
    fn from(usual: playback::offered::UsualSubtitles) -> Self {
        Self { language: usual.language, forced: usual.forced, burned: usual.burned }
    }
}

/// What a work's or a show's page shows below its hero (catalog.md#fields).
#[derive(Serialize, ToSchema)]
pub(crate) struct PageFactsInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    tagline: Option<String>,
    /// Its studios, or a show's networks, in the provider's order.
    studios: Vec<String>,
    /// The countries it was made in, as ISO 3166 codes (`US`), in the
    /// provider's order.
    countries: Vec<String>,
    /// The language it was made in, as a code (`en`, `ja`), once matched:
    /// an episode's or extra's is its show's or film's.
    #[serde(skip_serializing_if = "Option::is_none")]
    original_language: Option<String>,
    /// Its provider's audience rating, 0 to 10, once matched (none from no
    /// votes, catalog.md#fields): what a page shows as an outside score,
    /// naming `audience_provider`.
    #[serde(skip_serializing_if = "Option::is_none")]
    audience_rating: Option<f64>,
    /// How many votes `audience_rating` is from, when the provider says.
    #[serde(skip_serializing_if = "Option::is_none")]
    audience_votes: Option<i64>,
    /// The provider the audience rating is from: `tmdb`.
    #[serde(skip_serializing_if = "Option::is_none")]
    audience_provider: Option<String>,
}

impl PageFactsInfo {
    pub(crate) fn new(mut facts: catalog::PageFacts, library: Option<&catalog::LibraryOf>) -> Self {
        // TMDB uses Norwegian for Bokmål. Give the page the same code
        // as its library for that language, leaving Nynorsk distinct.
        if facts.original_language.as_deref() == Some("no")
            && let Some(library) = library
            && playback::language::normalized(&library.language).as_deref() == Some("nor-nob")
        {
            facts.original_language = Some("nb".to_owned());
        }
        Self {
            tagline: facts.tagline,
            studios: facts.studios,
            countries: facts.countries,
            original_language: facts.original_language,
            audience_rating: facts.audience_rating,
            audience_votes: facts.audience_votes,
            audience_provider: facts.audience_provider,
        }
    }
}

/// A library a work is in.
#[derive(Serialize, ToSchema)]
pub(crate) struct WorkLibrary {
    id: Uuid,
    name: String,
    kind: String,
    /// The language its metadata is fetched in, BCP 47 (`en`, `pt-BR`):
    /// a page's Original language is said when the work's isn't this.
    language: String,
}

impl From<catalog::LibraryOf> for WorkLibrary {
    fn from(library: catalog::LibraryOf) -> Self {
        Self { id: library.id, name: library.name, kind: library.kind, language: library.language }
    }
}

/// What copies hold, each different picture and sound once: a work's
/// own copies', or a show's episodes' copies' in the libraries the profile
/// sees. Its page's Picture and sound (web.md#a-works-page).
#[derive(Serialize, ToSchema, Default, Debug, PartialEq, Eq)]
pub(crate) struct FormatsInfo {
    /// Their pictures' sizes and dynamic ranges, as read.
    pictures: Vec<PictureFormatInfo>,
    /// Their main audio's languages and channels: neither commentary nor
    /// an audio description. The original first (what the file marks, else
    /// what's in the work's original language), then what plays by
    /// default; then a work's copies newest first, each by place in the
    /// file, and a show's by place in the file, the newest copy's first.
    audio: Vec<AudioFormatInfo>,
    /// Whether any has an audio description.
    audio_description: bool,
}

/// A copy's picture: its size and dynamic range.
#[derive(Serialize, ToSchema, Debug, PartialEq, Eq)]
pub(crate) struct PictureFormatInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<i64>,
    /// `sdr`, `hdr10`, `hdr10plus`, `hlg` or `dolby_vision`, once read.
    #[serde(skip_serializing_if = "Option::is_none")]
    dynamic_range: Option<String>,
}

impl From<&playback::offered::Offer> for PictureFormatInfo {
    fn from(offer: &playback::offered::Offer) -> Self {
        Self { width: offer.width, height: offer.height, dynamic_range: offer.dynamic_range.clone() }
    }
}

impl From<catalog::PictureFormat> for PictureFormatInfo {
    fn from(picture: catalog::PictureFormat) -> Self {
        Self { width: picture.width, height: picture.height, dynamic_range: picture.dynamic_range }
    }
}

/// A main audio track's language and channels.
#[derive(Serialize, ToSchema, Debug, PartialEq, Eq)]
pub(crate) struct AudioFormatInfo {
    /// As the file names it (`eng`, `fre`…); null when undetermined.
    language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channels: Option<i64>,
}

impl FormatsInfo {
    /// `pictures` and `tracks` summed up: each picture that says anything
    /// once, in the order given; each main track's language and channels
    /// once, the main language first (the original, then what plays by
    /// default, then in the order given); and whether any
    /// track is an audio description.
    fn of<'a>(
        pictures: impl IntoIterator<Item = PictureFormatInfo>,
        tracks: impl IntoIterator<Item = &'a playback::offered::AudioTrack>,
    ) -> Self {
        let mut tracks: Vec<_> = tracks.into_iter().collect();
        tracks.sort_by_key(|t| (!t.original, !t.default));
        let mut info = Self::default();
        for picture in pictures {
            let read = picture.width.is_some() || picture.height.is_some() || picture.dynamic_range.is_some();
            if read && !info.pictures.contains(&picture) {
                info.pictures.push(picture);
            }
        }
        for track in tracks {
            if track.audio_description {
                info.audio_description = true;
            } else if !track.commentary {
                let audio = AudioFormatInfo { language: track.language.clone(), channels: track.channels };
                if !info.audio.contains(&audio) {
                    info.audio.push(audio);
                }
            }
        }
        info
    }

    /// A work's copies', newest first, each track as the copy offers it.
    fn of_copies(offers: &[playback::offered::Offer]) -> Self {
        Self::of(offers.iter().map(PictureFormatInfo::from), offers.iter().flat_map(|o| &o.audio))
    }

    /// A show's ([`catalog::Catalog::show_formats`]): each audio stream
    /// read as a copy's own are ([`playback::offered::audio_track`]), as
    /// original where its file marks none and it's in the show's
    /// `original_language` ([`playback::original::in_original_language`]),
    /// by their place in the file. A stream that isn't read as one is left
    /// out.
    pub(crate) fn of_show(formats: catalog::ShowFormats, original_language: Option<&str>) -> Self {
        let mut streams: Vec<transcoder_api::MediaStream> = formats
            .audio
            .iter()
            .filter_map(|audio| {
                let mut s: transcoder_api::MediaStream = serde_json::from_str(&audio.stream).ok()?;
                if !audio.file_marks {
                    s.original = playback::original::in_original_language(&s, original_language);
                }
                Some(s)
            })
            .collect();
        streams.sort_by_key(|s| s.index);
        let tracks: Vec<_> = streams.iter().map(playback::offered::audio_track).collect();
        Self::of(formats.pictures.into_iter().map(PictureFormatInfo::from), &tracks)
    }
}

/// A copy of a work, with what it offers to choose before it plays.
#[derive(Serialize, ToSchema)]
pub(crate) struct CopyInfo {
    /// What a play request's `copy` names.
    id: Uuid,
    /// Its edition (`Director's Cut`), if it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    edition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    /// Whether it plays now: every file of it there, and readable.
    available: bool,
    /// Why it doesn't play now, when it doesn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    unavailable: Option<Unavailable>,
    /// Its picture's size, once known.
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<i64>,
    /// `sdr`, `hdr10`, `hdr10plus`, `hlg` or `dolby_vision`, once read.
    #[serde(skip_serializing_if = "Option::is_none")]
    dynamic_range: Option<String>,
    /// Its video's codec, FFprobe's name (`h264`, `hevc`), once read: a
    /// player that fails to decode it as it is asks again without it.
    #[serde(skip_serializing_if = "Option::is_none")]
    video_codec: Option<String>,
    /// Its video's bitrate, in kbit/s, where a download can copy the video
    /// as it is (the `original` size): one file, H.264 in 8 bits, SDR. Not
    /// with a picture subtitle, which would be burned in
    /// (`download_subtitles`).
    #[serde(skip_serializing_if = "Option::is_none")]
    original_kbps: Option<u32>,
    /// The languages a download of it can ask subtitles in: those in the
    /// file, once read.
    download_subtitles: Vec<DownloadSubtitlesInfo>,
    /// The subtitles a download has unless others are asked for: with no
    /// audio asked for, and over each language of its audio. None listed for
    /// an audio, none come with it.
    download_usual: Vec<DownloadUsualInfo>,
    /// Its audio tracks; none until it's read.
    audio_tracks: Vec<AudioTrackInfo>,
    /// Its subtitle tracks, in the file and beside it.
    subtitle_tracks: Vec<SubtitleTrackInfo>,
    /// The audio that plays unless another is asked for, by stream index:
    /// of the profile's audio language (playback.md#audio), else the
    /// file's default; where the device plays it (one that can't may get
    /// another of its language as it plays).
    #[serde(skip_serializing_if = "Option::is_none")]
    audio: Option<i64>,
    /// The subtitles that show unless others are asked for: the profile's
    /// choice for the work, else its subtitle setting, else the file's
    /// flags. Null for none.
    subtitles: Option<i64>,
    /// Its files, in the order it plays them: for administrators only,
    /// and empty for everyone else.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    files: Vec<FileInfo>,
}

/// Why a copy or a file can't play now.
#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Unavailable {
    /// A scan found its file gone from its folder, which is online: it
    /// won't play when anything comes back. Such files show only while
    /// their folder's scan holds them, so many being missing at once
    /// (scanning.md#finding-changes); otherwise their copies are hidden.
    Missing,
    /// Its folder can't be reached now: it plays again when that's back.
    Offline,
}

impl From<catalog::Unplayable> for Unavailable {
    fn from(why: catalog::Unplayable) -> Self {
        match why {
            catalog::Unplayable::Missing => Self::Missing,
            catalog::Unplayable::Offline => Self::Offline,
        }
    }
}

/// A file of a copy, as Copies and files shows it to administrators.
#[derive(Serialize, ToSchema)]
pub(crate) struct FileInfo {
    /// Where it is: its location's root and its path there.
    path: String,
    /// Bytes.
    size: i64,
    /// Whether it can be read now: its location reachable, the file there.
    available: bool,
    /// Why it can't be read now, when it can't.
    #[serde(skip_serializing_if = "Option::is_none")]
    unavailable: Option<Unavailable>,
    /// As the probe read it: `matroska`, `mp4`…
    #[serde(skip_serializing_if = "Option::is_none")]
    container: Option<String>,
    /// Its video's codec, as FFprobe names it, once probed.
    #[serde(skip_serializing_if = "Option::is_none")]
    video_codec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<i64>,
    /// Bits a second, once probed.
    #[serde(skip_serializing_if = "Option::is_none")]
    bit_rate: Option<i64>,
}

/// An audio track of a copy.
#[derive(Serialize, ToSchema)]
pub(crate) struct AudioTrackInfo {
    /// Its stream index: what a play request's `audio` names.
    id: i64,
    /// FFprobe's name: `aac`, `ac3`, `eac3`, `truehd`, `dts`…
    codec: String,
    /// As the file names it (`eng`, `fre`…); null when undetermined.
    language: Option<String>,
    title: Option<String>,
    channels: Option<i64>,
    /// The file marks it to play.
    default: bool,
    /// It describes the picture for people who can't see it: as the file
    /// marks it, else as its title says.
    audio_description: bool,
    /// Commentary: as the file marks it, else as its title says.
    commentary: bool,
    /// For the deaf and hard of hearing (clearer dialogue): as the file
    /// marks it, else as its title says.
    hearing_impaired: bool,
    /// It's the work's original sound: the file marks it so, or marks none
    /// and it's the main sound in the work's original language (a show's,
    /// for an episode; playback.md#audio).
    original: bool,
    /// The marks its label names after its language and title, in order:
    /// `audio_description`, `commentary`, `hearing_impaired`, `original`,
    /// each it has that its title doesn't already say ("Commentary with
    /// the director" names no `commentary`; web.md#the-player).
    label_marks: Vec<crate::play::TrackMark>,
}

/// A work with its copies, and the profile's place in it.
#[utoipa::path(
    get,
    path = "/works/{id}",
    operation_id = "get_work",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    responses(
        (status = 200, description = "The work", body = WorkDetail),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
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
    match detail(&state, viewer.profile, viewer.admin, labels, &effective.access, id).await {
        Ok(Some(detail)) => {
            // Opened: its seek previews are made now, so they're likely
            // there by the time it plays (scanning.md#seek-previews).
            tokio::spawn({
                let state = state.clone();
                async move { crate::background::opened(&state, id).await }
            });
            Json(detail).into_response()
        }
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

/// The work as `profile` sees it: `None` when it doesn't (as if there were
/// no such work), with only the copies in libraries it sees.
async fn detail(
    state: &AppState,
    profile: Uuid,
    admin: bool,
    with_labels: bool,
    access: &Access,
    id: Uuid,
) -> Result<Option<WorkDetail>, CatalogError> {
    let catalog = &state.catalog;
    let Some(work) = catalog.work_to_play(access, id).await? else {
        return Ok(None);
    };
    let Some(facts) = catalog.work_facts(&[id]).await?.remove(&id) else {
        return Ok(None);
    };
    let page = catalog.page_facts(id).await?.unwrap_or_default();
    let data = catalog.people_data(profile, &[id]).await?.remove(&id).unwrap_or_default();
    let settings = catalog.tracks_wanted(profile).await;
    let subtitles = playback::subtitles::wanted(catalog, profile, id, settings.subtitles).await;
    let audio_languages = settings.audio.languages(work.original_language.as_deref());
    let library = catalog.libraries_of(access, id).await?.into_iter().next();
    let labels = if with_labels { catalog.work_labels(id).await? } else { Vec::new() };
    let original = work.original_language.as_deref();
    let offers: Vec<_> =
        work.copies.iter().map(|copy| playback::offered::offer(copy, &subtitles, &audio_languages, original)).collect();
    let formats = FormatsInfo::of_copies(&offers);
    let downloads = match state.downloads.get() {
        Some(downloads) => downloads.offered(&work, &audio_languages).await?,
        None => playback::downloads::Offered::default(),
    };
    let copies: Vec<CopyInfo> = work
        .copies
        .iter()
        .zip(offers)
        .map(|(copy, offer)| CopyInfo {
            id: copy.id,
            edition: copy.edition.clone(),
            duration_ms: copy.duration,
            available: copy.reachable(),
            unavailable: copy.unplayable().map(Into::into),
            width: offer.width,
            height: offer.height,
            dynamic_range: offer.dynamic_range,
            video_codec: offer.video_codec,
            original_kbps: offer.original_kbps,
            download_subtitles: offer
                .download_subtitles
                .into_iter()
                .map(|s| DownloadSubtitlesInfo { language: s.language, burned: s.burned })
                .collect(),
            download_usual: offer.download_usual.into_iter().map(DownloadUsualInfo::from).collect(),
            audio_tracks: offer
                .audio
                .into_iter()
                .map(|a| AudioTrackInfo {
                    id: a.index,
                    codec: a.codec,
                    language: a.language,
                    title: a.title,
                    channels: a.channels,
                    default: a.default,
                    audio_description: a.audio_description,
                    commentary: a.commentary,
                    hearing_impaired: a.hearing_impaired,
                    original: a.original,
                    label_marks: a.label_marks.into_iter().map(Into::into).collect(),
                })
                .collect(),
            subtitle_tracks: offer.subtitles.iter().map(SubtitleTrackInfo::from).collect(),
            audio: offer.audio_plays,
            subtitles: offer.subtitles_show,
            files: if admin { copy.parts.iter().map(file_info).collect() } else { Vec::new() },
        })
        .collect();
    let credits = catalog.credits(id).await?.into_iter().map(CreditInfo::from).collect();
    let show = if work.kind == "episode" {
        catalog.episode_places(access, &[id]).await?.remove(&id).map(EpisodeShow::from)
    } else {
        None
    };
    let (logo, logo_tone) = logo_of(catalog, id).await?;
    Ok(Some(WorkDetail {
        following: if work.kind == "show" { Some(catalog.follows_show(profile, id).await?) } else { None },
        id: work.id,
        kind: work.kind,
        title: work.title,
        year: work.year,
        original_title: facts.original_title,
        summary: facts.summary,
        date: facts.date,
        genres: facts.genres,
        page: PageFactsInfo::new(page, library.as_ref()),
        labels,
        content_rating: facts.content_rating,
        ids: facts.ids.into_iter().map(|(provider, value)| ProviderId { provider, value }).collect(),
        credits,
        origin: facts.origin,
        available: copies.iter().any(|c| c.available),
        poster: catalog.chosen_picture(id, "poster").await?.map(|p| PictureInfo::new(id, p)),
        backdrop: catalog.chosen_picture(id, "backdrop").await?.map(|p| PictureInfo::new(id, p)),
        logo,
        logo_tone,
        library: library.map(WorkLibrary::from),
        show,
        watched: data.watched,
        resume: data.resume.map(ResumeInfo::from),
        held: data.held.map(ResumeInfo::from),
        duration_ms: work.copies.iter().find_map(|c| c.duration),
        in_my_list: data.listed.is_some(),
        listable: catalog.listable(&[id]).await?.contains(&id),
        rating: data.rating,
        copies,
        formats,
        downloads: downloads.sizes.into_iter().map(Into::into).collect(),
        downloads_for: downloads.languages.into_iter().map(Into::into).collect(),
    }))
}

/// A part's file, as administrators see it, with what its probe says of
/// its video.
fn file_info(part: &catalog::PartToPlay) -> FileInfo {
    let probe = part.probe.as_deref().and_then(|p| serde_json::from_str::<serde_json::Value>(p).ok());
    let video = probe.as_ref().and_then(|p| {
        p.get("streams")?.as_array()?.iter().find(|s| s.get("kind").and_then(|k| k.as_str()) == Some("video")).cloned()
    });
    FileInfo {
        path: crate::needs_match::whole_path(&part.root, &part.path),
        size: part.size,
        available: part.reachable,
        unavailable: part.unplayable().map(Into::into),
        container: part.container.clone(),
        video_codec: video.as_ref().and_then(|v| v.get("codec")?.as_str().map(str::to_owned)),
        width: part.width,
        height: part.height,
        bit_rate: probe.as_ref().and_then(|p| p.get("bitrate")?.as_i64()),
    }
}

pub(crate) fn internal(err: &CatalogError) -> Response {
    internal_error!("errors.catalogUnreadable", "the catalog can't be read: {err}")
}

#[cfg(test)]
mod tests {
    use playback::offered::{AudioTrack, Offer};

    use super::*;

    fn track(index: i64, language: &str, channels: i64) -> AudioTrack {
        AudioTrack {
            index,
            codec: "aac".into(),
            language: Some(language.into()),
            title: None,
            channels: Some(channels),
            default: false,
            audio_description: false,
            commentary: false,
            hearing_impaired: false,
            original: false,
            label_marks: Vec::new(),
        }
    }

    fn copy(width: i64, height: i64, range: &str, audio: Vec<AudioTrack>) -> Offer {
        Offer { width: Some(width), height: Some(height), dynamic_range: Some(range.into()), audio, ..Offer::default() }
    }

    fn picture(width: i64, height: i64, range: &str) -> PictureFormatInfo {
        PictureFormatInfo { width: Some(width), height: Some(height), dynamic_range: Some(range.into()) }
    }

    fn sound(language: &str, channels: i64) -> AudioFormatInfo {
        AudioFormatInfo { language: Some(language.into()), channels: Some(channels) }
    }

    #[test]
    fn a_films_copies_give_each_picture_and_main_audio_once() {
        // A 1080p copy in English 5.1, and a 4K HDR one in English 5.1 and
        // French, described, with a German commentary.
        let hd = copy(1920, 800, "sdr", vec![track(1, "en", 6)]);
        let described = AudioTrack { audio_description: true, ..track(3, "en", 2) };
        let commentary = AudioTrack { commentary: true, title: Some("Director".into()), ..track(4, "de", 2) };
        let uhd = copy(3840, 1600, "hdr10", vec![track(1, "en", 6), track(2, "fre", 2), described, commentary]);
        let formats = FormatsInfo::of_copies(&[hd, uhd]);
        assert_eq!(formats.pictures, [picture(1920, 800, "sdr"), picture(3840, 1600, "hdr10")], "each copy's");
        assert_eq!(formats.audio, [sound("en", 6), sound("fre", 2)], "English once, and not the commentary");
        assert!(formats.audio_description);
    }

    #[test]
    fn a_films_audio_leads_with_the_original_then_the_default_then_the_files() {
        // A French original second in the newest copy, after an English
        // dub; the older copy's German plays by default.
        let original = AudioTrack { original: true, ..track(2, "fr", 6) };
        let default = AudioTrack { default: true, ..track(3, "de", 2) };
        let formats = FormatsInfo::of_copies(&[
            copy(1920, 1080, "sdr", vec![track(1, "en", 6), original]),
            copy(1920, 1080, "sdr", vec![track(1, "ja", 2), track(2, "en", 2), default]),
        ]);
        assert_eq!(formats.pictures, [picture(1920, 1080, "sdr")], "alike pictures once");
        assert_eq!(
            formats.audio,
            [sound("fr", 6), sound("de", 2), sound("en", 6), sound("ja", 2), sound("en", 2)],
            "the original, the default, then by place in the file, newest copy first"
        );
        assert!(!formats.audio_description);
    }

    #[test]
    fn a_films_newest_copy_leads_whatever_its_streams_are_numbered() {
        // The newest copy's audio is after a cover picture; the older's is
        // first. Neither is marked: the newest copy's still lead.
        let formats = FormatsInfo::of_copies(&[
            copy(1920, 1080, "sdr", vec![track(2, "en", 6), track(3, "fr", 6)]),
            copy(1920, 1080, "sdr", vec![track(1, "ja", 2)]),
        ]);
        assert_eq!(formats.audio, [sound("en", 6), sound("fr", 6), sound("ja", 2)]);
    }

    #[test]
    fn a_shows_unmarked_files_lead_with_its_original_language() {
        let stream =
            |index: i64, language: &str, channels: i64, (default, original): (bool, bool), file_marks: bool| {
                let stream = serde_json::json!({
                    "index": index, "kind": "audio", "codec": "", "language": language, "channels": channels,
                    "default": default, "original": original,
                });
                catalog::ShowAudio { stream: stream.to_string(), file_marks }
            };
        // One episode's English stereo dub plays by default before its
        // French; the other's file marks its English 5.1 original, so its
        // French 5.1 isn't.
        let formats = |original_language| {
            let audio = vec![
                stream(1, "eng", 2, (true, false), false),
                stream(2, "fre", 2, (false, false), false),
                stream(1, "eng", 6, (false, true), true),
                stream(2, "fre", 6, (false, false), true),
            ];
            FormatsInfo::of_show(catalog::ShowFormats { pictures: Vec::new(), audio }, original_language).audio
        };
        let originals = [sound("eng", 6), sound("fre", 2), sound("eng", 2), sound("fre", 6)];
        assert_eq!(formats(Some("fr")), originals, "the marked English, then the unmarked file's French");
        let marked = [sound("eng", 6), sound("eng", 2), sound("fre", 2), sound("fre", 6)];
        assert_eq!(formats(None), marked, "only the marks");
    }

    #[test]
    fn a_copy_not_yet_read_adds_nothing() {
        let unread = Offer::default();
        let undetermined = AudioTrack { language: None, ..track(1, "en", 2) };
        let formats = FormatsInfo::of_copies(&[unread, copy(1280, 720, "sdr", vec![undetermined])]);
        assert_eq!(formats.pictures, [picture(1280, 720, "sdr")]);
        assert_eq!(formats.audio, [AudioFormatInfo { language: None, channels: Some(2) }], "its channels still count");
        assert_eq!(FormatsInfo::of_copies(&[]), FormatsInfo::default());
    }
}
