//! Profiles' limits and the owner's labels ([accounts.md](../../../specs/accounts.md#limits)):
//! reading and setting a profile's limits, "What … sees" with its summary
//! and "Check a title", labels on works, and the ratings a limit is picked
//! from; and [`effective`], what every route that reads works asks first.
//!
//! Who may: an administrator, for every member profile; an account's main
//! profile, for its account's other profiles, within its own limits (and
//! it reads its own, the ceiling it sets them under). Nobody else reads a
//! profile's limits, labels or birthday, and their refusals say none of
//! them. For a profile of another account, an administrator's
//! administration has to be confirmed
//! (accounts.md#confirming-for-administration).

use accounts::{HouseholdProfile, Role};
use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::ratings;
use limits::{Effective, Limits, LineKind};
use playback::LimitsChange;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::language::Lang;
use crate::{AppState, Viewer};

/// What applies to `viewer` now: nothing for an administrator; otherwise
/// its limits within its main profile's. Every route that reads works asks
/// it first, and gives the catalog its access.
pub(crate) async fn effective(state: &AppState, viewer: &Viewer) -> Result<Effective, Box<Response>> {
    state.seer.effective(viewer.profile, viewer.admin).await.map_err(|err| {
        tracing::error!("a profile's limits can't be read: {err}");
        Box::new(ApiError::new(ErrorCode::Internal, "limits.unreadable").into_response())
    })
}

/// [`effective`], for a route about `library`: one the profile doesn't see
/// answers as if there were none.
pub(crate) async fn effective_in(state: &AppState, viewer: &Viewer, library: Uuid) -> Result<Effective, Box<Response>> {
    let effective = effective(state, viewer).await?;
    if !effective.access.sees_library(library) {
        return Err(Box::new(ApiError::not_found().into_response()));
    }
    Ok(effective)
}

/// Who asks, and what they may see; 401 when no one's signed in.
pub(crate) async fn viewer_and_access(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(Viewer, catalog::Access), Box<Response>> {
    let Some(viewer) = state.auth.viewer(headers).await else {
        return Err(Box::new(ApiError::unauthorized().into_response()));
    };
    let effective = effective(state, &viewer).await?;
    Ok((viewer, effective.access))
}

/// What `access` lets a profile see, as a short fingerprint: its libraries
/// and its rules of ages and labels (its own within its main profile's).
/// Any change to what it may see changes it, so a client that kept screens
/// for the profile (web.md#kept-screens) doesn't show them under other
/// limits. The same for every profile that sees everything.
pub(crate) fn fingerprint(access: &catalog::Access) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    match access.libraries() {
        None => hash.update(b"libraries:all\n"),
        Some(ids) => {
            hash.update(b"libraries:");
            for id in ids {
                hash.update(id.as_bytes());
            }
            hash.update(b"\n");
        }
    }
    let mut rules: Vec<String> = access
        .rules()
        .iter()
        .map(|rule| {
            // Labels compare without ASCII case (catalog's `NOCASE`).
            let sorted = |labels: &[String]| {
                let mut labels: Vec<String> = labels.iter().map(|l| l.to_ascii_lowercase()).collect();
                labels.sort_unstable();
                labels.dedup();
                labels.join("\u{1f}")
            };
            format!(
                "age:{:?};unrated:{};only:{};hidden:{};shown:{}",
                rule.age,
                rule.unrated,
                rule.only,
                sorted(&rule.hidden),
                sorted(&rule.shown)
            )
        })
        .collect();
    // Every rule must allow a work: their order says nothing.
    rules.sort_unstable();
    for rule in rules {
        hash.update(rule.as_bytes());
        hash.update(b"\n");
    }
    hash.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Profiles' limits now, as playback reads them again while each session
/// starts: limits changed while a play was starting apply to it too.
pub(crate) struct LimitsNow(pub(crate) limits::Seer);

impl playback::LimitsNow for LimitsNow {
    fn access<'a>(
        &'a self,
        profile: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<catalog::Access, String>> + Send + 'a>> {
        Box::pin(async move { self.0.effective(profile, false).await.map(|e| e.access).map_err(|err| err.to_string()) })
    }
}

/// `not_found` unless `viewer` sees `work`: a work it may not see answers
/// as one that doesn't exist.
pub(crate) async fn seen(state: &AppState, viewer: &Viewer, work: Uuid) -> Result<Effective, Box<Response>> {
    let effective = effective(state, viewer).await?;
    match state.catalog.sees(&effective.access, work).await {
        Ok(true) => Ok(effective),
        Ok(false) => Err(Box::new(ApiError::not_found().into_response())),
        Err(err) => Err(Box::new(unreadable(err))),
    }
}

