//! Live TV ([live.md](../../../specs/live.md)): for administrators, its
//! providers (added, tested, changed, ordered, refreshed, removed), a large
//! provider's choice, the lineup editor, groups, guides and settings; for
//! profiles, their groups, channels and guide a page at a time, where they
//! start, favorites, pins and logos. Every profile's route applies its
//! Live TV limits: whether it watches at all, and the groups it sees.
//! Providers' addresses and credentials are their connections' secrets,
//! never sent; logos are served from here, never from their addresses.

use axum::Json;
use axum::body::Body;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use integrations::Role;
use live::recordings::{RECORDING_ENDED, STILL_STOPPING};
use live::{
    Apart, ChannelChange, ChannelPage, ChoiceRegion, EditorChannel, EditorFilter, EditorPage, Filter, GroupChange,
    GroupEdit, Groups, GuidePage, GuideView, Live, LiveError, ProviderChange, ProviderView, Seeing, Settings,
    SettingsChange, Start,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::libraries::{admin, admin_watching};
use crate::{AppState, profile_limits};

pub(crate) fn unavailable() -> Response {
    ApiError::new(ErrorCode::Unavailable, "liveTv.unavailable").into_response()
}

pub(crate) fn failed(err: LiveError) -> Response {
    match err {
        LiveError::NotFound(_) => ApiError::not_found().into_response(),
        LiveError::Invalid { field, why } => {
            let refused = ApiError::invalid(field, why);
            // The refusals a client tells apart: one worth asking again in a moment, and one with nothing to stop.
            let reason = match why {
                STILL_STOPPING => "still_stopping",
                RECORDING_ENDED => "recording_ended",
                _ => return refused.into_response(),
            };
            refused.with_details(serde_json::json!({ "reason": reason })).into_response()
        }
        LiveError::Provider(key) => ApiError::new(ErrorCode::Invalid, "liveTv.providerFailed")
            .with_details(serde_json::json!({ "reason": key }))
            .into_response(),
        err => {
            tracing::error!("Live TV can't be read or written: {err}");
            ApiError::new(ErrorCode::Internal, "liveTv.unreadable").into_response()
        }
    }
}

fn answer<T: Serialize>(result: Result<T, LiveError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(err) => failed(err),
    }
}

fn not_a_body() -> Response {
    ApiError::new(ErrorCode::BadRequest, "liveTv.notABody").into_response()
}

/// Live TV, for an administrator with administration confirmed.
async fn admin_live(state: &AppState, headers: &HeaderMap) -> Result<Live, Box<Response>> {
    admin(state, headers).await?;
    live_kept(state)
}

fn live_kept(state: &AppState) -> Result<Live, Box<Response>> {
    state.live.get().cloned().ok_or_else(|| Box::new(unavailable()))
}

/// Live TV, and what the profile sees of it.
pub(crate) async fn seeing(state: &AppState, headers: &HeaderMap) -> Result<(Live, Seeing), Box<Response>> {
    let viewer = state.auth.viewer(headers).await.ok_or_else(|| Box::new(ApiError::unauthorized().into_response()))?;
    let effective = profile_limits::effective(state, &viewer).await?;
    if !effective.live.watch {
        return Err(Box::new(ApiError::new(ErrorCode::Forbidden, "liveTv.notAllowed").into_response()));
    }
    let live = state.live.get().cloned().ok_or_else(|| Box::new(unavailable()))?;
    Ok((live, Seeing { profile: viewer.profile, groups: effective.live.groups }))
}

/// What a profile sees of Live TV now, as tuning checks its sessions
/// against it: Live TV taken away, or a channel's group no longer its,
/// ends them.
pub(crate) struct LiveAllowed(pub(crate) limits::Seer);

impl live::tuning::Allowed for LiveAllowed {
    fn seeing<'a>(
        &'a self,
        profile: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<Seeing>, String>> + Send + 'a>> {
        Box::pin(async move {
            // The household says whether it's an administrator now.
            let effective = self.0.effective(profile, false).await.map_err(|err| err.to_string())?;
            Ok(effective.live.watch.then_some(Seeing { profile, groups: effective.live.groups }))
        })
    }
}

// ---- Providers ----

#[derive(Serialize, ToSchema)]
pub(crate) struct ProviderList {
    items: Vec<ProviderView>,
}

