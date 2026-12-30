//! The playback queue's routes ([playback.md](../../../specs/playback.md#the-queue)):
//! a session's queue, shown and changed by its own profile, and cleared or
//! thinned by an administrator who sees the session in Activity. The queue is `playback`'s; these routes
//! decide who's asking and translate.

use std::collections::HashSet;

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use i18n::Text;
use playback::{At, Changer, EntryKind, HeldBy, Place, QueueError, QueueKind, QueueView, SourceKind, TakenOut};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::language::Lang;
use crate::{AppState, Viewer};

/// A session's queue, as its profile sees it.
#[derive(Serialize, ToSchema)]
pub(crate) struct QueueAnswer {
    /// The playback session whose queue it is.
    session: Uuid,
    /// Goes up with each change: a client asks again when it moves.
    version: u64,
    kind: QueueKindName,
    /// What plays now.
    now: Option<EntryAnswer>,
    /// Up next: the titles added by hand, and those of a list shuffled or in
    /// another order than its own, in the order they play.
    next: Vec<EntryAnswer>,
    /// What the session was started from, and its next three.
    source: Option<SourceAnswer>,
    /// `app`: a Jellyfin app's own queue, shown as it reports it and read
    /// only.
    held_by: HeldByName,
    /// The session's profile's autoplay.
    autoplay: bool,
}

/// What a queue holds: films and episodes, or music.
#[derive(Serialize, ToSchema, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QueueKindName {
    Video,
    Audio,
}

#[derive(Serialize, ToSchema, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum HeldByName {
    Server,
    App,
}

#[derive(Serialize, ToSchema, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EntryKindName {
    Film,
    Episode,
    Track,
}

/// A title in a queue.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub(crate) struct EntryAnswer {
    /// The entry's own id: moves and removals name it.
    id: Uuid,
    work: Uuid,
    kind: EntryKindName,
    title: String,
    /// An episode's show, by title.
    #[serde(skip_serializing_if = "Option::is_none")]
    show: Option<String>,
    /// An episode's show, by id: its page.
    #[serde(skip_serializing_if = "Option::is_none")]
    show_id: Option<Uuid>,
    /// An episode's season (0 for specials) and number.
    #[serde(skip_serializing_if = "Option::is_none")]
    season: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    episode: Option<i64>,
    /// The numbers of the others in its row, for two episodes in one file
    /// ("S1 E1–2").
    #[serde(skip_serializing_if = "Vec::is_empty")]
    also_episodes: Vec<i64>,
    duration_ms: Option<i64>,
    /// Who added it, and from which device.
    #[serde(skip_serializing_if = "Option::is_none")]
    added_by: Option<AddedByAnswer>,
    /// Put in to follow a list's first title (shuffled, or in another order
    /// than its own), not added by hand: the next list played takes its place.
    /// Left out when it wasn't.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    from_list: bool,
}

#[derive(Serialize, ToSchema, Debug, Clone)]
pub(crate) struct AddedByAnswer {
    profile: Uuid,
    /// The device's name, as it's shown.
    device: String,
}

/// What a session was started from.
#[derive(Serialize, ToSchema)]
pub(crate) struct SourceAnswer {
    kind: SourceKindName,
    id: Uuid,
    title: String,
    /// Its next three, which play in order once Up next is played.
    next: Vec<EntryAnswer>,
}

/// What a session's source is.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SourceKindName {
    Show,
    Playlist,
    Collection,
    BoxSet,
}

impl SourceKindName {
    pub(crate) fn kind(self) -> SourceKind {
        match self {
            Self::Show => SourceKind::Show,
            Self::Playlist => SourceKind::Playlist,
            Self::Collection => SourceKind::Collection,
            Self::BoxSet => SourceKind::BoxSet,
        }
    }
}