pub(crate) fn unreadable(err: impl std::fmt::Display) -> Response {
    internal_error!("limits.unreadable", "limits or the household can't be read: {err}")
}

fn may_not() -> Response {
    ApiError::new(ErrorCode::Forbidden, "limits.mayNot").into_response()
}

/// Who asks about whose limits.
struct Asking {
    /// The profile whose limits they are.
    target: HouseholdProfile,
    /// The asker is an administrator; otherwise its account's main profile.
    admin: bool,
}

impl Asking {
    /// The main profile whose limits cap the target's, if one does: its
    /// account's, when that's a member's and isn't the target.
    fn ceiling(&self) -> Option<(Uuid, String)> {
        match &self.target.main_profile {
            Some((id, role, name)) if *id != self.target.id && !role.is_admin() => Some((*id, name.clone())),
            _ => None,
        }
    }
}

/// What's asked of a profile's limits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Doing {
    /// Reading them. The client reads what a profile sees again by itself
    /// as the libraries change, so it doesn't count as using administration.
    Reading,
    /// Changing them.
    Changing,
}

/// Whether `viewer` may read `profile`'s limits: an administrator, or its
/// account's main profile. A profile it can't know of answers `not_found`.
/// Another profile of the viewer's own account is its main profile's,
/// whatever the viewer's role (accounts.md#roles); another account's is
/// administration, which has to be confirmed.
async fn asking(
    state: &AppState,
    headers: &HeaderMap,
    viewer: &Viewer,
    profile: Uuid,
    doing: Doing,
) -> Result<Asking, Box<Response>> {
    let target = state.accounts.household_profile(profile).await.map_err(|err| Box::new(unreadable(err)))?;
    let household = target.as_ref().is_some_and(|t| t.account == viewer.account && t.id != viewer.profile);
    let main = target.as_ref().and_then(|t| t.main_profile.as_ref()).is_some_and(|(id, _, _)| *id == viewer.profile);
    if viewer.admin && household && !main {
        return Err(Box::new(may_not()));
    }
    if viewer.admin {
        let Some(target) = target else {
            return Err(Box::new(ApiError::not_found().into_response()));
        };
        if target.account != viewer.account {
            match doing {
                Doing::Reading => crate::libraries::confirmation_held(state, headers).await?,
                Doing::Changing => crate::libraries::confirmed(state, headers).await?,
            }
        }
        return Ok(Asking { target, admin: true });
    }
    let Some(target) = target.filter(|t| t.account == viewer.account) else {
        return Err(Box::new(ApiError::not_found().into_response()));
    };
    let main = target.main_profile.as_ref().is_some_and(|(id, _, _)| *id == viewer.profile);
    if !main {
        return Err(Box::new(may_not()));
    }
    Ok(Asking { target, admin: false })
}

/// A profile's limits, as an administrator or its main profile reads them.
#[derive(Serialize, ToSchema)]
pub(crate) struct ProfileLimitsInfo {
    profile: Uuid,
    /// The profile's role: an administrator's has no limits.
    role: String,
    /// Its own limits, as set.
    limits: Limits,
    /// Its age limit is a rating Bosh no longer knows (the ratings changed
    /// since it was set): it holds to works for all ages until it's
    /// chosen again, which the editor asks for.
    rating_unknown: bool,
    /// Its account's main profile's limits, which its own stay within,
    /// when they cap it.
    #[serde(skip_serializing_if = "Option::is_none")]
    within: Option<MainLimits>,
    /// This month as limits read it, in the server's time zone: a
    /// birthday's age goes up as it begins (accounts.md#age-limits).
    month: limits::Month,
    /// It's its account's main profile: it has all three download
    /// permissions, and an administrator's switch for the whole account.
    main: bool,
    /// It has a PIN: with one, or an age limit, it can have an offline
    /// limit.
    has_pin: bool,
    /// Its account's devices, to choose those it downloads on: those that
    /// keep downloads (`kind: browser`), then Jellyfin apps' (`kind:
    /// app`); each the last seen first. Empty where downloads aren't
    /// available yet.
    devices: Vec<LimitsDeviceView>,
}

/// A device of the profile's account, as the limits editor offers it.
#[derive(Serialize, ToSchema)]
pub(crate) struct LimitsDeviceView {
    id: Uuid,
    kind: crate::downloads::AccountDeviceKind,
    /// As the account sees it: the name chosen for it, else its own
    /// ("iPhone · Bosh app", "Swiftfin · iPad").
    name: String,
    /// Its last check-in, or when it was last seen: milliseconds since
    /// 1970. Tells two of one name apart.
    seen: i64,
}

