//! The household's routes ([accounts.md](../../../specs/accounts.md)):
//! the account's own pages (`/account/…`), profiles (`/profiles/…`), and
//! administrators' accounts (`/accounts/…`). Every route is the web
//! client's session's only, never a token's; who may do what is checked
//! by the `accounts` crate itself, from the session read afresh for each
//! request. No answer here carries a profile's limits, labels or birthday:
//! those are the limits' routes', for administrators and main profiles.

use accounts::household::{
    Account, AccountChange, Appearance, AppearanceChange, FontSet, Playing, Profile, ProfileChange, Session, Subtitles,
    TextSize, Theme,
};
use std::collections::HashSet;

use accounts::{Role, SessionViewer};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use context::time::rfc3339;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{PeerAddress, RoleName, device, error};
use crate::error::{ApiError, ErrorCode};
use crate::places::{PlaceView, place_of};
use crate::settings::present;

/// When subtitles show.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SubtitlesName {
    Off,
    /// When the audio isn't in the profile's language.
    Foreign,
    Always,
}

impl From<Subtitles> for SubtitlesName {
    fn from(s: Subtitles) -> Self {
        match s {
            Subtitles::Off => Self::Off,
            Subtitles::Foreign => Self::Foreign,
            Subtitles::Always => Self::Always,
        }
    }
}

impl From<SubtitlesName> for Subtitles {
    fn from(s: SubtitlesName) -> Self {
        match s {
            SubtitlesName::Off => Self::Off,
            SubtitlesName::Foreign => Self::Foreign,
            SubtitlesName::Always => Self::Always,
        }
    }
}

/// A profile's theme (accounts.md#appearance). A client that doesn't know
/// a name (from a newer server) draws Bosh's.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ThemeName {
    Bosh,
    Tide,
    Plum,
    Cocoa,
    Slate,
}

/// A profile's font set. A client that doesn't know a name draws Bosh's.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FontSetName {
    Bosh,
    Plain,
    Clear,
    Marquee,
}

/// A profile's text size: `larger` is the interface's text 15% larger.
/// A client that doesn't know a name draws `standard`.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TextSizeName {
    Standard,
    Larger,
}

/// How Bosh looks for a profile, wherever it watches: its theme, font set
/// and text size, set only by itself. Light or dark is each screen's.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AppearanceView {
    theme: ThemeName,
    fonts: FontSetName,
    size: TextSizeName,
}

impl From<Appearance> for AppearanceView {
    fn from(a: Appearance) -> Self {
        Self {
            theme: match a.theme {
                Theme::Bosh => ThemeName::Bosh,
                Theme::Tide => ThemeName::Tide,
                Theme::Plum => ThemeName::Plum,
                Theme::Cocoa => ThemeName::Cocoa,
                Theme::Slate => ThemeName::Slate,
            },
            fonts: match a.fonts {
                FontSet::Bosh => FontSetName::Bosh,
                FontSet::Plain => FontSetName::Plain,
                FontSet::Clear => FontSetName::Clear,
                FontSet::Marquee => FontSetName::Marquee,
            },
            size: match a.size {
                TextSize::Standard => TextSizeName::Standard,
                TextSize::Larger => TextSizeName::Larger,
            },
        }
    }
}

/// How a profile plays, wherever it watches: set only by itself
/// (playback.md#the-queue).
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlayingView {
    /// What's next in the queue plays after a 10-second count at the
    /// credits.
    autoplay: bool,
}

impl From<Playing> for PlayingView {
    fn from(p: Playing) -> Self {
        Self { autoplay: p.autoplay }
    }
}

/// A profile: who is watching. Never its limits.
#[derive(Serialize, ToSchema)]
pub(crate) struct ProfileView {
    id: Uuid,
    account: Uuid,
    name: String,
    role: RoleName,
    /// The account's main profile.
    main: bool,
    has_pin: bool,
    /// Its picture's address; none without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    picture: Option<String>,
    /// The profile's own language, a BCP 47 tag: titles and summaries', and
    /// audio's and subtitles' unless they're chosen; none for the server's.
    language: Option<String>,
    /// The language Bosh's own words are shown in when Bosh has no
    /// translation for the profile's own (web.md#languages); none for the
    /// browser's.
    interface_language: Option<String>,
    /// Audio's language (playback.md#audio): a BCP 47 tag; `original`
    /// for each work's original language, then the profile's own; none for
    /// the profile's own. After it, the file's default.
    audio_language: Option<String>,
    subtitles: SubtitlesName,
    /// Subtitles' language; none for the profile's own.
    subtitle_language: Option<String>,
    appearance: AppearanceView,
    playing: PlayingView,
    created: String,
}

pub(crate) fn picture_address(id: Uuid, updated: Option<i64>) -> Option<String> {
    updated.map(|v| format!("/api/v1/profiles/{id}/picture?v={v}"))
}

impl From<Profile> for ProfileView {
    fn from(p: Profile) -> Self {
        Self {
            id: p.id,
            account: p.account,
            name: p.name,
            role: p.role.into(),
            main: p.main,
            has_pin: p.has_pin,
            picture: picture_address(p.id, p.picture),
            language: p.language,
            interface_language: p.interface_language,
            audio_language: p.audio_language,
            subtitles: p.subtitles.into(),
            subtitle_language: p.subtitle_language,
            appearance: p.appearance.into(),
            playing: p.playing.into(),
            created: rfc3339(p.created),
        }
    }
}

/// A profile on "Who's watching?".
#[derive(Serialize, ToSchema)]
pub(crate) struct PickView {
    id: Uuid,
    name: String,
    role: RoleName,
    main: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    picture: Option<String>,
    /// It's the profile this session is on.
    current: bool,
    /// Switching to it from this session's profile asks for its PIN.
    pin_needed: bool,
}