pub(crate) fn entry_answer(entry: &playback::Entry) -> EntryAnswer {
    EntryAnswer {
        id: entry.id,
        work: entry.work,
        kind: match entry.kind {
            EntryKind::Film => EntryKindName::Film,
            EntryKind::Episode => EntryKindName::Episode,
            EntryKind::Track => EntryKindName::Track,
        },
        title: entry.title.clone(),
        show: entry.show.clone(),
        show_id: entry.show_id,
        season: entry.season,
        episode: entry.episode,
        also_episodes: entry.also_episodes.clone(),
        duration_ms: entry.duration_ms,
        added_by: entry.added_by.as_ref().map(|a| AddedByAnswer { profile: a.profile, device: a.device.clone() }),
        from_list: entry.from_list,
    }
}

impl From<QueueView> for QueueAnswer {
    fn from(view: QueueView) -> Self {
        Self {
            session: view.session,
            version: view.version,
            kind: match view.kind {
                QueueKind::Video => QueueKindName::Video,
                QueueKind::Audio => QueueKindName::Audio,
            },
            now: view.now.as_ref().map(entry_answer),
            next: view.next.iter().map(entry_answer).collect(),
            source: view.source.map(|s| SourceAnswer {
                kind: match s.kind {
                    SourceKind::Show => SourceKindName::Show,
                    SourceKind::Playlist => SourceKindName::Playlist,
                    SourceKind::Collection => SourceKindName::Collection,
                    SourceKind::BoxSet => SourceKindName::BoxSet,
                },
                id: s.id,
                title: s.title,
                next: s.next.iter().map(entry_answer).collect(),
            }),
            held_by: match view.held_by {
                HeldBy::Server => HeldByName::Server,
                HeldBy::App => HeldByName::App,
            },
            autoplay: view.autoplay,
        }
    }
}

/// Who asks about `session`'s queue: its own profile (from the device
/// `headers` name), an administrator, or no one who may. `own`: a change
/// only the session's own profile makes (add, shuffle, move), which an
/// administrator is refused before being asked to confirm, whether or not
/// there's such a session.
async fn changer(
    state: &AppState,
    headers: &HeaderMap,
    session: Uuid,
    own: bool,
) -> Result<(Viewer, Changer), Box<Response>> {
    let Some(viewer) = state.auth.viewer(headers).await else {
        return Err(Box::new(ApiError::unauthorized().into_response()));
    };
    let Some(playback) = state.playback.get() else {
        return Err(Box::new(ApiError::new(ErrorCode::Unavailable, "play.notYet").into_response()));
    };
    let not_found = || Box::new(ApiError::new(ErrorCode::NotFound, "queue.notFound").into_response());
    let owner = playback.queue_owner(session);
    if owner == Some(viewer.profile) {
        let device = crate::history::asking_device_name(state, headers, viewer.account).await;
        return Ok((viewer, Changer::Own { device }));
    }
    if viewer.admin && own {
        return Err(Box::new(queue_error(QueueError::NotAllowed)));
    }
    if viewer.admin {
        // A shared queue isn't an Activity session. As with a missing
        // session, require confirmation before disclosing that fact.
        let owner = owner.filter(|_| playback.group_queue_version(session).is_none());
        return admin(state, headers, viewer, owner)
            .await
            .map(|viewer| (viewer, Changer::Admin { profile: viewer.profile }));
    }
    let owner = owner.ok_or_else(not_found)?;
    // Another profile of the account is told so; another account's session
    // isn't there.
    match state.accounts.me(viewer.account, owner).await {
        Ok(Some(_)) => Err(Box::new(ApiError::new(ErrorCode::OtherProfile, "queue.otherProfile").into_response())),
        Ok(None) => Err(not_found()),
        Err(err) => {
            tracing::error!("a queue's profile can't be read: {err}");
            Err(Box::new(ApiError::new(ErrorCode::Internal, "errors.internal").into_response()))
        }
    }
}