/// The limits a profile's own stay within.
#[derive(Serialize, ToSchema)]
pub(crate) struct MainLimits {
    profile: Uuid,
    name: String,
    limits: Limits,
    /// As the profile's own `rating_unknown`.
    rating_unknown: bool,
}

/// The limits as `viewer` may read them: a main profile is told only of
/// the libraries it sees itself, which an administrator may have set past
/// its own.
async fn limits_info(state: &AppState, viewer: &Viewer, asking: &Asking) -> Result<ProfileLimitsInfo, Box<Response>> {
    fn read(err: impl std::fmt::Display) -> Box<Response> {
        Box::new(unreadable(err))
    }
    // The account's devices, a profile may be allowed, read alongside.
    let devices = async {
        match state.downloads.get() {
            Some(downloads) => downloads.devices(asking.target.account).await.map_err(read),
            None => Ok(Vec::new()),
        }
    };
    let (mut limits, devices) =
        tokio::try_join!(async { state.seer.limits().of(asking.target.id).await.map_err(read) }, devices)?;
    if asking.target.main {
        limits = limits.with_main_downloads();
    }
    if !asking.admin {
        let asker = effective(state, viewer).await?;
        if let Some(ids) = limits.libraries.as_mut() {
            ids.retain(|id| asker.access.sees_library(*id));
        }
    }
    let within = match asking.ceiling() {
        Some((id, name)) => {
            let limits = state.seer.limits().of(id).await.map_err(read)?.with_main_downloads();
            Some(MainLimits { profile: id, name, rating_unknown: rating_unknown(&limits), limits })
        }
        None => None,
    };
    // Managing as it applies: never under a limit on what's seen, its own or
    // its main profile's.
    if limits.limits_seeing() || within.as_ref().is_some_and(|w| w.limits.limits_seeing()) {
        limits.manage_downloads = false;
    }
    // Downloads off for the whole account hold all three.
    if within.as_ref().is_some_and(|w| !w.limits.downloads) {
        (limits.downloads, limits.send_downloads, limits.manage_downloads) = (false, false, false);
    }
    let mut devices: Vec<LimitsDeviceView> = devices
        .into_iter()
        .map(|d| LimitsDeviceView {
            id: d.id,
            kind: crate::downloads::AccountDeviceKind::of(&d),
            name: d.name,
            seen: d.seen,
        })
        .collect();
    // Browsers first, then apps; each still the last seen first.
    devices.sort_by_key(|d| d.kind == crate::downloads::AccountDeviceKind::App);
    Ok(ProfileLimitsInfo {
        profile: asking.target.id,
        role: asking.target.role.name().to_owned(),
        rating_unknown: rating_unknown(&limits),
        limits,
        within,
        month: state.seer.limits().now(),
        main: asking.target.main,
        has_pin: asking.target.has_pin,
        devices,
    })
}

fn rating_unknown(limits: &Limits) -> bool {
    limits.age.as_ref().is_some_and(limits::AgeLimit::is_unknown_rating)
}

/// A profile's limits, and its main profile's that cap them.
#[utoipa::path(
    get,
    path = "/profiles/{id}/limits",
    operation_id = "get_profile_limits",
    tag = "household",
    params(("id" = Uuid, Path, description = "The profile's id")),
    responses(
        (status = 200, description = "Its limits", body = ProfileLimitsInfo),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Neither an administrator nor the account's main profile, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such profile", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn get_limits(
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
    let asking = take!(asking(&state, &headers, &viewer, id, Doing::Reading).await);
    match limits_info(&state, &viewer, &asking).await {
        Ok(info) => Json(info).into_response(),
        Err(response) => *response,
    }
}