/// An account, as administrators and its own main profile see it.
#[derive(Serialize, ToSchema)]
pub(crate) struct AccountView {
    id: Uuid,
    /// The sign-in name.
    name: String,
    /// The household living with the server: its profiles cast to the
    /// home network's devices. The owner's always is.
    home: bool,
    /// When it was disabled; none while it isn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    disabled: Option<String>,
    /// An administrator set its password, which the person changes at
    /// their next sign-in.
    password_change_needed: bool,
    /// It has a password. An account linked through single sign-on may
    /// have none: it signs in only through its link, and its Jellyfin apps
    /// with Quick Connect or an app password.
    password: bool,
    /// Its two-step sign-in is on.
    two_step: bool,
    /// With an authenticator app.
    two_step_app: bool,
    /// Its passkeys that work.
    passkeys: i64,
    /// It has a second step, for Users' filter: two-step on, or a passkey
    /// that works.
    has_second_step: bool,
    /// The server requires two-step sign-in of it: of everyone, and it has
    /// a password. Off, it sets it up at its next sign-in; on, it stays on.
    two_step_required: bool,
    created: String,
    /// When a session or app of it was last used.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_seen: Option<String>,
    /// How many of its profiles are playing something now: a count, never
    /// what. Left out where its sessions' use is hidden (the owner's and
    /// administrators' accounts, to any other administrator), and while
    /// playing can't be told.
    #[serde(skip_serializing_if = "Option::is_none")]
    watching: Option<u32>,
    /// Its profiles, the main profile first.
    profiles: Vec<ProfileView>,
    /// The most profiles an account may have, for "4 of 50".
    profiles_at_most: i64,
}