/// An administrator asking about a session not their profile's, by
/// Activity Stop's rules ([web.md](../../../specs/web.md#activity)):
/// administration confirmed recently, asked before the session's owner is
/// used, so a session they don't see and one there isn't answer alike;
/// then only a session Activity shows them. A session whose account has an
/// administrator is seen by its own account and the owner alone, so no
/// other administrator reaches the owner's; any other answers as not
/// there. Asking doesn't count as using administration: Activity reads a
/// queue again every few seconds; a change made does ([`used`]).
async fn admin(
    state: &AppState,
    headers: &HeaderMap,
    viewer: Viewer,
    owner: Option<Uuid>,
) -> Result<Viewer, Box<Response>> {
    let not_found = || Box::new(ApiError::new(ErrorCode::NotFound, "queue.notFound").into_response());
    crate::libraries::confirmation_held(state, headers).await?;
    let owner = owner.ok_or_else(not_found)?;
    let audience = match state.accounts.activity_audience(owner).await {
        Ok(audience) => audience,
        Err(accounts::AccountsError::NotFound) => return Err(not_found()),
        Err(err) => {
            tracing::error!("a queue's profile can't be read: {err}");
            return Err(Box::new(ApiError::new(ErrorCode::Internal, "errors.internal").into_response()));
        }
    };
    let seen = match audience.guarded {
        None => true,
        Some(guard) => audience.account == viewer.account || guard == viewer.profile,
    };
    if seen { Ok(viewer) } else { Err(not_found()) }
}

/// Counts an administrator's removal or clearing, once made, as using
/// administration, which keeps it confirmed; a refused one doesn't.
async fn used(state: &AppState, headers: &HeaderMap, changer: &Changer, result: &Result<QueueView, QueueError>) {
    if matches!(changer, Changer::Admin { .. }) && result.is_ok() {
        state.auth.confirmed(headers).await;
    }
}

async fn answer(state: &AppState, language: Lang, result: Result<QueueView, QueueError>) -> Response {
    match result {
        Ok(view) => Json(translated(state, language, view).await).into_response(),
        Err(QueueError::Conflict(view)) => {
            let queue = serde_json::to_value(translated(state, language, *view).await).unwrap_or_default();
            ApiError::new(ErrorCode::Conflict, "queue.changed")
                .with_details(serde_json::json!({ "queue": queue }))
                .into_response()
        }
        Err(err) => queue_error(err),
    }
}

/// `view` as its answer, a built-in collection it was started from named
/// in the asker's language, as its pages name it.
async fn translated(state: &AppState, language: Lang, view: QueueView) -> QueueAnswer {
    let mut answer = QueueAnswer::from(view);
    if let Some(source) = answer.source.as_mut().filter(|s| matches!(s.kind, SourceKindName::Collection))
        && let Ok(Some(collection)) = state.catalog.collection(source.id).await
        && collection.builtin.is_some()
        && !collection.renamed
    {
        source.title = crate::collections::title_of(&collection, language);
    }
    answer
}

pub fn queue_error(err: QueueError) -> Response {
    match err {
        QueueError::NotFound => ApiError::new(ErrorCode::NotFound, "queue.notFound").into_response(),
        QueueError::Gone => ApiError::new(ErrorCode::Gone, "queue.ended").into_response(),
        QueueError::NotAllowed => ApiError::new(ErrorCode::Forbidden, "queue.adminsRemoveOnly").into_response(),
        QueueError::HeldByApp => ApiError::new(ErrorCode::NotSupported, "queue.heldByApp").into_response(),
        QueueError::NotQueueable => ApiError::new(ErrorCode::NotSupported, "queue.notQueueable").into_response(),
        QueueError::Kind => ApiError::new(ErrorCode::QueueKind, "queue.kind").into_response(),
        QueueError::Full => {
            ApiError::new(ErrorCode::QueueFull, Text::new("queue.full").with("most", playback::QUEUE_AT_MOST))
                .with_details(serde_json::json!({ "most": playback::QUEUE_AT_MOST }))
                .into_response()
        }
        QueueError::Conflict(view) => {
            let queue = serde_json::to_value(QueueAnswer::from(*view)).unwrap_or_default();
            ApiError::new(ErrorCode::Conflict, "queue.changed")
                .with_details(serde_json::json!({ "queue": queue }))
                .into_response()
        }
        QueueError::TooMany => {
            let mut response = ApiError::new(ErrorCode::TooManyRequests, "queue.tooManyChanges").into_response();
            response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            response
        }
        QueueError::LimitsUnreadable(err) => {
            tracing::warn!("a queue can't be checked against its profile's limits: {err}");
            ApiError::new(ErrorCode::Unavailable, "queue.limitsUnreadable")
                .with_details(serde_json::json!({ "why": "limits_unreadable" }))
                .into_response()
        }
        QueueError::Catalog(err) => {
            tracing::error!("the queue can't read the catalog: {err}");
            ApiError::new(ErrorCode::Internal, "errors.internal").into_response()
        }
    }
}