/// The providers, in the administrators' order.
#[utoipa::path(
    get, path = "/live/providers", operation_id = "list_live_providers", tag = "live",
    responses(
        (status = 200, description = "The providers", body = ProviderList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn list_providers(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    match live.providers().await {
        Ok(mut items) => {
            in_use(&state, &mut items);
            Json(ProviderList { items }).into_response()
        }
        Err(err) => failed(err),
    }
}

/// Each provider's own limit and its connections in use, where the server
/// tunes channels.
fn in_use(state: &AppState, providers: &mut [ProviderView]) {
    if let Some(tuning) = state.tuning.get() {
        tuning.fill(providers);
    }
}

/// A provider, with its own limit and its connections in use.
async fn provider_answer(
    state: &AppState,
    provider: Result<ProviderView, LiveError>,
) -> Result<ProviderView, LiveError> {
    let mut provider = provider?;
    in_use(state, std::slice::from_mut(&mut provider));
    Ok(provider)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewProvider {
    /// `m3u`, `xtream` or `hdhomerun`.
    integration: String,
    name: Option<String>,
    /// Its settings, as its integration's form has them; secrets included.
    #[schema(value_type = Object)]
    settings: serde_json::Value,
    /// Connections at most, 1 to 1,000, set as it's added: an M3U playlist
    /// says nothing of its own. Left out, the provider's own.
    connection_limit: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct AddedProvider {
    provider: ProviderView,
    /// What it said as it opened: its channels, groups, connections.
    #[schema(value_type = Vec<Object>)]
    facts: Vec<integrations::Fact>,
}

/// Adds a provider: saved, opened at once as "Test" does (and removed if it
/// doesn't open), and its lineup read.
#[utoipa::path(
    post, path = "/live/providers", operation_id = "add_live_provider", tag = "live",
    request_body = NewProvider,
    responses(
        (status = 201, description = "Added and open; its lineup is being read", body = AddedProvider),
        (status = 400, description = "The body isn't a provider", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 422, description = "A field can't be used, or it didn't open; `details.reason` says why", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn add_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<NewProvider>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Json(request)) = request else { return not_a_body() };
    let integration = match state.connections.registry().get(&request.integration) {
        Some(integration) if integration.roles().contains(&Role::LiveProvider) => integration.clone(),
        _ => return ApiError::invalid("integration", "connections.noSuchIntegration").into_response(),
    };
    // Checked before it's added, so a limit refused never leaves it half set.
    if request.connection_limit.is_some_and(|l| !(1..=1000).contains(&l)) {
        return ApiError::invalid("connection_limit", "liveTv.invalid.newLimit").into_response();
    }
    let name = request.name.unwrap_or_else(|| integration.id().to_owned());
    let adding = tokio::spawn({
        let connections = state.connections.clone();
        async move { crate::connections::add_and_open(&connections, integration, &name, request.settings).await }
    });
    let (info, summary) = match adding.await {
        Ok(Ok(added)) => added,
        Ok(Err(response)) => return *response,
        Err(err) => {
            tracing::error!("adding a provider failed: {err}");
            return ApiError::new(ErrorCode::Internal, "connections.notAdded").into_response();
        }
    };
    // Taken up with its limit, or not at all: one only half set up is
    // removed again, so the error is true and a retry adds it once. The
    // limit was checked above, so only the database can refuse it.
    let set_up = async {
        live.adopt().await?;
        if let Some(limit) = request.connection_limit {
            let change = ProviderChange { connection_limit: Some(limit), ..ProviderChange::default() };
            live.change_provider(info.id, change).await?;
        }
        Ok::<_, LiveError>(())
    };
    if let Err(err) = set_up.await {
        tracing::error!(provider = %info.id, "a new provider can't be set up, and is removed: {err}");
        // Its connection goes before anything else can fail, as one that
        // doesn't open does: it has no lineup or playlist guide yet.
        if let Err(removed) = live.discard_connection(info.id).await {
            tracing::error!(provider = %info.id, "a provider that wasn't set up can't be removed: {removed}");
        }
        return failed(err);
    }
    if let Err(err) = state.jobs.queue(live::REFRESH, &info.id.to_string(), jobs::Class::Waiting, true).await {
        tracing::error!("a provider's refresh can't be queued: {err}");
    }
    match provider_answer(&state, live.provider(info.id).await).await {
        Ok(provider) => (StatusCode::CREATED, Json(AddedProvider { provider, facts: summary.facts })).into_response(),
        Err(err) => failed(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProviderTest {
    integration: String,
    /// A provider's own, to test a change to it: its saved secrets fill
    /// those not sent.
    provider: Option<Uuid>,
    #[schema(value_type = Object)]
    settings: serde_json::Value,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct TestedProvider {
    #[schema(value_type = Vec<Object>)]
    facts: Vec<integrations::Fact>,
}

/// "Test": opens a provider with these settings without keeping it, and
/// says what it found.
#[utoipa::path(
    post, path = "/live/providers/test", operation_id = "test_live_provider", tag = "live",
    request_body = ProviderTest,
    responses(
        (status = 200, description = "It opened", body = TestedProvider),
        (status = 400, description = "The body isn't a test", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 422, description = "A field can't be used, or it didn't open; `details.reason` says why it didn't", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn test_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<ProviderTest>, JsonRejection>,
) -> Response {
    let _live = take!(admin_live(&state, &headers).await);
    let Ok(Json(request)) = request else { return not_a_body() };
    if !state.connections.registry().get(&request.integration).is_some_and(|i| i.roles().contains(&Role::LiveProvider))
    {
        return ApiError::invalid("integration", "connections.noSuchIntegration").into_response();
    }
    match state.connections.test(&request.integration, request.provider, request.settings).await {
        Ok(summary) => Json(TestedProvider { facts: summary.facts }).into_response(),
        Err(err) => crate::connections::not_opened(&err),
    }
}

/// Changes how Live TV uses a provider. Its address and credentials are
/// its connection's (`PATCH /connections/{id}`).
#[utoipa::path(
    patch, path = "/live/providers/{id}", operation_id = "change_live_provider", tag = "live",
    params(("id" = Uuid, Path, description = "The provider's id")),
    request_body = ProviderChange,
    responses(
        (status = 200, description = "Changed", body = ProviderView),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such provider", body = ApiError),
        (status = 422, description = "A field can't be used", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<ProviderChange>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(change)) = request else { return not_a_body() };
    answer(provider_answer(&state, live.change_provider(id, change).await).await)
}

/// Removes a provider, its connection, and its feeds, groups and channels.
#[utoipa::path(
    delete, path = "/live/providers/{id}", operation_id = "remove_live_provider", tag = "live",
    params(("id" = Uuid, Path, description = "The provider's id")),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such provider", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn remove_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    if live.provider(id).await.is_err() {
        return ApiError::not_found().into_response();
    }
    provider_removed(&state, &live, id).await
}

/// Removes provider `id`, its playlist's guide with it, whichever route asked.
pub(crate) async fn provider_removed(state: &AppState, live: &Live, id: Uuid) -> Response {
    if let Err(err) = live.remove_provider(id).await {
        return failed(err);
    }
    // The guides are read again for the lineup that's left.
    read_guides_again(state, live).await;
    StatusCode::NO_CONTENT.into_response()
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Order {
    /// Ids in their new order; those not named keep theirs, after.
    ids: Vec<Uuid>,
}

/// Puts the providers in order: the order channels take their name,
/// number, logo and group from, and Group order's.
#[utoipa::path(
    put, path = "/live/providers/order", operation_id = "order_live_providers", tag = "live",
    request_body = Order,
    responses(
        (status = 204, description = "Ordered"),
        (status = 400, description = "The body isn't an order", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn order_providers(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<Order>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Json(order)) = request else { return not_a_body() };
    match live.order_providers(&order.ids).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(err),
    }
}

/// Reads a provider's lineup again, now.
#[utoipa::path(
    post, path = "/live/providers/{id}/refresh", operation_id = "refresh_live_provider", tag = "live",
    params(("id" = Uuid, Path, description = "The provider's id")),
    responses(
        (status = 202, description = "Queued"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such provider", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn refresh_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    if live.provider(id).await.is_err() {
        return ApiError::not_found().into_response();
    }
    match state.jobs.queue(live::REFRESH, &id.to_string(), jobs::Class::Waiting, true).await {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(err) => {
            tracing::error!("a provider's refresh can't be queued: {err}");
            ApiError::new(ErrorCode::Internal, "liveTv.unreadable").into_response()
        }
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct Choice {
    regions: Vec<ChoiceRegion>,
}

/// A large provider's regions and groups to choose from, with what the
/// choice starts with: the server's country, without its adult, shopping
/// and radio groups.
#[utoipa::path(
    get, path = "/live/providers/{id}/choice", operation_id = "get_live_choice", tag = "live",
    params(("id" = Uuid, Path, description = "The provider's id")),
    responses(
        (status = 200, description = "Its regions and groups", body = Choice),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such provider", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get_choice(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let country = match state.catalog.defaults().await {
        Ok(defaults) => Some(defaults.country),
        Err(err) => {
            tracing::warn!("the server's country can't be read: {err}");
            None
        }
    };
    answer(live.choice(id, country.as_deref()).await.map(|regions| Choice { regions }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Chosen {
    /// The provider's groups to bring in; the rest are hidden, and kept.
    groups: Vec<Uuid>,
}

/// Brings in a provider's chosen groups.
#[utoipa::path(
    put, path = "/live/providers/{id}/choice", operation_id = "set_live_choice", tag = "live",
    params(("id" = Uuid, Path, description = "The provider's id")),
    request_body = Chosen,
    responses(
        (status = 204, description = "Chosen"),
        (status = 400, description = "The body isn't a choice", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such provider", body = ApiError),
        (status = 422, description = "A group isn't the provider's", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn set_choice(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<Chosen>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(chosen)) = request else { return not_a_body() };
    match live.choose(id, &chosen.groups).await {
        // The guides are read for the channels just brought in.
        Ok(()) => {
            read_guides_again(&state, &live).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Err(err) => failed(err),
    }
}

/// Queues every guide to be read again, for a lineup that changed: a
/// guide reads programs only for the channels and groups shown.
async fn read_guides_again(state: &AppState, live: &live::Live) {
    for guide in live.all_guides().await.unwrap_or_default() {
        if let Err(err) = state.jobs.queue(live::GUIDE, &guide.to_string(), jobs::Class::Upkeep, false).await {
            tracing::warn!("a guide's refresh can't be queued: {err}");
        }
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct FoundTuner {
    integration: &'static str,
    device_id: String,
    /// Its address on the local network.
    address: String,
    tuners: Option<u32>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct Discovered {
    items: Vec<FoundTuner>,
}

/// The tuners on the local network, to add.
#[utoipa::path(
    get, path = "/live/discover", operation_id = "discover_live_tuners", tag = "live",
    responses(
        (status = 200, description = "The tuners that answered", body = Discovered),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn discover(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let items = live
        .discover()
        .await
        .into_iter()
        .map(|f| FoundTuner {
            integration: f.integration,
            device_id: f.device_id,
            address: f.address.to_string(),
            tuners: f.tuners,
        })
        .collect();
    Json(Discovered { items }).into_response()
}

// ---- The lineup editor ----

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct EditorQuery {
    provider: Option<Uuid>,
    /// A region, as groups' names give it: `UK`. A country's groups are
    /// found however they write it (`GB` finds `UK`'s too).
    region: Option<String>,
    /// Only channels whose group has no region, or that have no group.
    no_region: Option<bool>,
    group: Option<Uuid>,
    /// `shown`, `hidden`, `no_guide` or `offline`.
    #[param(value_type = Option<String>)]
    state: Option<live::State>,
    /// A name, or a number.
    q: Option<String>,
    /// An earlier answer's `next`.
    cursor: Option<String>,
    /// 1 to 200; 100 if not said.
    limit: Option<u32>,
}

impl EditorQuery {
    fn filter(&self) -> EditorFilter {
        EditorFilter {
            provider: self.provider,
            region: self.region.clone(),
            no_region: self.no_region.unwrap_or(false),
            group: self.group,
            state: self.state,
            q: self.q.clone(),
        }
    }
}

/// Every channel with its feeds, filtered, with how many of each state the
/// rest of the filter matches.
#[utoipa::path(
    get, path = "/live/lineup", operation_id = "get_live_lineup", tag = "live",
    params(EditorQuery),
    responses(
        (status = 200, description = "A page of the lineup", body = EditorPage),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 422, description = "A filter can't be read", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn lineup(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<EditorQuery>, QueryRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Query(query)) = query else { return ApiError::new(ErrorCode::Invalid, "liveTv.notAFilter").into_response() };
    answer(live.lineup(&query.filter(), query.cursor.as_deref(), query.limit.unwrap_or(100)).await)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Bulk {
    /// These channels…
    #[serde(default)]
    ids: Vec<Uuid>,
    /// …or all matching this filter.
    #[schema(value_type = Option<Object>)]
    all_matching: Option<EditorFilterBody>,
    /// With `all_matching`: these channels are left out (unticked after
    /// choosing everything matching).
    #[serde(default)]
    except: Vec<Uuid>,
    hidden: Option<bool>,
    /// Put in this group, by hand.
    group: Option<Uuid>,
}

/// A filter, in a body.
#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditorFilterBody {
    provider: Option<Uuid>,
    region: Option<String>,
    #[serde(default)]
    no_region: bool,
    group: Option<Uuid>,
    #[schema(value_type = Option<String>)]
    state: Option<live::State>,
    q: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct Changed {
    changed: usize,
}

/// Hides, shows or regroups channels: those named, or all matching a
/// filter.
#[utoipa::path(
    post, path = "/live/lineup/bulk", operation_id = "change_live_lineup", tag = "live",
    request_body = Bulk,
    responses(
        (status = 200, description = "Changed", body = Changed),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 422, description = "A field can't be used", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn bulk(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<Bulk>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Json(bulk)) = request else { return not_a_body() };
    let ids = match bulk.all_matching {
        Some(f) => {
            let filter = EditorFilter {
                provider: f.provider,
                region: f.region,
                no_region: f.no_region,
                group: f.group,
                state: f.state,
                q: f.q,
            };
            match live.matching(&filter).await {
                Ok(ids) => {
                    let except: std::collections::HashSet<Uuid> = bulk.except.iter().copied().collect();
                    ids.into_iter().filter(|id| !except.contains(id)).collect()
                }
                Err(err) => return failed(err),
            }
        }
        None => bulk.ids,
    };
    let shows = bulk.hidden == Some(false) || bulk.group.is_some();
    let done = live.bulk(&ids, bulk.hidden, bulk.group).await;
    if shows && done.is_ok() {
        read_guides_again(&state, &live).await;
    }
    answer(done.map(|changed| Changed { changed }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Merge {
    /// Two or more; merged into the first.
    channels: Vec<Uuid>,
}

/// Merges channels into one, for good.
#[utoipa::path(
    post, path = "/live/lineup/merge", operation_id = "merge_live_channels", tag = "live",
    request_body = Merge,
    responses(
        (status = 200, description = "Merged", body = EditorChannel),
        (status = 400, description = "The body isn't a merge", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such channel", body = ApiError),
        (status = 422, description = "Fewer than two channels", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn merge(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<Merge>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Json(merge)) = request else { return not_a_body() };
    answer(live.merge(&merge.channels).await)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Split {
    provider: Uuid,
    feed_id: String,
}

/// Splits a feed off into a channel of its own, for good.
#[utoipa::path(
    post, path = "/live/lineup/split", operation_id = "split_live_feed", tag = "live",
    request_body = Split,
    responses(
        (status = 200, description = "Split off", body = EditorChannel),
        (status = 400, description = "The body isn't a split", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such feed", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn split(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<Split>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Json(split)) = request else { return not_a_body() };
    answer(live.split(split.provider, &split.feed_id).await)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct KeepApart {
    a: Uuid,
    b: Uuid,
}

/// Keeps two channels apart, for good.
#[utoipa::path(
    post, path = "/live/lineup/apart", operation_id = "keep_live_channels_apart", tag = "live",
    request_body = KeepApart,
    responses(
        (status = 200, description = "Kept apart", body = Apart),
        (status = 400, description = "The body isn't two channels", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such channel", body = ApiError),
        (status = 422, description = "One channel twice", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn keep_apart(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<KeepApart>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Json(apart)) = request else { return not_a_body() };
    answer(live.keep_apart(apart.a, apart.b).await)
}

/// Sets a channel's fields by hand, or hides it.
#[utoipa::path(
    patch, path = "/live/lineup/{id}", operation_id = "change_live_channel", tag = "live",
    params(("id" = Uuid, Path, description = "The channel's id")),
    request_body = ChannelChange,
    responses(
        (status = 200, description = "Changed", body = EditorChannel),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such channel", body = ApiError),
        (status = 422, description = "A field can't be used", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change_channel(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<ChannelChange>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(change)) = request else { return not_a_body() };
    // Shown, moved, or given another guide channel: the guides read again.
    let shows = change.hidden == Some(false)
        || change.group.is_some()
        || change.clear_group
        || change.guide.is_some()
        || change.clear_guide;
    let done = live.change_channel(id, change).await;
    if shows && done.is_ok() {
        read_guides_again(&state, &live).await;
    }
    answer(done)
}

/// Lets refreshes decide a channel's feeds again: merges, splits and
/// keeping apart by hand let go.
#[utoipa::path(
    post, path = "/live/lineup/{id}/release", operation_id = "release_live_channel", tag = "live",
    params(("id" = Uuid, Path, description = "The channel's id")),
    responses(
        (status = 204, description = "Let go"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such channel", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn release(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    match live.release(id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(err),
    }
}

// ---- Groups, guides, settings ----

#[derive(Serialize, ToSchema)]
pub(crate) struct GroupList {
    items: Vec<GroupEdit>,
}

/// Every group, in Group order, hidden ones too.
#[utoipa::path(
    get, path = "/live/admin/groups", operation_id = "list_live_groups_admin", tag = "live",
    responses(
        (status = 200, description = "The groups", body = GroupList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn admin_groups(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    answer(live.groups().await.map(|items| GroupList { items }))
}

/// Renames, hides or shows a group, or picks it to start on.
#[utoipa::path(
    patch, path = "/live/admin/groups/{id}", operation_id = "change_live_group", tag = "live",
    params(("id" = Uuid, Path, description = "The group's id")),
    request_body = GroupChange,
    responses(
        (status = 200, description = "Changed", body = GroupEdit),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such group", body = ApiError),
        (status = 422, description = "A field can't be used", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change_group(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<GroupChange>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(change)) = request else { return not_a_body() };
    let shows = change.hidden == Some(false);
    let done = live.change_group(id, change).await;
    if shows && done.is_ok() {
        read_guides_again(&state, &live).await;
    }
    answer(done)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct GroupsChange {
    /// At most 5,000.
    ids: Vec<Uuid>,
    /// Hide them, or show them; left out, they stay.
    hidden: Option<bool>,
    /// Looked over: no longer new.
    #[serde(default)]
    seen: bool,
}

/// Hides, shows or marks seen many groups at once: a region's Show all or
/// Hide all, new groups looked over. Ids no longer there are passed over.
#[utoipa::path(
    post, path = "/live/admin/groups/bulk", operation_id = "change_live_groups", tag = "live",
    request_body = GroupsChange,
    responses(
        (status = 204, description = "Changed"),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 422, description = "Too many at once", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change_groups(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<GroupsChange>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Json(change)) = request else { return not_a_body() };
    let shows = change.hidden == Some(false);
    match live.change_groups(&change.ids, change.hidden, change.seen).await {
        Ok(()) => {
            if shows {
                read_guides_again(&state, &live).await;
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Err(err) => failed(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct MergeGroups {
    /// Two or more; merged into the first.
    groups: Vec<Uuid>,
}

/// Merges groups into one.
#[utoipa::path(
    post, path = "/live/admin/groups/merge", operation_id = "merge_live_groups", tag = "live",
    request_body = MergeGroups,
    responses(
        (status = 200, description = "Merged", body = GroupEdit),
        (status = 400, description = "The body isn't a merge", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such group", body = ApiError),
        (status = 422, description = "Fewer than two groups", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn merge_groups(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<MergeGroups>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Json(merge)) = request else { return not_a_body() };
    let done = live.merge_groups(&merge.groups).await;
    if done.is_ok() {
        read_guides_again(&state, &live).await;
    }
    answer(done)
}

/// The administrators' Group order: those named first, the rest as the
/// providers list them.
#[utoipa::path(
    put, path = "/live/admin/groups/order", operation_id = "order_live_groups", tag = "live",
    request_body = Order,
    responses(
        (status = 204, description = "Ordered"),
        (status = 400, description = "The body isn't an order", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn order_groups(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<Order>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Json(order)) = request else { return not_a_body() };
    match live.order_groups(&order.ids).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(err),
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct GuideList {
    items: Vec<GuideView>,
}

/// The guides, in the order channels take them after their providers' own.
#[utoipa::path(
    get, path = "/live/guides", operation_id = "list_live_guides", tag = "live",
    responses(
        (status = 200, description = "The guides", body = GuideList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn guides(State(state): State<AppState>, headers: HeaderMap) -> Response {
    // Setting up Schedules Direct asks again by itself while a guide is read.
    take!(admin_watching(&state, &headers).await);
    let live = take!(live_kept(&state));
    answer(live.guides().await.map(|items| GuideList { items }))
}

/// Puts the guides in order.
#[utoipa::path(
    put, path = "/live/guides/order", operation_id = "order_live_guides", tag = "live",
    request_body = Order,
    responses(
        (status = 204, description = "Ordered"),
        (status = 400, description = "The body isn't an order", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn order_guides(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<Order>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Json(order)) = request else { return not_a_body() };
    match live.order_guides(&order.ids).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(err),
    }
}

/// Reads a guide again, now.
#[utoipa::path(
    post, path = "/live/guides/{id}/refresh", operation_id = "refresh_live_guide", tag = "live",
    params(("id" = Uuid, Path, description = "The guide's id")),
    responses(
        (status = 202, description = "Queued"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such guide", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn refresh_guide(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    match live.guides().await {
        Ok(guides) if guides.iter().any(|g| g.id == id) => {}
        Ok(_) => return ApiError::not_found().into_response(),
        Err(err) => return failed(err),
    }
    match state.jobs.queue(live::GUIDE, &id.to_string(), jobs::Class::Waiting, true).await {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(err) => {
            tracing::error!("a guide's refresh can't be queued: {err}");
            ApiError::new(ErrorCode::Internal, "liveTv.unreadable").into_response()
        }
    }
}

/// Refreshes every guide now, in the background, as each one's Refresh
/// does, and each lineup that couldn't be read: Activity → Tasks' Update
/// now. One waiting already stays as it is; one being refreshed runs once
/// more after, as what it reads may have changed since it began.
#[utoipa::path(
    post, path = "/live/guides/refresh", operation_id = "refresh_live_guides", tag = "live",
    responses(
        (status = 202, description = "Queued"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn refresh_guides(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let guides = match live.guides().await {
        Ok(guides) => guides,
        Err(err) => return failed(err),
    };
    let unread = state.jobs.unread_sources(live::REFRESH).await.unwrap_or_else(|err| {
        tracing::error!("which lineups couldn't be read isn't known: {err}");
        None
    });
    // The lineups first: one that's read asks for its guides itself, which
    // adds nothing while they still wait.
    let guides = guides.into_iter().map(|guide| (live::GUIDE, guide.id.to_string()));
    let lineups = unread.into_iter().flatten().map(|lineup| (live::REFRESH, lineup.run.subject));
    // Each is asked whatever another's answer: only none asked fails.
    let mut asked = 0;
    let mut not_asked = 0;
    for (kind, subject) in lineups.chain(guides) {
        match state.jobs.queue(kind, &subject, jobs::Class::Waiting, true).await {
            Ok(()) => asked += 1,
            Err(err) => {
                not_asked += 1;
                tracing::error!(kind, "a guide's or a lineup's refresh can't be queued: {err}");
            }
        }
    }
    if not_asked > 0 && asked == 0 {
        return ApiError::new(ErrorCode::Internal, "liveTv.unreadable").into_response();
    }
    StatusCode::ACCEPTED.into_response()
}

/// Live TV's settings.
#[utoipa::path(
    get, path = "/live/settings", operation_id = "get_live_settings", tag = "live",
    responses(
        (status = 200, description = "The settings", body = Settings),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get_settings(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    answer(live.settings().await)
}

/// Changes Live TV's settings.
#[utoipa::path(
    put, path = "/live/settings", operation_id = "set_live_settings", tag = "live",
    request_body = SettingsChange,
    responses(
        (status = 200, description = "Changed", body = Settings),
        (status = 400, description = "The body isn't settings", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 422, description = "A field can't be used", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn set_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<SettingsChange>, JsonRejection>,
) -> Response {
    let live = take!(admin_live(&state, &headers).await);
    let Ok(Json(settings)) = request else { return not_a_body() };
    answer(live.set_settings(settings).await)
}

// ---- What profiles see ----

/// The profile's groups in Group order, with how many Favorites and
/// Recently watched it has.
#[utoipa::path(
    get, path = "/live/groups", operation_id = "list_live_groups", tag = "live",
    responses(
        (status = 200, description = "Its groups", body = Groups),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't watch Live TV", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn groups(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (live, seeing) = take!(seeing(&state, &headers).await);
    answer(live.groups_for(&seeing).await)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct ViewQuery {
    /// One group's channels.
    group: Option<Uuid>,
    /// The profile's Favorites.
    favorites: Option<bool>,
    /// Its Recently watched, most recent first.
    recent: Option<bool>,
    /// The channels watched most in the home this week, most first.
    watched_most: Option<bool>,
    /// A name, or a number.
    q: Option<String>,
    /// An earlier answer's `next`.
    cursor: Option<String>,
    /// 1 to 200 channels (100 for the guide); 100 if not said.
    limit: Option<u32>,
}

impl ViewQuery {
    fn filter(&self) -> Filter {
        Filter {
            group: self.group,
            favorites: self.favorites.unwrap_or(false),
            recent: self.recent.unwrap_or(false),
            watched_most: self.watched_most.unwrap_or(false),
            q: self.q.clone(),
            channel: None,
        }
    }
}

/// The profile's channels, 100 at a time, with how many there are in all.
#[utoipa::path(
    get, path = "/live/channels", operation_id = "list_live_channels", tag = "live",
    params(ViewQuery),
    responses(
        (status = 200, description = "A page of channels", body = ChannelPage),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't watch Live TV", body = ApiError),
        (status = 422, description = "A filter can't be read", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn channels(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<ViewQuery>, QueryRejection>,
) -> Response {
    let (live, seeing) = take!(seeing(&state, &headers).await);
    let Ok(Query(query)) = query else { return ApiError::new(ErrorCode::Invalid, "liveTv.notAFilter").into_response() };
    answer(live.channels_for(&seeing, &query.filter(), query.cursor.as_deref(), query.limit.unwrap_or(100)).await)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct PlaceQuery {
    number: String,
    group: Option<Uuid>,
    favorites: Option<bool>,
    recent: Option<bool>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct Place {
    /// The channel's place in the view, from 0; null when it isn't in it.
    place: Option<i64>,
}

/// Where the channel with a number is in a view, for jumping to it.
#[utoipa::path(
    get, path = "/live/channels/place", operation_id = "find_live_channel_place", tag = "live",
    params(PlaceQuery),
    responses(
        (status = 200, description = "Its place", body = Place),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't watch Live TV", body = ApiError),
        (status = 422, description = "A filter can't be read", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn place(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<PlaceQuery>, QueryRejection>,
) -> Response {
    let (live, seeing) = take!(seeing(&state, &headers).await);
    let Ok(Query(query)) = query else { return ApiError::new(ErrorCode::Invalid, "liveTv.notAFilter").into_response() };
    let filter = Filter {
        group: query.group,
        favorites: query.favorites.unwrap_or(false),
        recent: query.recent.unwrap_or(false),
        watched_most: false,
        q: None,
        channel: None,
    };
    answer(live.place_of(&seeing, &filter, &query.number).await.map(|place| Place { place }))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct GuideQuery {
    group: Option<Uuid>,
    favorites: Option<bool>,
    recent: Option<bool>,
    /// The channels watched most in the home this week, most first.
    watched_most: Option<bool>,
    q: Option<String>,
    /// Only this channel's row.
    channel: Option<Uuid>,
    cursor: Option<String>,
    /// Rows, 1 to 100.
    limit: Option<u32>,
    /// The window's start and end, in ms since 1970: at most three days.
    from: i64,
    to: i64,
}

/// A window of the profile's guide: up to 100 rows, and their programs in
/// a window of time.
#[utoipa::path(
    get, path = "/live/guide", operation_id = "get_live_guide", tag = "live",
    params(GuideQuery),
    responses(
        (status = 200, description = "A window of the guide", body = GuidePage),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't watch Live TV", body = ApiError),
        (status = 422, description = "A filter or the window can't be read", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn guide(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<GuideQuery>, QueryRejection>,
) -> Response {
    let (live, seeing) = take!(seeing(&state, &headers).await);
    let Ok(Query(query)) = query else { return ApiError::new(ErrorCode::Invalid, "liveTv.notAFilter").into_response() };
    let filter = Filter {
        group: query.group,
        favorites: query.favorites.unwrap_or(false),
        recent: query.recent.unwrap_or(false),
        watched_most: query.watched_most.unwrap_or(false),
        q: query.q.clone(),
        channel: query.channel,
    };
    let limit = query.limit.unwrap_or(live::GUIDE_ROWS_AT_MOST);
    answer(live.guide_for(&seeing, &filter, query.cursor.as_deref(), limit, query.from, query.to).await)
}

/// Where the profile's guide and channel list open.
#[utoipa::path(
    get, path = "/live/start", operation_id = "get_live_start", tag = "live",
    responses(
        (status = 200, description = "Where it starts", body = Start),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't watch Live TV", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn start(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (live, seeing) = take!(seeing(&state, &headers).await);
    answer(live.start_for(&seeing).await)
}

/// Stars a channel: it's in the profile's Favorites.
#[utoipa::path(
    put, path = "/live/channels/{id}/favorite", operation_id = "add_live_favorite", tag = "live",
    params(("id" = Uuid, Path, description = "The channel's id")),
    responses(
        (status = 204, description = "Starred"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't watch Live TV", body = ApiError),
        (status = 404, description = "There's no such channel the profile sees", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn add_favorite(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    favorite(state, headers, id, true).await
}

/// Unstars a channel.
#[utoipa::path(
    delete, path = "/live/channels/{id}/favorite", operation_id = "remove_live_favorite", tag = "live",
    params(("id" = Uuid, Path, description = "The channel's id")),
    responses(
        (status = 204, description = "Unstarred"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't watch Live TV", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn remove_favorite(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    favorite(state, headers, id, false).await
}

async fn favorite(state: AppState, headers: HeaderMap, id: Result<Path<Uuid>, PathRejection>, on: bool) -> Response {
    let (live, seeing) = take!(seeing(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    match live.set_favorite(&seeing, id, on).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(err),
    }
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pins {
    /// Up to 8 groups, in order.
    groups: Vec<Uuid>,
}

/// Pins groups for the profile to start on, in place of its pins.
#[utoipa::path(
    put, path = "/live/pins", operation_id = "set_live_pins", tag = "live",
    request_body = Pins,
    responses(
        (status = 200, description = "Pinned", body = Pins),
        (status = 400, description = "The body isn't groups", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't watch Live TV", body = ApiError),
        (status = 422, description = "More than 8, or a group it doesn't see", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn set_pins(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<Pins>, JsonRejection>,
) -> Response {
    let (live, seeing) = take!(seeing(&state, &headers).await);
    let Ok(Json(pins)) = request else { return not_a_body() };
    answer(live.set_pins(&seeing, &pins.groups).await.map(|groups| Pins { groups }))
}

/// A channel's logo: JPEG, PNG, WebP or GIF, fetched through its provider
/// the first time it's shown.
#[utoipa::path(
    get, path = "/live/channels/{id}/logo", operation_id = "get_live_logo", tag = "live",
    params(("id" = Uuid, Path, description = "The channel's id")),
    responses(
        (status = 200, description = "The logo", content_type = "image/*"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't watch Live TV", body = ApiError),
        (status = 404, description = "No such channel the profile sees, or it has no logo", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn logo(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let viewer = match state.auth.viewer(&headers).await {
        Some(viewer) => viewer,
        None => return ApiError::unauthorized().into_response(),
    };
    let (live, seeing) = take!(seeing(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    // Administrators see every channel's, for the lineup editor.
    let sees = if viewer.admin { Ok(true) } else { live.sees_channel(&seeing, id).await };
    match sees {
        Ok(true) => {}
        Ok(false) => return ApiError::not_found().into_response(),
        Err(err) => return failed(err),
    }
    match live.logo(id).await {
        Ok(Some(logo)) => {
            let format = metadata::picture::Format::of(&logo.bytes);
            let etag = format!("\"{id}-{}\"", logo.bytes.len());
            crate::artwork::answer(StatusCode::OK, &etag, "private, max-age=86400", format, Body::from(logo.bytes))
        }
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => failed(err),
    }
}