impl AccountView {
    /// `a`, with how many of its profiles are among `live`, those playing
    /// now, when that's known.
    fn new(a: Account, live: Option<&HashSet<Uuid>>) -> Self {
        let watching = live.filter(|_| a.sessions_seen).map(|live| {
            let watching = a.profiles.iter().filter(|p| live.contains(&p.id)).count();
            u32::try_from(watching).unwrap_or(u32::MAX)
        });
        Self {
            id: a.id,
            name: a.name,
            home: a.home,
            disabled: a.disabled.map(rfc3339),
            password_change_needed: a.password_change_needed,
            password: a.password,
            two_step: a.two_step,
            two_step_app: a.two_step_app,
            passkeys: a.passkeys,
            has_second_step: a.two_step || a.passkeys > 0,
            two_step_required: a.two_step_required,
            created: rfc3339(a.created),
            last_seen: a.last_seen.map(rfc3339),
            watching,
            profiles: a.profiles.into_iter().map(ProfileView::from).collect(),
            profiles_at_most: accounts::PROFILES_AT_MOST,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct SessionProfile {
    id: Uuid,
    name: String,
}

/// A browser signed in to the account.
#[derive(Serialize, ToSchema)]
pub(crate) struct SessionView {
    id: Uuid,
    /// The profile it's on now.
    profile: SessionProfile,
    /// Its browser and system, as it says.
    user_agent: String,
    /// Where it signed in from.
    address: String,
    /// Whether the device counted as home when it signed in.
    home_network: bool,
    /// Where its address is (ops.md#places-for-addresses); none for an
    /// address that isn't one.
    place: Option<PlaceView>,
    created: String,
    last_used: String,
    /// It's this session.
    current: bool,
}

/// Whether `address`, as a session keeps it, is at home on a server on
/// `home` ([`places::network::counts_home`]).
pub(crate) fn on_home_network(home: &places::Home, address: &str, path_home: Option<bool>) -> bool {
    places::network::counts_home(path_home, address.parse().ok(), home).unwrap_or(false)
}

fn session_view(state: &AppState, home: &places::Home, s: Session, current: Uuid) -> SessionView {
    SessionView {
        current: s.id == current,
        home_network: on_home_network(home, &s.address, s.path_home),
        place: place_of(state, s.path_home, &s.address),
        id: s.id,
        profile: SessionProfile { id: s.profile, name: s.profile_name },
        user_agent: s.user_agent,
        address: s.address,
        created: rfc3339(s.created),
        last_used: rfc3339(s.last_used),
    }
}

/// Accounts as answers say them, with how many of each one's profiles are
/// playing now.
fn account_views(state: &AppState) -> impl Fn(Account) -> AccountView {
    let live: Option<HashSet<Uuid>> = state.playback.get().map(|p| p.playing_profiles().into_iter().collect());
    move |a| AccountView::new(a, live.as_ref())
}

fn answer<T, V: Serialize>(result: Result<T, accounts::AccountsError>, view: impl FnOnce(T) -> V) -> Response {
    match result {
        Ok(value) => Json(view(value)).into_response(),
        Err(err) => error(err),
    }
}

fn done(result: Result<(), accounts::AccountsError>) -> Response {
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => error(err),
    }
}

// The account's own pages ---------------------------------------------------

/// The account signed in, with its profiles: for its main profile.
#[utoipa::path(
    get,
    path = "/account",
    operation_id = "get_account",
    tag = "account",
    responses(
        (status = 200, description = "The account", body = AccountView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the account's main profile", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn own_account(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = with_session!(state, headers);
    answer(state.accounts.account(&viewer, viewer.account).await, account_views(&state))
}

/// The account's profiles, for "Who's watching?": with whether switching
/// to each asks for its PIN. Any profile of the account.
#[utoipa::path(
    get,
    path = "/account/profiles",
    operation_id = "list_account_profiles",
    tag = "account",
    responses(
        (status = 200, description = "The account's profiles, the main profile first", body = Vec<PickView>),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn own_profiles(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = with_session!(state, headers);
    answer(state.accounts.profiles_to_switch_to(&viewer).await, |profiles| {
        profiles
            .into_iter()
            .map(|(p, pin_needed)| PickView {
                current: p.id == viewer.profile,
                picture: picture_address(p.id, p.picture),
                id: p.id,
                name: p.name,
                role: p.role.into(),
                main: p.main,
                pin_needed,
            })
            .collect::<Vec<_>>()
    })
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewProfile {
    /// 1 to 64 characters.
    name: String,
}

/// Adds a profile to the account, from its main profile. It's a member,
/// and starts at the main profile's limits.
#[utoipa::path(
    post,
    path = "/account/profiles",
    operation_id = "add_account_profile",
    tag = "account",
    request_body = NewProfile,
    responses(
        (status = 201, description = "Added", body = ProfileView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the account's main profile", body = ApiError),
        (status = 409, description = "`too_many_profiles`", body = ApiError),
        (status = 422, description = "The name can't be used", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn add_own_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<NewProfile>,
) -> Response {
    let viewer = with_session!(state, headers);
    created(state.accounts.add_profile(&viewer, viewer.account, &request.name).await)
}

fn created(result: Result<Profile, accounts::AccountsError>) -> Response {
    match result {
        Ok(profile) => (StatusCode::CREATED, Json(ProfileView::from(profile))).into_response(),
        Err(err) => error(err),
    }
}

/// The account's sessions, most recently used first: for its main profile.
#[utoipa::path(
    get,
    path = "/account/sessions",
    operation_id = "list_account_sessions",
    tag = "account",
    responses(
        (status = 200, description = "The sessions", body = Vec<SessionView>),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the account's main profile", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn own_sessions(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = with_session!(state, headers);
    sessions_of(&state, &viewer, viewer.account).await
}

async fn sessions_of(state: &AppState, viewer: &SessionViewer, account: Uuid) -> Response {
    answer(state.accounts.sessions(viewer, account).await, |sessions| {
        let home = crate::places::home(state);
        sessions.into_iter().map(|s| session_view(state, &home, s, viewer.session)).collect::<Vec<_>>()
    })
}

/// Signs one of the account's sessions out: from its main profile.
#[utoipa::path(
    delete,
    path = "/account/sessions/{id}",
    operation_id = "end_account_session",
    tag = "account",
    params(("id" = Uuid, Path, description = "The session")),
    responses(
        (status = 204, description = "Signed out"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the account's main profile", body = ApiError),
        (status = 404, description = "No such session of the account", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn end_own_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let viewer = with_session!(state, headers);
    done(state.accounts.end_session(&viewer, viewer.account, id).await)
}

/// Signs out everywhere else: the account's other sessions and its
/// Jellyfin apps. This session stays.
#[utoipa::path(
    post,
    path = "/account/sign-out-everywhere",
    operation_id = "sign_out_everywhere",
    tag = "account",
    responses(
        (status = 204, description = "Signed out everywhere else"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the account's main profile", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn own_sign_out_everywhere(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = with_session!(state, headers);
    done(state.accounts.sign_out_everywhere(&viewer, viewer.account).await)
}

fn yes() -> bool {
    true
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PasswordChange {
    /// The current password. An account with no password (linked through
    /// single sign-on) sends none: it sets one once its identity was
    /// confirmed recently, through the provider (`confirmation_required`
    /// until it is).
    #[serde(default)]
    current: String,
    /// The second step, where the account's two-step sign-in is on: a code
    /// from the authenticator app, or a recovery code.
    #[serde(default)]
    code: Option<String>,
    /// Or one of the account's passkeys as the second step, answering the
    /// challenge of `POST /account/passkeys/challenge`.
    #[serde(default)]
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    passkey: Option<serde_json::Value>,
    new: String,
    /// Sign out everywhere else: other sessions and Jellyfin apps. True
    /// unless sent false.
    #[serde(default = "yes")]
    sign_out_elsewhere: bool,
}

/// Changes the account's password, with the current one, from its main
/// profile (accounts.md#passwords). This session stays signed in.
#[utoipa::path(
    post,
    path = "/account/password",
    operation_id = "change_password",
    tag = "account",
    request_body = PasswordChange,
    responses(
        (status = 204, description = "Changed"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the account's main profile, or `confirmation_required` for an account with no password", body = ApiError),
        (status = 422, description = "`wrong_password`, `wrong_code` where two-step is on, or the new one can't be used", body = ApiError),
        (status = 429, description = "Too many attempts; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn change_password(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<PasswordChange>,
) -> Response {
    let viewer = with_session!(state, headers);
    let device = device(&headers, address);
    done(
        state
            .accounts
            .change_password(
                &viewer,
                &request.current,
                crate::two_step::given(request.code.as_deref(), request.passkey.as_ref(), viewer.session),
                &request.new,
                request.sign_out_elsewhere,
                &device,
            )
            .await,
    )
}

// Profiles --------------------------------------------------------------------

/// A profile: for itself, its account's main profile, or an administrator.
#[utoipa::path(
    get,
    path = "/profiles/{id}",
    operation_id = "get_profile",
    tag = "account",
    params(("id" = Uuid, Path, description = "The profile")),
    responses(
        (status = 200, description = "The profile", body = ProfileView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile of the account, or administration needs confirming", body = ApiError),
        (status = 404, description = "Not there, or another account's", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn get_profile(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let viewer = with_session!(state, headers);
    answer(state.accounts.profile(&viewer, id).await, ProfileView::from)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProfileChangeRequest {
    /// 1 to 64 characters.
    name: Option<String>,
    /// The profile's own BCP 47 language; null for the server's.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    language: Option<Option<String>>,
    /// The BCP 47 language Bosh's own words are shown in when Bosh has no
    /// translation for the profile's own; null for the browser's.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    interface_language: Option<Option<String>>,
    /// Audio's language: a BCP 47 tag; `original` for each work's
    /// original language, then the profile's own; null for the profile's
    /// own.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    audio_language: Option<Option<String>>,
    subtitles: Option<SubtitlesName>,
    /// Subtitles' language; null for the profile's own.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    subtitle_language: Option<Option<String>>,
    /// Its theme, font set and text size: only what changes. The profile's
    /// own alone, from its own session; refused from any other's.
    appearance: Option<AppearanceChangeRequest>,
    /// How it plays: only what changes. The profile's own alone, as its
    /// appearance.
    playing: Option<PlayingChangeRequest>,
}

/// A change to how a profile plays: each left out to keep it.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlayingChangeRequest {
    /// What's next in the queue plays after a 10-second count at the
    /// credits.
    autoplay: Option<bool>,
}

/// A change to a profile's appearance: each a name from its list, or left
/// out to keep it. A name not in the list is refused, naming the field.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AppearanceChangeRequest {
    #[schema(value_type = Option<ThemeName>)]
    theme: Option<String>,
    #[schema(value_type = Option<FontSetName>)]
    fonts: Option<String>,
    #[schema(value_type = Option<TextSizeName>)]
    size: Option<String>,
    /// Which of the page's choices this is: a part (theme, font set, text
    /// size) a later choice of the same page's set already is let be, so
    /// the last choice wins however the requests arrive.
    order: Option<ChoiceOrder>,
}

/// A choice's place among those of one page (a tab, from when it loaded
/// until it closes or reloads).
#[derive(Deserialize, ToSchema, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChoiceOrder {
    /// The page's own id, new each time it loads.
    page: Uuid,
    /// The choice's number, larger for each later choice of the page.
    n: u64,
}

/// How many pages' latest choices are kept before they start afresh.
const ORDER_KEPT: usize = 4096;

/// Changes a profile's name and languages: by itself, its account's main
/// profile or an administrator; and its appearance, by itself alone. A
/// change of appearance goes out as `profile_changed`, to the profile's
/// other open clients.
#[utoipa::path(
    patch,
    path = "/profiles/{id}",
    operation_id = "change_profile",
    tag = "account",
    params(("id" = Uuid, Path, description = "The profile")),
    request_body = ProfileChangeRequest,
    responses(
        (status = 200, description = "Changed", body = ProfileView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not allowed: `details.reason` says why", body = ApiError),
        (status = 404, description = "Not there, or another account's", body = ApiError),
        (status = 422, description = "A field can't be used", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn change_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(request): Json<ProfileChangeRequest>,
) -> Response {
    let viewer = with_session!(state, headers);
    let order = request.appearance.as_ref().and_then(|a| a.order);
    let mut change = ProfileChange {
        name: request.name,
        language: request.language,
        interface_language: request.interface_language,
        audio_language: request.audio_language,
        subtitles: request.subtitles.map(Subtitles::from),
        subtitle_language: request.subtitle_language,
        appearance: request
            .appearance
            .map(|a| AppearanceChange { theme: a.theme, fonts: a.fonts, size: a.size })
            .unwrap_or_default(),
        autoplay: request.playing.and_then(|p| p.autoplay),
    };
    // A choice in its page's order: held across the check and the write,
    // so an older choice can't land after a later one.
    let mut latest = match order {
        Some(_) if !change.appearance.is_empty() => Some(state.appearance_order.lock().await),
        _ => None,
    };
    let key = order.map(|o| (id, viewer.session, o.page));
    if let (Some(taken), Some(order), Some(key)) = (latest.as_deref(), order, key) {
        // Each part a later choice of the page's set already stands; a
        // name not in its list is still refused, as any other.
        let [theme, fonts, size] = taken.standing(&key);
        let looks = &mut change.appearance;
        if theme > order.n && looks.theme.as_deref().is_some_and(|n| Theme::from_name(n).is_some()) {
            looks.theme = None;
        }
        if fonts > order.n && looks.fonts.as_deref().is_some_and(|n| FontSet::from_name(n).is_some()) {
            looks.fonts = None;
        }
        if size > order.n && looks.size.as_deref().is_some_and(|n| TextSize::from_name(n).is_some()) {
            looks.size = None;
        }
    }
    let parts =
        [change.appearance.theme.is_some(), change.appearance.fonts.is_some(), change.appearance.size.is_some()];
    let looks = !change.appearance.is_empty();
    let languages = change.language.is_some() || change.interface_language.is_some();
    let changed = state.accounts.change_profile(&viewer, id, change).await;
    // Taken: its parts are the page's latest now. A refused one counts for nothing.
    if let (Some(taken), Some(order), Some(key), Ok(_)) = (latest.as_deref_mut(), order, key, &changed) {
        taken.take(key, order.n, parts, ORDER_KEPT);
    }
    drop(latest);
    if looks && let Ok(profile) = &changed {
        state.hub.publish(crate::Event::profile_changed(
            profile.id,
            Some(AppearanceView::from(profile.appearance)),
            None,
        ));
    }
    if languages && let Ok(profile) = &changed {
        state.hub.publish(crate::Event::languages_changed(profile.id));
    }
    answer(changed, ProfileView::from)
}

/// Tells the profile's open clients its picture as it is now
/// (`profile_changed`), so each redraws it at once.
fn publish_picture(state: &AppState, profile: &Profile) {
    state.hub.publish(crate::Event::profile_changed(
        profile.id,
        None,
        Some(picture_address(profile.id, profile.picture)),
    ));
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RoleRequest {
    /// Administrator or member.
    role: RoleName,
}

/// Makes a profile an administrator or a member: the owner's alone
/// (accounts.md#roles). A profile is an administrator only while its
/// account's main profile is one; a main profile made a member takes its
/// account's other administrators with it.
#[utoipa::path(
    put,
    path = "/profiles/{id}/role",
    operation_id = "set_role",
    tag = "users",
    params(("id" = Uuid, Path, description = "The profile")),
    request_body = RoleRequest,
    responses(
        (status = 200, description = "Changed", body = ProfileView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not allowed: `details.reason` says why", body = ApiError),
        (status = 404, description = "No such profile", body = ApiError),
        (status = 422, description = "Not administrator or member", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn set_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(request): Json<RoleRequest>,
) -> Response {
    let viewer = with_session!(state, headers);
    answer(state.accounts.set_role(&viewer, id, Role::from(request.role)).await, ProfileView::from)
}

/// Deletes a profile and its data: by its account's main profile, or an
/// administrator (the owner, for an administrator's profile). The main
/// profile goes only with its account.
#[utoipa::path(
    delete,
    path = "/profiles/{id}",
    operation_id = "delete_profile",
    tag = "account",
    params(("id" = Uuid, Path, description = "The profile")),
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not allowed: `details.reason` says why", body = ApiError),
        (status = 404, description = "Not there, or another account's", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn delete_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let viewer = with_session!(state, headers);
    let deleted = state.accounts.delete_profile(&viewer, id).await;
    if deleted.is_ok() {
        crate::requests::release_soon(&state).await;
    }
    done(deleted)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PinRequest {
    /// 4 to 6 digits.
    pin: String,
}

/// Sets or changes a profile's PIN: by the profile itself or its account's
/// main profile, who is never asked for it.
#[utoipa::path(
    put,
    path = "/profiles/{id}/pin",
    operation_id = "set_pin",
    tag = "account",
    params(("id" = Uuid, Path, description = "The profile")),
    request_body = PinRequest,
    responses(
        (status = 204, description = "Set"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the profile or its account's main profile", body = ApiError),
        (status = 404, description = "Not there, or another account's", body = ApiError),
        (status = 422, description = "Not 4 to 6 digits", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn set_pin(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(request): Json<PinRequest>,
) -> Response {
    let viewer = with_session!(state, headers);
    done(state.accounts.set_pin(&viewer, id, &request.pin).await)
}

/// Removes a profile's PIN: by the profile itself, its account's main
/// profile, or an administrator.
#[utoipa::path(
    delete,
    path = "/profiles/{id}/pin",
    operation_id = "remove_pin",
    tag = "account",
    params(("id" = Uuid, Path, description = "The profile")),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile of the account (`not_yours`), another administrator's household (`owner_only`), or administration needs confirming", body = ApiError),
        (status = 404, description = "Not there, or another account's", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn remove_pin(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let viewer = with_session!(state, headers);
    done(state.accounts.remove_pin(&viewer, id).await)
}

/// A profile's picture: for its account's profiles and administrators.
#[utoipa::path(
    get,
    path = "/profiles/{id}/picture",
    operation_id = "get_profile_picture",
    tag = "account",
    params(("id" = Uuid, Path, description = "The profile")),
    responses(
        (status = 200, description = "The picture", content_type = "image/*", body = Vec<u8>),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "No picture, or not the asker's to see", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn get_picture(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let viewer = with_session!(state, headers);
    match state.accounts.picture(&viewer, id).await {
        Ok(picture) => {
            let mut response = picture.bytes.into_response();
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(picture.content_type));
            // Its address changes with it (`?v=`).
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
            headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(metadata::blobs::SANDBOX));
            response
        }
        Err(accounts::AccountsError::NotFound) => {
            ApiError::new(ErrorCode::NotFound, "household.pictureNotFound").into_response()
        }
        Err(err) => error(err),
    }
}

/// Sets a profile's picture, as the request's body (a PNG, JPEG or WebP of
/// at most 1 MiB): by the profile itself or its account's main profile.
/// The profile's open clients are told (`profile_changed`).
#[utoipa::path(
    put,
    path = "/profiles/{id}/picture",
    operation_id = "set_profile_picture",
    tag = "account",
    params(("id" = Uuid, Path, description = "The profile")),
    request_body(content = Vec<u8>, content_type = "image/*", description = "The picture"),
    responses(
        (status = 200, description = "Set", body = ProfileView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the profile or its account's main profile", body = ApiError),
        (status = 404, description = "Not there, or another account's", body = ApiError),
        (status = 413, description = "Over 1 MiB", body = ApiError),
        (status = 422, description = "Not a PNG, JPEG or WebP", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn set_picture(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> Response {
    let viewer = with_session!(state, headers);
    if let Err(err) = state.accounts.set_picture(&viewer, id, body.to_vec()).await {
        return error(err);
    }
    let profile = state.accounts.profile(&viewer, id).await;
    if let Ok(profile) = &profile {
        publish_picture(&state, profile);
    }
    answer(profile, ProfileView::from)
}

/// Removes a profile's picture: by the profile itself, its account's main
/// profile, or an administrator. The profile's open clients are told
/// (`profile_changed`).
#[utoipa::path(
    delete,
    path = "/profiles/{id}/picture",
    operation_id = "remove_profile_picture",
    tag = "account",
    params(("id" = Uuid, Path, description = "The profile")),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile of the account (`not_yours`), another administrator's household (`owner_only`), or administration needs confirming", body = ApiError),
        (status = 404, description = "Not there, or another account's", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn remove_picture(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let viewer = with_session!(state, headers);
    let removed = state.accounts.remove_picture(&viewer, id).await;
    if removed.is_ok()
        && let Ok(profile) = state.accounts.profile(&viewer, id).await
    {
        publish_picture(&state, &profile);
    }
    done(removed)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnershipRequest {
    /// The owner's password.
    password: String,
    /// The owner's second step, where their two-step sign-in is on.
    #[serde(default)]
    code: Option<String>,
    /// Or one of the account's passkeys as the second step, answering the
    /// challenge of `POST /account/passkeys/challenge`.
    #[serde(default)]
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    passkey: Option<serde_json::Value>,
}

/// Hands ownership to this profile: another account's main profile that's
/// an administrator. The owner's alone, with their password; they stay an
/// administrator.
#[utoipa::path(
    post,
    path = "/profiles/{id}/ownership",
    operation_id = "hand_over_ownership",
    tag = "users",
    params(("id" = Uuid, Path, description = "The new owner's profile")),
    request_body = OwnershipRequest,
    responses(
        (status = 204, description = "Handed over"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the owner, or administration needs confirming", body = ApiError),
        (status = 404, description = "No such profile", body = ApiError),
        (status = 409, description = "`not_an_administrator`, or `disabled`", body = ApiError),
        (status = 422, description = "`wrong_password`, or `wrong_code` where the owner's two-step is on", body = ApiError),
        (status = 429, description = "Too many attempts; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn hand_over(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(request): Json<OwnershipRequest>,
) -> Response {
    let viewer = with_session!(state, headers);
    let device = device(&headers, address);
    let given = crate::two_step::given(request.code.as_deref(), request.passkey.as_ref(), viewer.session);
    done(state.accounts.hand_over(&viewer, id, &request.password, given, &device).await)
}

// Administrators' accounts ----------------------------------------------------

/// Every account, with its profiles: for administrators.
#[utoipa::path(
    get,
    path = "/accounts",
    operation_id = "list_accounts",
    tag = "users",
    responses(
        (status = 200, description = "The accounts", body = Vec<AccountView>),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn list_accounts(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = with_session!(state, headers);
    answer(state.accounts.accounts(&viewer).await, |accounts| {
        accounts.into_iter().map(account_views(&state)).collect::<Vec<_>>()
    })
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewAccount {
    email: Option<String>,
    /// The sign-in name.
    name: String,
    /// The password to give them: they choose their own when they first
    /// sign in.
    password: String,
    /// The main profile's name; the sign-in name if left out.
    profile_name: Option<String>,
}

/// Makes an account directly, for administrators: a member with every
/// library and no age limit, who chooses their own password at their first
/// sign-in.
#[utoipa::path(
    post,
    path = "/accounts",
    operation_id = "make_account",
    tag = "users",
    request_body = NewAccount,
    responses(
        (status = 201, description = "Made", body = AccountView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, administration needs confirming, or `password_sign_in_off`: invite them to join through the provider", body = ApiError),
        (status = 422, description = "A name or the password can't be used", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn make_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<NewAccount>,
) -> Response {
    let viewer = with_session!(state, headers);
    let email = take!(crate::email::optional(request.email.as_deref()));
    match state
        .accounts
        .make_account_with_email(&viewer, &request.name, &request.password, request.profile_name.as_deref(), email)
        .await
    {
        Ok(account) => {
            crate::email::start_sending(&state, viewer.account, account.id, email);
            (StatusCode::CREATED, Json(account_views(&state)(account))).into_response()
        }
        Err(err) => error(err),
    }
}

/// One account, with its profiles: for administrators, or its own main
/// profile.
#[utoipa::path(
    get,
    path = "/accounts/{id}",
    operation_id = "get_account_by_id",
    tag = "users",
    params(("id" = Uuid, Path, description = "The account")),
    responses(
        (status = 200, description = "The account", body = AccountView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not allowed, or administration needs confirming", body = ApiError),
        (status = 404, description = "No such account", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn get_account(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let viewer = with_session!(state, headers);
    answer(state.accounts.account(&viewer, id).await, account_views(&state))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AccountChangeRequest {
    /// The sign-in name.
    name: Option<String>,
    /// Lives here: its profiles cast to the home network's devices.
    home: Option<bool>,
    /// Disabled: signed out everywhere at once, and kept out until enabled.
    disabled: Option<bool>,
}

/// Changes an account's sign-in name, home, or whether it's disabled: for
/// administrators (the owner, for an account with an administrator). The
/// owner's account is always home and never disabled.
#[utoipa::path(
    patch,
    path = "/accounts/{id}",
    operation_id = "change_account",
    tag = "users",
    params(("id" = Uuid, Path, description = "The account")),
    request_body = AccountChangeRequest,
    responses(
        (status = 200, description = "Changed", body = AccountView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not allowed: `details.reason` says why", body = ApiError),
        (status = 404, description = "No such account", body = ApiError),
        (status = 422, description = "The name can't be used", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(request): Json<AccountChangeRequest>,
) -> Response {
    let viewer = with_session!(state, headers);
    let change = AccountChange { name: request.name, home: request.home, disabled: request.disabled };
    answer(state.accounts.change_account(&viewer, id, change).await, account_views(&state))
}

/// Deletes an account, its profiles and their data: for administrators
/// (the owner, for an account with an administrator). Never the owner's,
/// nor one's own.
#[utoipa::path(
    delete,
    path = "/accounts/{id}",
    operation_id = "delete_account",
    tag = "users",
    params(("id" = Uuid, Path, description = "The account")),
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not allowed: `details.reason` says why", body = ApiError),
        (status = 404, description = "No such account", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn delete_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let viewer = with_session!(state, headers);
    let deleted = state.accounts.delete_account(&viewer, id).await;
    if deleted.is_ok() {
        crate::requests::release_soon(&state).await;
    }
    done(deleted)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PasswordSet {
    /// The password to give them: they choose their own at their next
    /// sign-in.
    password: String,
}

/// Sets a new password for someone else's account: for administrators (the
/// owner, for an account with an administrator). It signs the account out
/// everywhere.
#[utoipa::path(
    post,
    path = "/accounts/{id}/password",
    operation_id = "set_account_password",
    tag = "users",
    params(("id" = Uuid, Path, description = "The account")),
    request_body = PasswordSet,
    responses(
        (status = 204, description = "Set, and signed out everywhere"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not allowed: `details.reason` says why", body = ApiError),
        (status = 404, description = "No such account", body = ApiError),
        (status = 422, description = "The password can't be used", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn set_account_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(request): Json<PasswordSet>,
) -> Response {
    let viewer = with_session!(state, headers);
    done(state.accounts.set_password(&viewer, id, &request.password).await)
}

/// Adds a profile to an account: for administrators, or its main profile.
/// It's a member, and starts at the main profile's limits.
#[utoipa::path(
    post,
    path = "/accounts/{id}/profiles",
    operation_id = "add_profile",
    tag = "users",
    params(("id" = Uuid, Path, description = "The account")),
    request_body = NewProfile,
    responses(
        (status = 201, description = "Added", body = ProfileView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not allowed, or administration needs confirming", body = ApiError),
        (status = 404, description = "No such account", body = ApiError),
        (status = 409, description = "`too_many_profiles`", body = ApiError),
        (status = 422, description = "The name can't be used", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn add_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(request): Json<NewProfile>,
) -> Response {
    let viewer = with_session!(state, headers);
    created(state.accounts.add_profile(&viewer, id, &request.name).await)
}

/// An account's sessions: for administrators, or its own main profile. The
/// owner's and administrators' accounts' sessions are the owner's alone:
/// not found to other administrators.
#[utoipa::path(
    get,
    path = "/accounts/{id}/sessions",
    operation_id = "list_account_sessions_by_id",
    tag = "users",
    params(("id" = Uuid, Path, description = "The account")),
    responses(
        (status = 200, description = "The sessions", body = Vec<SessionView>),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not allowed, or administration needs confirming", body = ApiError),
        (status = 404, description = "No such account, or the owner's or an administrator's to anyone but the owner", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn account_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let viewer = with_session!(state, headers);
    sessions_of(&state, &viewer, id).await
}

/// Signs one of an account's sessions out: for its own main profile, or
/// administrators (the owner, for an account with an administrator, which
/// is not found to others).
#[utoipa::path(
    delete,
    path = "/accounts/{id}/sessions/{session}",
    operation_id = "end_account_session_by_id",
    tag = "users",
    params(
        ("id" = Uuid, Path, description = "The account"),
        ("session" = Uuid, Path, description = "The session"),
    ),
    responses(
        (status = 204, description = "Signed out"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not allowed, or administration needs confirming", body = ApiError),
        (status = 404, description = "No such account or session, or the owner's or an administrator's to anyone but the owner", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn end_account_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, session_id)): Path<(Uuid, Uuid)>,
) -> Response {
    let viewer = with_session!(state, headers);
    done(state.accounts.end_session(&viewer, id, session_id).await)
}

/// Signs an account out everywhere: its sessions and Jellyfin apps (but
/// this session, when it's the account's own). For its own main profile,
/// or administrators (the owner, for an account with an administrator,
/// which is not found to others).
#[utoipa::path(
    post,
    path = "/accounts/{id}/sign-out-everywhere",
    operation_id = "sign_account_out_everywhere",
    tag = "users",
    params(("id" = Uuid, Path, description = "The account")),
    responses(
        (status = 204, description = "Signed out everywhere"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not allowed, or administration needs confirming", body = ApiError),
        (status = 404, description = "No such account, or the owner's or an administrator's to anyone but the owner", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn account_sign_out_everywhere(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let viewer = with_session!(state, headers);
    done(state.accounts.sign_out_everywhere(&viewer, id).await)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProfileLibrariesRequest {
    /// The profile's own order of the libraries, each once; those left out
    /// go after, in the shared order. Null follows the shared order.
    #[serde(default)]
    order: Option<Vec<Uuid>>,
    /// The libraries it hides from its Home and navigation.
    #[serde(default)]
    hidden: Vec<Uuid>,
}

/// Sets a profile's own order of the libraries, and those it hides from its
/// Home and navigation (catalog.md#peoples-data): by the profile itself or
/// its account's main profile. `GET /libraries` lists them so. An order
/// of null follows the shared order again ("Use the shared order"); to
/// show or hide a library alone, keeping the order, use
/// `PUT /profiles/{id}/libraries/hidden`.
#[utoipa::path(
    put,
    path = "/profiles/{id}/libraries",
    operation_id = "set_profile_libraries",
    tag = "account",
    params(("id" = Uuid, Path, description = "The profile")),
    request_body = ProfileLibrariesRequest,
    responses(
        (status = 204, description = "Set"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the profile or its account's main profile (`not_yours`, also to an administrator for another account's)", body = ApiError),
        (status = 404, description = "Not there, or another account's to anyone but an administrator", body = ApiError),
        (status = 422, description = "Not a library, or one twice", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn set_libraries(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(request): Json<ProfileLibrariesRequest>,
) -> Response {
    let viewer = with_session!(state, headers);
    if let Err(err) = state.accounts.may_set_for(&viewer, id).await {
        return error(err);
    }
    if let Some(refused) = too_many(request.order.as_deref().unwrap_or_default(), &request.hidden) {
        return refused;
    }
    libraries_set(state.catalog.set_profile_libraries(id, request.order.as_deref(), &request.hidden).await)
}

/// More libraries than a request names: refused before any is looked up.
fn too_many(order: &[Uuid], hidden: &[Uuid]) -> Option<Response> {
    (order.len() > crate::libraries::LIBRARIES_AT_MOST || hidden.len() > crate::libraries::LIBRARIES_AT_MOST)
        .then(|| ApiError::invalid("libraries", "libraries.moreThanThereAre").into_response())
}

fn libraries_set(result: Result<(), catalog::CatalogError>) -> Response {
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => ApiError::refused_or(&err, || {
            tracing::error!("a profile's libraries can't be set: {err}");
            ApiError::new(ErrorCode::Internal, "libraries.unreadable").into_response()
        }),
    }
}

/// A profile's libraries, as its own page sets them.
#[derive(Serialize, ToSchema)]
pub(crate) struct ProfileLibrariesView {
    /// The libraries it sees, in its order, each saying whether it hides
    /// them from its Home and navigation.
    items: Vec<crate::libraries::LibraryInfo>,
    /// It has an order of its own among the libraries it sees; otherwise
    /// it follows the shared one.
    own_order: bool,
}

/// A profile's libraries, those its limits let it see, in its own order
/// (or the shared one), each saying whether it hides it: for the profile
/// itself or its account's main profile.
#[utoipa::path(
    get,
    path = "/profiles/{id}/libraries",
    operation_id = "get_profile_libraries",
    tag = "account",
    params(("id" = Uuid, Path, description = "The profile")),
    responses(
        (status = 200, description = "Its libraries", body = ProfileLibrariesView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the profile or its account's main profile (`not_yours`, also to an administrator for another account's)", body = ApiError),
        (status = 404, description = "Not there, or another account's to anyone but an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get_libraries(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let viewer = with_session!(state, headers);
    let profile = match state.accounts.may_set_for(&viewer, id).await {
        Ok(profile) => profile,
        Err(err) => return error(err),
    };
    let target = crate::Viewer { account: profile.account, profile: profile.id, admin: profile.role.is_admin() };
    let effective = take!(crate::profile_limits::effective(&state, &target).await);
    match state.catalog.profile_libraries(id).await {
        Ok(libraries) => {
            let seen: Vec<_> = libraries.into_iter().filter(|l| effective.access.sees_library(l.library.id)).collect();
            let own_order = seen.iter().any(|l| l.placed);
            let ids: Vec<Uuid> = seen.iter().map(|l| l.library.id).collect();
            let works = crate::libraries::work_counts(&state, &effective.access, &ids).await;
            let items = seen.into_iter().map(|l| crate::libraries::LibraryInfo::of(l, works.as_ref())).collect();
            Json(ProfileLibrariesView { items, own_order }).into_response()
        }
        Err(err) => {
            tracing::error!("a profile's libraries can't be read: {err}");
            ApiError::new(ErrorCode::Internal, "libraries.unreadable").into_response()
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct HiddenLibrariesRequest {
    /// The libraries it hides from its Home and navigation; the rest show.
    hidden: Vec<Uuid>,
}

/// Sets which of the libraries it sees a profile hides from its Home and
/// navigation, keeping its order (its own, or the shared one it follows):
/// by the profile itself or its account's main profile. Libraries its
/// limits keep from it keep whether they're hidden.
#[utoipa::path(
    put,
    path = "/profiles/{id}/libraries/hidden",
    operation_id = "set_profile_hidden_libraries",
    tag = "account",
    params(("id" = Uuid, Path, description = "The profile")),
    request_body = HiddenLibrariesRequest,
    responses(
        (status = 204, description = "Set"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the profile or its account's main profile (`not_yours`, also to an administrator for another account's)", body = ApiError),
        (status = 404, description = "Not there, or another account's to anyone but an administrator", body = ApiError),
        (status = 422, description = "Not a library it sees", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn set_hidden_libraries(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(request): Json<HiddenLibrariesRequest>,
) -> Response {
    let viewer = with_session!(state, headers);
    let profile = match state.accounts.may_set_for(&viewer, id).await {
        Ok(profile) => profile,
        Err(err) => return error(err),
    };
    if let Some(refused) = too_many(&[], &request.hidden) {
        return refused;
    }
    let target = crate::Viewer { account: profile.account, profile: profile.id, admin: profile.role.is_admin() };
    let effective = take!(crate::profile_limits::effective(&state, &target).await);
    libraries_set(state.catalog.set_hidden_libraries(id, &effective.access, &request.hidden).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Accounts writes the Subtitles setting's names and catalog reads
    /// them for playback: each must read back as the setting it is.
    #[test]
    fn the_subtitles_setting_reads_back_as_it_was_stored() {
        use catalog::SubtitlesShow;
        for (setting, plays) in [
            (Subtitles::Off, SubtitlesShow::Off),
            (Subtitles::Foreign, SubtitlesShow::Foreign),
            (Subtitles::Always, SubtitlesShow::Always),
        ] {
            assert_eq!(SubtitlesShow::stored(setting.name()), plays, "{}", setting.name());
            assert_eq!(Subtitles::from_name(setting.name()), Some(setting));
        }
        assert_eq!(Subtitles::default().name(), "foreign");
        assert_eq!(SubtitlesShow::default(), SubtitlesShow::Foreign, "a new profile's, both ways");
    }

    #[test]
    fn an_account_says_how_many_of_its_profiles_watch_never_what() {
        let profile = |id: u128| Profile {
            id: Uuid::from_u128(id),
            account: Uuid::from_u128(1),
            name: format!("profile {id}"),
            role: Role::Member,
            main: id == 2,
            has_pin: false,
            picture: None,
            language: None,
            interface_language: None,
            audio_language: None,
            subtitles: Subtitles::Foreign,
            subtitle_language: None,
            appearance: Appearance::default(),
            playing: Playing::default(),
            created: 0,
        };
        let account = Account {
            id: Uuid::from_u128(1),
            name: "jo".into(),
            home: false,
            disabled: None,
            password_change_needed: false,
            password: true,
            created: 0,
            last_seen: None,
            sessions_seen: true,
            granted_admin: false,
            two_step: false,
            two_step_app: false,
            passkeys: 0,
            two_step_required: false,
            profiles: vec![profile(2), profile(3), profile(4)],
        };
        let live: HashSet<Uuid> = [Uuid::from_u128(3), Uuid::from_u128(4), Uuid::from_u128(9)].into();
        let watching = |account: &Account, live| serde_json::to_value(AccountView::new(account.clone(), live)).unwrap();
        assert_eq!(watching(&account, Some(&live))["watching"], 2);
        assert!(watching(&account, None).get("watching").is_none(), "left out while playing can't be told");
        let hidden = Account { sessions_seen: false, ..account };
        assert!(watching(&hidden, Some(&live)).get("watching").is_none(), "nor where its use is hidden");
    }

    #[test]
    fn a_session_from_a_local_address_is_on_the_home_network() {
        for local in [
            "192.168.1.20",
            "10.0.0.5",
            "172.16.4.1",
            "169.254.1.1",
            "127.0.0.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.1.20",
        ] {
            assert!(on_home_network(&places::Home::default(), local, None), "{local}");
        }
        for away in ["8.8.8.8", "2001:db8::1", "::ffff:8.8.8.8", "", "not an address"] {
            assert!(!on_home_network(&places::Home::default(), away, None), "{away}");
        }
    }
}