/// The session's queue: what plays now, Up next, and the source's next
/// three. For the session's own profile, and administrators who see the
/// session in Activity, with administration confirmed.
#[utoipa::path(
    get,
    path = "/playback/{session}/queue",
    operation_id = "get_queue",
    tag = "playback",
    params(("session" = Uuid, Path, description = "The playback session")),
    responses(
        (status = 200, description = "The queue", body = QueueAnswer),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`other_profile`: another profile's session; `confirmation_required`: an administrator's administration needs confirming", body = ApiError),
        (status = 404, description = "No such session playing, or one the caller doesn't see", body = ApiError),
        (status = 503, description = "`unavailable`: the profile's limits can't be read now; `details.why` is `limits_unreadable`", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn get(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    session: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let Ok(Path(session)) = session else { return ApiError::not_found().into_response() };
    if let Err(response) = changer(&state, &headers, session, false).await {
        return *response;
    }
    let Some(playback) = state.playback.get() else { return ApiError::not_found().into_response() };
    answer(&state, language, playback.queue(session).await).await
}

/// Titles to add to a queue, and where.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddBody {
    /// Films and episodes, or a playlist or a collection (its items, in
    /// order): at most 100.
    works: Vec<Uuid>,
    /// `next` puts them at the front of Up next, in the order given (Play
    /// next); `last` at its end (Add to queue). `then` puts them at its end
    /// as what follows the title playing (the rest of a list shuffled, or in
    /// another order than its own): in place of the list the session was
    /// played from and of what an earlier `then` put in, after what was added
    /// by hand, and with what can't be queued left out, a collection or a
    /// playlist among them.
    at: AtName,
    /// The places in `works`, from 0, of those that were `from_list` before
    /// they were taken out: an undo puts them back as they were. `then`
    /// marks its own.
    #[serde(default)]
    from_list: HashSet<usize>,
    /// The queue's `version` those were taken out of. Once another list was
    /// played since, they aren't put back: it took the place of their list.
    /// With nothing else in `works`, that answers `conflict`.
    #[serde(default)]
    version: Option<u64>,
    /// With `last`, where in Up next they were before they were taken out: an
    /// undo puts them back there, in the same step, rather than at its end.
    #[serde(default)]
    place: Option<PlaceBody>,
}

/// Where in Up next a title was, by the entries it was between.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlaceBody {
    /// The entry it came after; null, it was first.
    #[serde(default)]
    after: Option<Uuid>,
    /// The entry that came after it, which it goes before once the one it
    /// followed is gone; null, it was last. With both gone, it goes at the
    /// end.
    #[serde(default)]
    before: Option<Uuid>,
}

#[derive(Deserialize, ToSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AtName {
    Next,
    Last,
    Then,
}