/// Sets a member profile's limits: an administrator's, or its account's
/// main profile's for its other profiles, within the main profile's own.
/// They apply at once: to every request of the profile's sessions and
/// tokens, and to the sessions it plays, which end if they no longer let
/// them through (a file response being sent stops short).
#[utoipa::path(
    put,
    path = "/profiles/{id}/limits",
    operation_id = "set_profile_limits",
    tag = "household",
    params(("id" = Uuid, Path, description = "The profile's id")),
    request_body = Limits,
    responses(
        (status = 200, description = "Set", body = ProfileLimitsInfo),
        (status = 400, description = "The body isn't limits", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Neither an administrator nor the account's main profile, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such profile", body = ApiError),
        (status = 422, description = "A limit can't be used, or is past the main profile's; `details.fields` says which", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn set_limits(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    body: Result<Json<serde_json::Value>, JsonRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let asking = take!(asking(&state, &headers, &viewer, id, Doing::Changing).await);
    // A main profile sets its other profiles' limits, never its own.
    if !asking.admin && asking.target.id == viewer.profile {
        return may_not();
    }
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "errors.unreadableRequest").into_response();
    };
    // Wanting left out is kept as it is: a client that doesn't know it
    // never turns it off.
    let sets_wanting = body.get("wanting").is_some();
    let Ok(limits) = serde_json::from_value::<Limits>(body) else {
        return ApiError::new(ErrorCode::BadRequest, "errors.unreadableRequest").into_response();
    };
    if asking.target.role.is_admin() {
        return ApiError::invalid("profile", "limits.invalid.adminHasNone").into_response();
    }
    let stored = match state.seer.limits().of(asking.target.id).await {
        Ok(stored) => stored,
        Err(err) => return unreadable(err),
    };
    let mut limits = take!(downloads_saved(&state, &asking, &stored, limits).await);
    // Only an administrator lets a profile request (accounts.md#limits): a
    // main profile's change keeps what was set.
    if !asking.admin || !sets_wanting {
        limits.wanting = stored.wanting;
    }
    let now = state.seer.limits().now();
    if let Err(invalid) = limits.check(now) {
        return ApiError::invalid(invalid.field, invalid.why).into_response();
    }
    // An offline limit is for a profile held back otherwise: by an age
    // limit, or a PIN (accounts.md#limits). One the profile kept by
    // removing its own PIN stays until changed.
    if limits.offline_days.is_some()
        && limits.age.is_none()
        && !asking.target.has_pin
        && limits.offline_days != stored.offline_days
    {
        return ApiError::invalid("offline_days", "limits.invalid.offlineWithoutLimit").into_response();
    }
    if !asking.admin
        && let Some((main, _)) = asking.ceiling()
    {
        let ceiling = match state.seer.limits().of(main).await {
            Ok(ceiling) => ceiling,
            Err(err) => return unreadable(err),
        };
        if let Err(invalid) = limits.within(&ceiling, now) {
            return ApiError::invalid(invalid.field, invalid.why).into_response();
        }
    }
    // A main profile isn't told of libraries an administrator set past its
    // own, so what it sends keeps them.
    if !asking.admin
        && let Some(ids) = limits.libraries.as_mut()
    {
        let asker = take!(effective(&state, &viewer).await);
        for id in stored.libraries.unwrap_or_default() {
            if !asker.access.sees_library(id) && !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    // Told before they're saved, so a play starting meanwhile reads them
    // again: the profile's own, and its account's others' when it's the
    // main profile, which caps theirs.
    let touched = touched(&state, &asking.target).await;
    let changing = changing(&state, touched.clone());
    if let Err(err) = state.seer.limits().set(asking.target.id, limits).await {
        return match err {
            limits::LimitsError::Invalid(invalid) => ApiError::invalid(invalid.field, invalid.why).into_response(),
            // The profile was deleted since it was found.
            err if err.is_profile_gone() => ApiError::not_found().into_response(),
            err => unreadable(err),
        };
    }
    end_what_isnt_seen(&state, changing).await;
    // Their open clients ask who they are again, and forget what they kept
    // under the limits before. Where the account's profiles couldn't be
    // read, they learn it the next time they ask.
    if let LimitsChange::Profiles(profiles) = touched {
        for profile in profiles {
            state.hub.publish(crate::Event::limits_changed(profile));
        }
    }
    match limits_info(&state, &viewer, &asking).await {
        Ok(info) => Json(info).into_response(),
        Err(response) => *response,
    }
}

/// The download permissions as they're saved (accounts.md#limits). A main
/// profile's are all of them while the account downloads (its
/// `downloads`, the account's setting), none while it doesn't. No profile
/// manages under a limit on what it sees, its own or its main profile's:
/// asked for anew, that's refused; one that managed before the limit
/// came stops. Chosen
/// devices are the account's that keep downloads: one asked for anew that
/// isn't is refused, and one that went since it was chosen is dropped.
async fn downloads_saved(
    state: &AppState,
    asking: &Asking,
    stored: &Limits,
    mut limits: Limits,
) -> Result<Limits, Box<Response>> {
    if asking.target.main {
        return Ok(limits.with_main_downloads());
    }
    let refuse = |field: &'static str, why: &'static str| Box::new(ApiError::invalid(field, why).into_response());
    fn read(err: impl std::fmt::Display) -> Box<Response> {
        Box::new(unreadable(err))
    }
    // Too many is said before the devices are read.
    if limits.download_devices.as_ref().is_some_and(|d| d.len() > limits::CHOSEN_DEVICES_AT_MOST) {
        return Err(refuse("download_devices", "limits.invalid.downloadDevices"));
    }
    if limits.manage_downloads {
        let main_limited = match asking.ceiling() {
            Some((main, _)) => state.seer.limits().of(main).await.map_err(read)?.limits_seeing(),
            None => false,
        };
        if limits.limits_seeing() || main_limited {
            if !stored.manage_downloads {
                return Err(refuse("manage_downloads", "limits.invalid.manageWithLimits"));
            }
            limits.manage_downloads = false;
        }
    }
    if let (Some(chosen), Some(downloads)) = (limits.download_devices.as_mut(), state.downloads.get())
        && !chosen.is_empty()
    {
        let devices = downloads.devices(asking.target.account).await.map_err(read)?;
        let was_chosen = stored.download_devices.clone().unwrap_or_default();
        chosen.retain(|id| devices.iter().any(|d| d.id == *id) || !was_chosen.contains(id));
        if chosen.iter().any(|id| !devices.iter().any(|d| d.id == *id)) {
            return Err(refuse("download_devices", "limits.invalid.downloadDevice"));
        }
    }
    Ok(limits)
}

/// Ends the sessions playing what their profile's limits no longer let
/// through: limits, labels and ratings changed apply to sessions alive, a
/// Jellyfin app's and a cast's included, not only to the next play. Every
/// profile playing is checked, since a main profile's limits narrow its
/// other profiles'. A stream's next request then finds its session ended,
/// and a file response being sent stops short. Only the profiles the
/// change may touch are checked.
pub(crate) async fn end_what_isnt_seen(state: &AppState, changing: Changing) {
    // It counts as made first, as it's written already.
    let change = changing.made();
    let Some(playback) = state.playback.get() else { return };
    for profile in playback.profiles_to_check() {
        if !change.touches_profile(profile) {
            continue;
        }
        match state.seer.effective(profile, false).await {
            Ok(effective) => {
                playback.end_unseen(profile, &effective.access).await;
            }
            Err(err) => tracing::warn!(%profile, "what a profile plays can't be checked against its limits: {err}"),
        }
    }
}

/// A change to limits or ratings being made: told to playback before it's
/// written ([`playback::Playback::limits_changing`]), so a play starting
/// meanwhile reads its limits again, and counted as made once it's passed
/// to [`end_what_isnt_seen`], or dropped.
pub(crate) struct Changing {
    _being_made: Option<playback::LimitsChanging>,
    change: LimitsChange,
}

impl Changing {
    /// It's made: what it may touch.
    fn made(self) -> LimitsChange {
        self.change
    }
}

/// Tells playback a change to limits or ratings is about to be written.
pub(crate) fn changing(state: &AppState, change: LimitsChange) -> Changing {
    let being_made = state.playback.get().map(|p| p.limits_changing(change.clone()));
    Changing { _being_made: being_made, change }
}

/// What a change to `work`'s rating or labels touches: plays of works in
/// its libraries (its episodes' included). Every play, where they can't be
/// read.
pub(crate) async fn of_work(state: &AppState, work: Uuid) -> LimitsChange {
    match state.catalog.libraries_of(&catalog::Access::everything(), work).await {
        Ok(libraries) if !libraries.is_empty() => {
            LimitsChange::Libraries(libraries.into_iter().map(|l| l.id).collect())
        }
        Ok(_) => LimitsChange::Everything,
        Err(err) => {
            tracing::warn!(%work, "a work's libraries can't be read, so every play reads its limits again: {err}");
            LimitsChange::Everything
        }
    }
}

/// The profiles whose plays `target`'s limits changing touches: its own,
/// and its account's others' when it's the main profile. Every profile's,
/// where they can't be read.
async fn touched(state: &AppState, target: &HouseholdProfile) -> LimitsChange {
    if !target.main {
        return LimitsChange::Profiles(vec![target.id]);
    }
    match state.accounts.account_profiles(target.account).await {
        Ok(profiles) => {
            let mut ids: Vec<Uuid> = profiles.into_iter().map(|p| p.id).collect();
            if !ids.contains(&target.id) {
                ids.push(target.id);
            }
            LimitsChange::Profiles(ids)
        }
        Err(err) => {
            tracing::warn!("an account's profiles can't be read, so every play reads its limits again: {err}");
            LimitsChange::Everything
        }
    }
}

/// What a profile sees: how many works, of how many, and its limits in
/// words.
#[derive(Serialize, ToSchema)]
pub(crate) struct Sees {
    profile: Uuid,
    /// Its name, for the words.
    name: String,
    /// The movies, shows… it sees now, in every library it sees.
    works: i64,
    /// The movies, shows… in every library the person asking sees.
    of: i64,
    /// Its own limits in words, in the request's language.
    lines: Vec<SeesLine>,
    /// Its main profile's limits, which come first, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    within: Option<SeesWithin>,
}

/// A main profile's limits in words.
#[derive(Serialize, ToSchema)]
pub(crate) struct SeesWithin {
    name: String,
    lines: Vec<SeesLine>,
}

/// A line of a summary of limits.
#[derive(Serialize, ToSchema)]
pub(crate) struct SeesLine {
    /// `libraries`, `age`, `unrated`, `hidden`, `shown` or `playing`.
    kind: String,
    text: String,
}

fn lines(lines: Vec<limits::Line>, language: Lang) -> Vec<SeesLine> {
    lines
        .into_iter()
        .map(|line| SeesLine {
            kind: match line.kind {
                LineKind::Libraries => "libraries",
                LineKind::Age => "age",
                LineKind::Unrated => "unrated",
                LineKind::Hidden => "hidden",
                LineKind::Shown => "shown",
                LineKind::Playing => "playing",
            }
            .to_owned(),
            text: line.text.render(language.0),
        })
        .collect()
}

/// What a profile sees under its limits within its main profile's: for
/// administrators and the account's main profile.
#[utoipa::path(
    get,
    path = "/profiles/{id}/sees",
    operation_id = "get_profile_sees",
    tag = "household",
    params(("id" = Uuid, Path, description = "The profile's id")),
    responses(
        (status = 200, description = "What it sees", body = Sees),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Neither an administrator nor the account's main profile, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such profile", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn sees(
    State(state): State<AppState>,
    headers: HeaderMap,
    language: Lang,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let asking = take!(asking(&state, &headers, &viewer, id, Doing::Reading).await);
    let target_admin = asking.target.role.is_admin();
    let effective = match state.seer.effective(asking.target.id, target_admin).await {
        Ok(effective) => effective,
        Err(err) => return unreadable(err),
    };
    // A main profile is told only of what it sees itself: the libraries it
    // sees, by name, and the works in them as the whole.
    let asker = if asking.admin { Effective::none() } else { take!(self::effective(&state, &viewer).await) };
    let (works, all) = match state.catalog.seen_count(&effective.access).await {
        Ok(counts) => counts,
        Err(err) => return unreadable(err),
    };
    let of = if asking.admin {
        all
    } else {
        match state.catalog.seen_count(&asker.access).await {
            Ok((theirs, _)) => theirs,
            Err(err) => return unreadable(err),
        }
    };
    let libraries = match state.catalog.libraries_seen(&asker.access).await {
        Ok(libraries) => libraries,
        Err(err) => return unreadable(err),
    };
    let now = state.seer.limits().now();
    // The server's country, whose rating an age is said as; without it, the age alone.
    let country = match state.catalog.defaults().await {
        Ok(defaults) => Some(defaults.country),
        Err(err) => {
            tracing::warn!("the server's country can't be read: {err}");
            None
        }
    };
    let country = country.as_deref();
    let own = if target_admin {
        Limits::default()
    } else {
        match state.seer.limits().of(asking.target.id).await {
            Ok(own) => own,
            Err(err) => return unreadable(err),
        }
    };
    let within = match asking.ceiling() {
        Some((main, name)) => match state.seer.limits().of(main).await {
            Ok(top) => {
                let lines = lines(limits::summary(&top, &libraries, now, &name, country), language);
                Some(SeesWithin { name, lines })
            }
            Err(err) => return unreadable(err),
        },
        None => None,
    };
    Json(Sees {
        profile: asking.target.id,
        name: asking.target.name.clone(),
        works,
        of,
        lines: lines(limits::summary(&own, &libraries, now, &asking.target.name, country), language),
        within,
    })
    .into_response()
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct CheckQuery {
    /// A title, or words of one.
    q: String,
}

/// Whether a profile sees each work a title finds.
#[derive(Serialize, ToSchema)]
pub(crate) struct Checked {
    items: Vec<CheckedWork>,
}

/// A work, and whether the profile sees it, with why.
#[derive(Serialize, ToSchema)]
pub(crate) struct CheckedWork {
    id: Uuid,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<i64>,
    sees: bool,
    /// Why, in order: what lets it through, then what keeps it out.
    reasons: Vec<CheckReason>,
}

/// A reason a work is shown to a profile or not.
#[derive(Serialize, ToSchema)]
pub(crate) struct CheckReason {
    /// It keeps the work out.
    against: bool,
    text: String,
}

/// How many works "Check a title" answers for.
const CHECKED_AT_MOST: u32 = 8;

/// "Check a title": the works a title finds among those the person asking
/// sees, and whether the profile sees each, with why.
#[utoipa::path(
    get,
    path = "/profiles/{id}/sees/check",
    operation_id = "check_profile_sees",
    tag = "household",
    params(("id" = Uuid, Path, description = "The profile's id"), CheckQuery),
    responses(
        (status = 200, description = "The works found, each with whether the profile sees it", body = Checked),
        (status = 400, description = "`q` is missing or too long", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Neither an administrator nor the account's main profile, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such profile", body = ApiError),
    ),
    extensions(("x-access" = json!("own_or_admin_session"))),
)]
pub(crate) async fn check(
    State(state): State<AppState>,
    headers: HeaderMap,
    language: Lang,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<CheckQuery>, QueryRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let asking = take!(asking(&state, &headers, &viewer, id, Doing::Reading).await);
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "search.badQuery").into_response();
    };
    if query.q.trim().is_empty() || query.q.chars().count() > catalog::QUERY_AT_MOST {
        return ApiError::new(ErrorCode::BadRequest, "search.badQuery").into_response();
    }
    // The person asking finds only what they may see themselves, and is
    // told only of the libraries they see.
    let asker = take!(effective(&state, &viewer).await);
    let found = match state.search.works(&query.q, viewer.profile, &asker.access, CHECKED_AT_MOST).await {
        Ok(found) => found,
        Err(err) => return unreadable(err),
    };
    let ids: Vec<Uuid> = found.iter().map(|f| f.id).collect();
    let works = match state.catalog.works_checked(&ids).await {
        Ok(works) => works,
        Err(err) => return unreadable(err),
    };
    let now = state.seer.limits().now();
    let target_admin = asking.target.role.is_admin();
    let own = if target_admin {
        Limits::default()
    } else {
        match state.seer.limits().of(asking.target.id).await {
            Ok(own) => own,
            Err(err) => return unreadable(err),
        }
    };
    let ceiling = match asking.ceiling() {
        Some((main, name)) => match state.seer.limits().of(main).await {
            Ok(top) => Some((top, name)),
            Err(err) => return unreadable(err),
        },
        None => None,
    };
    let items = works
        .into_iter()
        .map(|mut work| {
            work.libraries.retain(|l| asker.access.sees_library(l.id));
            let verdict = limits::check(
                &work,
                &asking.target.name,
                &own,
                ceiling.as_ref().map(|(top, name)| (top, name.as_str())),
                now,
            );
            CheckedWork {
                id: work.id,
                title: work.title,
                year: work.year,
                sees: verdict.sees,
                reasons: verdict
                    .reasons
                    .into_iter()
                    .map(|r| CheckReason { against: r.against, text: r.text.render(language.0) })
                    .collect(),
            }
        })
        .collect();
    Json(Checked { items }).into_response()
}

/// The labels on works.
#[derive(Serialize, ToSchema)]
pub(crate) struct LabelList {
    /// By name, each once.
    items: Vec<String>,
}

/// The server's labels, each once: for administrators and accounts' main
/// profiles, who set limits with them. Nobody else reads them.
#[utoipa::path(
    get,
    path = "/labels",
    operation_id = "list_labels",
    tag = "household",
    responses(
        (status = 200, description = "The labels", body = LabelList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Neither an administrator nor an account's main profile", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn labels(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    if !viewer.admin {
        match sees_labels(&state, &viewer).await {
            Ok(true) => {}
            Ok(false) => return may_not(),
            Err(response) => return *response,
        }
    }
    match state.catalog.labels().await {
        Ok(items) => Json(LabelList { items }).into_response(),
        Err(err) => unreadable(err),
    }
}

/// Whether `viewer` may see labels: an administrator, or an account's
/// main profile.
pub(crate) async fn sees_labels(state: &AppState, viewer: &Viewer) -> Result<bool, Box<Response>> {
    if viewer.admin {
        return Ok(true);
    }
    let me = state.accounts.household_profile(viewer.profile).await.map_err(|err| Box::new(unreadable(err)))?;
    Ok(me.is_some_and(|me| me.main || me.role != Role::Member))
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct LabelsRequest {
    /// The work's labels, all of them: those not named are taken off.
    labels: Vec<String>,
}

/// Sets a work's labels, as an administrator. A season's or an episode's
/// own labels only hide it: a hiding label on one episode hides just that
/// episode, and a showing label counts on its show alone.
#[utoipa::path(
    put,
    path = "/works/{id}/labels",
    operation_id = "set_work_labels",
    tag = "household",
    params(("id" = Uuid, Path, description = "The work's id")),
    request_body = LabelsRequest,
    responses(
        (status = 200, description = "Its labels, as kept", body = LabelList),
        (status = 400, description = "The body isn't labels", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such work, or it's an extra, which goes by its top-level work's labels", body = ApiError),
        (status = 422, description = "A label can't be used", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn set_work_labels(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    body: Result<Json<LabelsRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = crate::libraries::admin(&state, &headers).await {
        return *response;
    }
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "errors.unreadableRequest").into_response();
    };
    // A work's labels touch plays of it and of its episodes.
    let changing = changing(&state, of_work(&state, id).await);
    match state.catalog.set_work_labels(id, &body.labels).await {
        Ok(Some(items)) => {
            end_what_isnt_seen(&state, changing).await;
            crate::manage::edited(&state, id).await;
            Json(LabelList { items }).into_response()
        }
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => ApiError::refused_or(&err, || unreadable(&err)),
    }
}

/// The ratings a limit is picked from: each country's system.
#[derive(Serialize, ToSchema)]
pub(crate) struct RatingSystems {
    items: Vec<RatingSystem>,
}

/// A country's ratings, youngest first.
#[derive(Serialize, ToSchema)]
pub(crate) struct RatingSystem {
    /// ISO 3166.
    country: String,
    ratings: Vec<RatingInfo>,
}

/// A rating, and the age it's for (0 for all ages).
#[derive(Serialize, ToSchema)]
pub(crate) struct RatingInfo {
    rating: String,
    age: u8,
    /// What it means, in the request's language: "Suitable for all",
    /// "Suitable for 12 and over". Always given: optional in the schema
    /// only so clients written before it still type-check.
    #[schema(required = false)]
    meaning: String,
}

/// What a rating for `age` means, in words.
fn meaning(age: u8, language: Lang) -> String {
    if age == 0 {
        language.t("limits.rating.all")
    } else {
        language.t_with("limits.rating.from", &[("age", &age.to_string())])
    }
}

/// Every country's ratings a limit can be picked as.
#[utoipa::path(
    get,
    path = "/limits/ratings",
    operation_id = "list_limit_ratings",
    tag = "household",
    responses(
        (status = 200, description = "Each country's ratings", body = RatingSystems),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn ratings(State(state): State<AppState>, headers: HeaderMap, language: Lang) -> Response {
    if state.auth.viewer(&headers).await.is_none() {
        return ApiError::unauthorized().into_response();
    }
    let items = ratings::rating_countries()
        .into_iter()
        .map(|country| RatingSystem {
            country: country.to_owned(),
            ratings: ratings::ratings_of(country)
                .into_iter()
                .map(|o| RatingInfo { meaning: meaning(o.age, language), rating: o.rating, age: o.age })
                .collect(),
        })
        .collect();
    Json(RatingSystems { items }).into_response()
}

#[cfg(test)]
mod tests {
    use catalog::{Access, Rule};
    use uuid::Uuid;

    use super::fingerprint;

    fn rule(age: Option<u8>, hidden: &[&str]) -> Rule {
        Rule { age, hidden: hidden.iter().map(|l| (*l).to_owned()).collect(), ..Rule::default() }
    }

    #[test]
    fn a_fingerprint_changes_with_what_a_profile_sees_and_only_then() {
        let all = fingerprint(&Access::everything());
        assert_eq!(all.len(), 16);
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let one = fingerprint(&Access::new(Some(vec![a]), vec![]));
        let both = fingerprint(&Access::new(Some(vec![a, b]), vec![]));
        assert!(all != one && one != both && all != both);
        assert_eq!(both, fingerprint(&Access::new(Some(vec![b, a]), vec![])), "the libraries' order says nothing");
        assert_ne!(fingerprint(&Access::nothing()), all, "no library isn't every library");

        let twelve = fingerprint(&Access::new(None, vec![rule(Some(12), &[])]));
        assert_ne!(twelve, all);
        assert_ne!(twelve, fingerprint(&Access::new(None, vec![rule(Some(7), &[])])));
        let labels = fingerprint(&Access::new(None, vec![rule(None, &["horror", "gore"])]));
        assert_eq!(labels, fingerprint(&Access::new(None, vec![rule(None, &["gore", "horror"])])));
        assert_ne!(labels, fingerprint(&Access::new(None, vec![rule(None, &["horror"])])));
        assert_eq!(labels, fingerprint(&Access::new(None, vec![rule(None, &["Horror", "GORE", "gore"])])));
        // Two rules, own and its main profile's, in either order.
        assert_eq!(
            fingerprint(&Access::new(None, vec![rule(Some(12), &[]), rule(None, &["x"])])),
            fingerprint(&Access::new(None, vec![rule(None, &["x"]), rule(Some(12), &[])])),
        );
    }
}