/// Play next or Add to queue: by the session's own profile, each title
/// checked against that profile's limits. A title it doesn't see answers
/// `not_found`, and nothing is added, except with `then`, which leaves it
/// out. Titles for a session another took over from (another quality, a
/// move) go in that one's queue, the answer's `session`; with `then` that's
/// `not_found`.
#[utoipa::path(
    post,
    path = "/playback/{session}/queue",
    operation_id = "add_to_queue",
    tag = "playback",
    params(("session" = Uuid, Path, description = "The playback session")),
    request_body = AddBody,
    responses(
        (status = 200, description = "The queue, changed", body = QueueAnswer),
        (status = 400, description = "The body isn't an add, gives a `place` without `last`, or names more than 100 titles", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`other_profile`; `forbidden`: an administrator, who only removes and clears, asked before confirming and whether or not there's such a session", body = ApiError),
        (status = 404, description = "No such session, one the caller doesn't see, or a title the session's profile doesn't see", body = ApiError),
        (status = 409, description = "`queue_kind`: music and video don't mix; `queue_full`: at its limit; `conflict`: every title was a list's whose place another took since (`version`), and `details.queue` is the queue now", body = ApiError),
        (status = 422, description = "`not_supported`: a title that's never queued, or a Jellyfin app's own queue", body = ApiError),
        (status = 429, description = "Too many changes", body = ApiError),
        (status = 503, description = "`unavailable`: the profile's limits can't be read now; `details.why` is `limits_unreadable`", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn add(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    session: Result<Path<Uuid>, PathRejection>,
    body: Result<Json<AddBody>, JsonRejection>,
) -> Response {
    let Ok(Path(session)) = session else { return ApiError::not_found().into_response() };
    let (_, changer) = take!(changer(&state, &headers, session, true).await);
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "queue.notARequest").into_response();
    };
    if body.works.len() > playback::ADD_AT_MOST {
        let why = Text::new("queue.tooManyTitles").with("most", playback::ADD_AT_MOST);
        return ApiError::new(ErrorCode::BadRequest, why).into_response();
    }
    let Some(playback) = state.playback.get() else { return ApiError::not_found().into_response() };
    let taken = TakenOut { from_list: body.from_list, version: body.version };
    let at = match (body.at, body.place) {
        (AtName::Next, None) => Some(At::Next),
        (AtName::Last, None) => Some(At::Last),
        (AtName::Last, Some(place)) => Some(At::Back(Place { after: place.after, before: place.before })),
        (AtName::Then, None) => None,
        (AtName::Next | AtName::Then, Some(_)) => {
            return ApiError::new(ErrorCode::BadRequest, "queue.notARequest").into_response();
        }
    };
    let result = match at {
        Some(at) => playback.queue_put_back(session, &changer, &body.works, at, &taken).await,
        None => playback.queue_then(session, &changer, &body.works).await,
    };
    answer(&state, language, result).await
}

/// Puts Up next in a random order, once: by the session's own profile.
#[utoipa::path(
    post,
    path = "/playback/{session}/queue/shuffle",
    operation_id = "shuffle_queue",
    tag = "playback",
    params(("session" = Uuid, Path, description = "The playback session")),
    responses(
        (status = 200, description = "The queue, shuffled", body = QueueAnswer),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`other_profile`; `forbidden`: an administrator, asked before confirming and whether or not there's such a session", body = ApiError),
        (status = 404, description = "No such session, or one the caller doesn't see", body = ApiError),
        (status = 422, description = "A Jellyfin app's own queue", body = ApiError),
        (status = 429, description = "Too many changes", body = ApiError),
        (status = 503, description = "`unavailable`: the profile's limits can't be read now; `details.why` is `limits_unreadable`", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn shuffle(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    session: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let Ok(Path(session)) = session else { return ApiError::not_found().into_response() };
    let (_, changer) = take!(changer(&state, &headers, session, true).await);
    let Some(playback) = state.playback.get() else { return ApiError::not_found().into_response() };
    answer(&state, language, playback.queue_shuffle(session, &changer).await).await
}

/// Where an entry moves.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct MoveBody {
    /// The entry it goes after; null, first.
    #[serde(default)]
    after: Option<Uuid>,
}

/// Moves an entry of Up next after another, or first: by the session's
/// own profile. Either entry gone answers `conflict`, with the queue as it
/// is in `details.queue`.
#[utoipa::path(
    post,
    path = "/playback/{session}/queue/{entry}/move",
    operation_id = "move_in_queue",
    tag = "playback",
    params(
        ("session" = Uuid, Path, description = "The playback session"),
        ("entry" = Uuid, Path, description = "The entry to move"),
    ),
    request_body = MoveBody,
    responses(
        (status = 200, description = "The queue, changed", body = QueueAnswer),
        (status = 400, description = "The body isn't a move", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`other_profile`; `forbidden`: an administrator, asked before confirming and whether or not there's such a session", body = ApiError),
        (status = 404, description = "No such session, or one the caller doesn't see", body = ApiError),
        (status = 409, description = "`conflict`: an entry is gone; `details.queue` is the queue now", body = ApiError),
        (status = 422, description = "A Jellyfin app's own queue", body = ApiError),
        (status = 429, description = "Too many changes", body = ApiError),
        (status = 503, description = "`unavailable`: the profile's limits can't be read now; `details.why` is `limits_unreadable`", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn move_entry(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    path: Result<Path<(Uuid, Uuid)>, PathRejection>,
    body: Result<Json<MoveBody>, JsonRejection>,
) -> Response {
    let Ok(Path((session, entry))) = path else { return ApiError::not_found().into_response() };
    let (_, changer) = take!(changer(&state, &headers, session, true).await);
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "queue.notARequest").into_response();
    };
    let Some(playback) = state.playback.get() else { return ApiError::not_found().into_response() };
    answer(&state, language, playback.queue_move(session, &changer, entry, body.after).await).await
}

/// Takes an entry out of Up next: by the session's own profile, or an
/// administrator who sees the session in Activity. One already gone answers the queue as it is.
#[utoipa::path(
    delete,
    path = "/playback/{session}/queue/{entry}",
    operation_id = "remove_from_queue",
    tag = "playback",
    params(
        ("session" = Uuid, Path, description = "The playback session"),
        ("entry" = Uuid, Path, description = "The entry to remove"),
    ),
    responses(
        (status = 200, description = "The queue", body = QueueAnswer),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`other_profile`; `confirmation_required`: an administrator's administration needs confirming", body = ApiError),
        (status = 404, description = "No such session, or one the caller doesn't see", body = ApiError),
        (status = 422, description = "A Jellyfin app's own queue", body = ApiError),
        (status = 429, description = "Too many changes", body = ApiError),
        (status = 503, description = "`unavailable`: the profile's limits can't be read now; `details.why` is `limits_unreadable`", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn remove(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    path: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> Response {
    let Ok(Path((session, entry))) = path else { return ApiError::not_found().into_response() };
    let (_, changer) = take!(changer(&state, &headers, session, false).await);
    let Some(playback) = state.playback.get() else { return ApiError::not_found().into_response() };
    let result = playback.queue_remove(session, &changer, entry).await;
    used(&state, &headers, &changer, &result).await;
    answer(&state, language, result).await
}

/// Empties Up next (the source stays): by the session's own profile, or an
/// administrator who sees the session in Activity (its Clear the queue).
#[utoipa::path(
    delete,
    path = "/playback/{session}/queue",
    operation_id = "clear_queue",
    tag = "playback",
    params(("session" = Uuid, Path, description = "The playback session")),
    responses(
        (status = 200, description = "The queue, cleared", body = QueueAnswer),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`other_profile`; `confirmation_required`: an administrator's administration needs confirming", body = ApiError),
        (status = 404, description = "No such session, or one the caller doesn't see", body = ApiError),
        (status = 422, description = "A Jellyfin app's own queue", body = ApiError),
        (status = 429, description = "Too many changes", body = ApiError),
        (status = 503, description = "`unavailable`: the profile's limits can't be read now; `details.why` is `limits_unreadable`", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn clear(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    session: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let Ok(Path(session)) = session else { return ApiError::not_found().into_response() };
    let (_, changer) = take!(changer(&state, &headers, session, false).await);
    let Some(playback) = state.playback.get() else { return ApiError::not_found().into_response() };
    let result = playback.queue_clear(session, &changer).await;
    used(&state, &headers, &changer, &result).await;
    answer(&state, language, result).await
}

/// Profiles' autoplay, as playback reads it while naming what plays next.
pub(crate) struct Autoplay(pub(crate) accounts::Accounts);

impl playback::Autoplay for Autoplay {
    fn autoplay<'a>(
        &'a self,
        profile: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool, String>> + Send + 'a>> {
        Box::pin(async move { self.0.playing(profile).await.map(|p| p.autoplay).map_err(|err| err.to_string()) })
    }
}
