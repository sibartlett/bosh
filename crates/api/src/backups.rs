//! Backups and restoring for administrators ([ops.md](../../../specs/ops.md#backups),
//! Settings → Backups): the list with each backup's size and health, Back
//! up now, when and where backups go, the passphrase, and restoring, which
//! backs up first and restarts the server on the backup. A new server
//! restores at its first start with the setup code instead
//! ([ops.md](../../../specs/ops.md#restoring)).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::Json;
use axum::body::Body;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use backups::keys::{PASSPHRASE_AT_LEAST, PASSPHRASE_AT_MOST};
use backups::restore::{self, RestoreError};
use backups::{
    BackupError, Backups, Checked, FileError, Invalid, KEEP_DAILY_AT_MOST, KEEP_WEEKLY_AT_MOST, KeptAs, Kind, Opens,
    Passphrase, SettingsChange,
};
use context::time::rfc3339;
use futures_util::StreamExt;
use i18n::Text;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use utoipa::ToSchema;

use crate::auth::{PeerAddress, device, has_bearer};
use crate::error::{ApiError, ErrorCode};
use crate::libraries::{admin, admin_watching, invalid};
use crate::set_by::SetBy;
use crate::settings::present;
use crate::{AppState, Audience, Event, EventType};

/// The largest backup that can be uploaded to restore from.
pub const UPLOAD_AT_MOST: u64 = 64 * GIB;
const GIB: u64 = 1024 * 1024 * 1024;
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
/// How long the answer to a restore has before the server restarts.
const RESTART_AFTER: Duration = Duration::from_millis(500);
/// The header a new server's upload carries its setup code in, so the
/// code never sits in an address.
pub const SETUP_CODE_HEADER: &str = "x-setup-code";

/// One backup in the list.
#[derive(Serialize, ToSchema)]
pub(crate) struct BackupEntry {
    /// Its file name, which is its id.
    id: String,
    /// When it was made.
    made: String,
    /// `daily`, `manual`, `before_upgrade`, `before_restore`,
    /// `before_moving_in` or `before_catching_up` (moving in from Plex, and
    /// each catch-up); left out for a copy that doesn't say. More may come.
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
    /// Why it's kept: `daily`, `weekly`, `until_next_upgrade`,
    /// `until_next_restore`, `until_next_backup` for the newest when it was
    /// asked for (`kind` is `manual`: it never takes the day's scheduled
    /// backup's place, and the next backup's rotation treats it as the
    /// others), `a_month` for one made before moving in from Plex or a
    /// catch-up (kept a month from when it was made), or `left_alone` for
    /// a file Bosh can't read and doesn't remove.
    kept_as: &'static str,
    /// Its size, in bytes.
    size: u64,
    /// `checked`, or `damaged` when it can't be read.
    health: &'static str,
    /// Why it's damaged, in English with what SQLite said in it, for logs
    /// and tools: clients word `problem_reason`.
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
    /// Why it's damaged, as a code the client words: `unreadable`,
    /// `inconsistent`, `not_bosh`, `undescribed` or `newer`. More may come.
    #[serde(skip_serializing_if = "Option::is_none")]
    problem_reason: Option<String>,
    /// What goes in the problem's words, by name: `said`, what SQLite or
    /// the system said, as it said it, or `version`, the newer version
    /// that made it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    problem_values: BTreeMap<String, String>,
    /// Whether it holds the server's keys.
    keys: bool,
    /// The version of Bosh that made it.
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    /// Uploads left out past the 2 GB limit.
    uploads_left_out: u64,
}

/// A backup that failed.
#[derive(Serialize, ToSchema)]
pub(crate) struct BackupFailure {
    at: String,
    kind: &'static str,
    /// Why, in English with what the system said in it, for logs and
    /// tools: clients word `reason`, and show this only for a reason they
    /// don't know.
    error: String,
    /// Why, as a code the client words: `no_folder`, `folder_unusable`,
    /// `cant_write`, `upload_unreadable`, `check_failed`, `database`,
    /// `uploads`, `no_keys`, `busy` or `other`. More may come.
    reason: String,
    /// What goes in the reason's words, by name: `folder` or `path`, and
    /// `said`, what the system said, as it said it. `check_failed` has
    /// `problem`, a damaged backup's code (`problem_reason`), and `said`
    /// only where SQLite said something.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    reason_values: BTreeMap<String, String>,
}

/// The passphrase, as far as anyone may know it: never the passphrase.
#[derive(Serialize, ToSchema)]
pub(crate) struct PassphraseInfo {
    /// When it was set.
    set: String,
    /// Whether it seals the keys the server has now. When not (the keys
    /// were replaced since), backups leave the keys out until it's set
    /// again.
    current: bool,
}

/// Why backups can't go to their folder.
#[derive(Serialize, ToSchema)]
pub(crate) struct FolderProblem {
    /// Why, in English, for a reason the client doesn't know.
    error: String,
    /// A code the client words, as a failure's: `no_folder` or
    /// `folder_unusable`. More may come.
    reason: String,
    /// What goes in the reason's words, by name: the `folder`, and `said`,
    /// what the system said.
    reason_values: BTreeMap<String, String>,
}

/// Settings → Backups.
#[derive(Serialize, ToSchema)]
pub(crate) struct BackupsPage {
    /// The folder backups go to.
    folder: String,
    /// Whether it's `backups/` in the data folder.
    folder_is_default: bool,
    /// What sets the folder outside Settings, which can't change it then.
    #[serde(skip_serializing_if = "Option::is_none")]
    folder_set_by: Option<SetBy>,
    /// Why backups can't go to a folder set outside Settings, which checks
    /// the one it saves; left out when they can, and while a backup or a
    /// restore runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    folder_problem: Option<FolderProblem>,
    /// When the daily backup runs, `HH:MM`, in the server's time zone.
    daily_at: String,
    /// The server's time zone, an IANA name, which `daily_at` is in (Settings
    /// → Server).
    time_zone: String,
    keep_daily: u32,
    keep_weekly: u32,
    /// The passphrase that seals the keys in backups; left out while
    /// there's none, and backups leave the keys out.
    #[serde(skip_serializing_if = "Option::is_none")]
    passphrase: Option<PassphraseInfo>,
    /// While a backup is being made: `copying` the database, then
    /// `checking` it whole with the uploads added. More may come.
    #[serde(skip_serializing_if = "Option::is_none")]
    running: Option<&'static str>,
    /// While a restore is prepared, where it is: `checking` the backup,
    /// `unlocking` its keys, `copying` it into place, `backing_up` the
    /// server first (with `running` saying that backup's stage), then
    /// `ready` as the server restarts on it. Left out when none is (or the
    /// last stopped part-way: its answer says why). `backups_changed`
    /// events carry each as `restore`, with `failed` for one that stopped.
    /// More may come.
    #[serde(skip_serializing_if = "Option::is_none")]
    restoring: Option<&'static str>,
    /// With `restoring` from `unlocking` or `copying` on: whether the
    /// restore puts the backup's keys in place (`true`), or the server
    /// keeps its own (`false`). Left out before that's known.
    #[serde(skip_serializing_if = "Option::is_none")]
    restoring_keys: Option<bool>,
    /// With `restoring` at `ready`: the server can't restart itself, so the
    /// restore waits for it to be restarted by hand. Left out otherwise.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    restart_by_hand: bool,
    /// When the last good backup was made.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_good: Option<String>,
    /// When the next daily backup runs.
    next: String,
    /// The backups in the folder, newest first.
    backups: Vec<BackupEntry>,
    /// The failures since the last good backup, newest first.
    failures: Vec<BackupFailure>,
    /// How many people are watching now, for the restore's warning: their
    /// playback stops when the server restarts on a backup. A count, never
    /// who.
    watching: u32,
}

/// What a backup is, checked, before restoring it.
#[derive(Serialize, ToSchema)]
pub(crate) struct BackupFacts {
    made: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
    /// The version of Bosh that made it.
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    /// `current`: this version's schema; `older`: migrated as it's restored.
    opens: &'static str,
    /// Whether it holds the server's keys, so restoring asks for its
    /// passphrase.
    keys: bool,
    /// The server's name in it.
    #[serde(skip_serializing_if = "Option::is_none")]
    server_name: Option<String>,
    accounts: i64,
    libraries: i64,
    uploads_left_out: u64,
}

/// An uploaded backup, checked, ready to restore.
#[derive(Serialize, ToSchema)]
pub(crate) struct Uploaded {
    /// Its id, for restoring it.
    upload: String,
    backup: BackupFacts,
}

/// What changes; a field not sent stays.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct BackupsChange {
    /// `HH:MM`, 24-hour, in `time_zone`.
    daily_at: Option<String>,
    /// A full path to a folder on the server's computer that's there; null
    /// for `backups/` in the data folder. Refused while the server's
    /// environment sets it.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    folder: Option<Option<String>>,
    /// 1 to 60.
    keep_daily: Option<u32>,
    /// 0 to 52.
    keep_weekly: Option<u32>,
}

/// The new passphrase.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PassphraseRequest {
    /// 12 characters at least. Never kept, never shown again.
    passphrase: String,
}

/// What to restore.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RestoreRequest {
    /// A backup in the list, by id.
    backup: Option<String>,
    /// Or an uploaded one, by its upload id.
    upload: Option<String>,
    /// Its passphrase, when it holds the keys.
    passphrase: Option<String>,
    /// Restore without the keys it holds: this server keeps its own.
    #[serde(default)]
    without_keys: bool,
}

/// What a new server restores.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetupRestoreRequest {
    /// The setup code printed in the server's log.
    code: String,
    /// The uploaded backup, by its upload id.
    upload: String,
    passphrase: Option<String>,
    /// Restore without the keys it holds: the server makes new ones.
    #[serde(default)]
    without_keys: bool,
}

/// The restore is ready, and the server restarts on it.
#[derive(Serialize, ToSchema)]
pub(crate) struct Restoring {
    /// The backup of the server as it was, made first; left out on a new
    /// server.
    #[serde(skip_serializing_if = "Option::is_none")]
    backed_up_first: Option<String>,
    /// Whether the server restarts itself on the backup; when it can't,
    /// the restore waits for it to be restarted by hand.
    restarts: bool,
}

fn backups(state: &AppState) -> Result<&Backups, Box<Response>> {
    state
        .backups
        .get()
        .ok_or_else(|| Box::new(ApiError::new(ErrorCode::Unavailable, "serverBackups.notRunning").into_response()))
}

/// An administrator in the web client's own session: never a token
/// (ops.md#security).
async fn admin_session(state: &AppState, headers: &HeaderMap) -> Result<(), Box<Response>> {
    if has_bearer(headers) {
        return Err(Box::new(ApiError::new(ErrorCode::Forbidden, "serverBackups.ownSessionOnly").into_response()));
    }
    admin(state, headers).await.map(|_| ())
}

fn failed(err: &BackupError) -> Response {
    match err {
        BackupError::Busy => ApiError::new(ErrorCode::Conflict, "serverBackups.busy").into_response(),
        BackupError::FolderConfigured => {
            ApiError::new(ErrorCode::Conflict, "serverBackups.setByEnvironment").into_response()
        }
        BackupError::Invalid(why) => {
            let (field, why) = invalid_words(*why);
            invalid(field, why)
        }
        BackupError::NoFolder(path) => {
            invalid("folder", Text::new("serverBackups.noFolder").with("path", path.display().to_string()))
        }
        BackupError::Folder(path, err) => invalid(
            "folder",
            Text::new("serverBackups.cantWriteFolder").with("path", path.display().to_string()).with("why", err),
        ),
        err => {
            tracing::error!("backups failed: {err}");
            ApiError::new(ErrorCode::Internal, "serverBackups.unreadable").into_response()
        }
    }
}

/// The field a reason is about, and its words.
fn invalid_words(why: Invalid) -> (&'static str, Text) {
    match why {
        // The API takes `HH:MM`, checked before this; a time past the day
        // is the same mistake.
        Invalid::DailyAt => ("daily_at", Text::new("serverBackups.timeFormat")),
        Invalid::KeepDaily => ("keep_daily", Text::new("serverBackups.keepDaily").with("most", KEEP_DAILY_AT_MOST)),
        Invalid::KeepWeekly => ("keep_weekly", Text::new("serverBackups.keepWeekly").with("most", KEEP_WEEKLY_AT_MOST)),
        Invalid::FolderNotFull => ("folder", Text::new("serverBackups.folderNotFull")),
        Invalid::PassphraseTooShort => {
            ("passphrase", Text::new("serverBackups.passphraseTooShort").with("least", PASSPHRASE_AT_LEAST))
        }
        Invalid::PassphraseTooLong => {
            ("passphrase", Text::new("serverBackups.passphraseTooLong").with("most", PASSPHRASE_AT_MOST))
        }
        Invalid::CantSeal => ("passphrase", Text::new("serverBackups.cantSeal")),
    }
}

fn kind_name(kind: Kind) -> &'static str {
    kind.as_str()
}

fn kept_name(kept: KeptAs) -> &'static str {
    match kept {
        KeptAs::Daily => "daily",
        KeptAs::Weekly => "weekly",
        KeptAs::UntilNextUpgrade => "until_next_upgrade",
        KeptAs::UntilNextRestore => "until_next_restore",
        KeptAs::UntilNextBackup => "until_next_backup",
        KeptAs::AMonth => "a_month",
        KeptAs::LeftAlone => "left_alone",
    }
}

fn hh_mm(minutes: u32) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn parse_hh_mm(text: &str) -> Option<u32> {
    let (h, m) = text.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60 && text.len() == 5).then_some(h * 60 + m)
}

async fn page(state: &AppState, backups: &Backups) -> Result<BackupsPage, BackupError> {
    let settings = backups.settings().await?;
    let zone = state.context.zone();
    let folder = backups.folder().await?;
    let (listed, problem) = tokio::join!(backups.list(), backups.folder_problem());
    let listed = listed?;
    let runs = backups.runs(50).await?;
    let restoring = backups.restoring();
    let failures = runs
        .iter()
        .take_while(|r| !r.ok)
        .map(|r| BackupFailure {
            at: rfc3339(r.at),
            kind: kind_name(r.kind),
            error: r.error.clone().unwrap_or_default(),
            reason: r.reason.as_ref().map_or_else(|| "other".to_owned(), |why| why.code.clone()),
            reason_values: r.reason.as_ref().map(|why| why.values.clone()).unwrap_or_default(),
        })
        .collect();
    let entries = listed
        .into_iter()
        .map(|l| {
            let (made, kind, health, problem, keys, version, left_out) = match &l.info {
                Ok(info) => (
                    info.made,
                    info.kind.map(kind_name),
                    "checked",
                    None,
                    info.keys,
                    info.version.clone(),
                    info.uploads_left_out,
                ),
                Err(why) => (
                    backups::names::made_from_name(&l.name).unwrap_or(0),
                    None,
                    "damaged",
                    Some(why.clone()),
                    false,
                    None,
                    0,
                ),
            };
            let (problem, problem_reason, problem_values) = match problem {
                Some(p) => (Some(p.error), Some(p.reason.code), p.reason.values),
                None => (None, None, BTreeMap::new()),
            };
            BackupEntry {
                id: l.name,
                made: rfc3339(made),
                kind,
                kept_as: kept_name(l.kept_as),
                size: l.size,
                health,
                problem,
                problem_reason,
                problem_values,
                keys,
                version,
                uploads_left_out: left_out,
            }
        })
        .collect();
    Ok(BackupsPage {
        folder_is_default: settings.folder.is_none(),
        folder_set_by: backups.folder_configured().then_some(SetBy::Environment),
        folder_problem: problem.map(|err| {
            let why = err.reason();
            FolderProblem { error: err.to_string(), reason: why.code, reason_values: why.values }
        }),
        folder: folder.to_string_lossy().into_owned(),
        daily_at: hh_mm(settings.daily_at),
        time_zone: zone.name().to_owned(),
        keep_daily: settings.keep_daily,
        keep_weekly: settings.keep_weekly,
        passphrase: backups.passphrase().await?.map(|p| PassphraseInfo { set: rfc3339(p.set_at), current: p.current }),
        running: backups.stage().map(backups::Stage::as_str),
        restoring: restoring.map(|r| r.stage.as_str()),
        restoring_keys: restoring.and_then(|r| r.keys),
        restart_by_hand: restoring.is_some_and(|r| r.stage == backups::RestoreStage::Ready)
            && state.restart.get().is_none(),
        last_good: backups.last_good().await?.map(rfc3339),
        next: rfc3339(backups::next_daily(state.context.now_ms(), settings.daily_at, &zone)),
        backups: entries,
        failures,
        watching: state.playback.get().map_or(0, |p| u32::try_from(p.watching()).unwrap_or(u32::MAX)),
    })
}

/// Settings → Backups: the backups with their size and health, when and
/// where they're made, the passphrase's state, and how the last ones went.
#[utoipa::path(
    get,
    path = "/server/backups",
    operation_id = "get_backups",
    tag = "server",
    responses(
        (status = 200, description = "Backups", body = BackupsPage),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn list(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = admin_watching(&state, &headers).await {
        return *response;
    }
    let backups = take!(backups(&state));
    match page(&state, backups).await {
        Ok(page) => Json(page).into_response(),
        Err(err) => failed(&err),
    }
}

/// Backs up now, in the background: `running` in the list, and
/// `backups_changed` events, follow it. Asked while a backup is being
/// made, it does nothing more: that one is the backup now.
#[utoipa::path(
    post,
    path = "/server/backups",
    operation_id = "back_up_now",
    tag = "server",
    responses(
        (status = 202, description = "Queued"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn back_up_now(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    if let Err(response) = backups(&state) {
        return *response;
    }
    // A backup being made now is the one asked for: another after it
    // would add nothing. (The daily kind is an hourly check of whether one
    // is due, so it running says nothing.)
    if state.jobs.is_running(backups::jobs::NOW, None) {
        return StatusCode::ACCEPTED.into_response();
    }
    match state.jobs.queue(backups::jobs::NOW, "", jobs::Class::Waiting, true).await {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(err) => {
            tracing::error!("Back up now couldn't be queued: {err}");
            ApiError::new(ErrorCode::Internal, "serverBackups.cantStart").into_response()
        }
    }
}

/// Changes when backups run, where they go and how many are kept, all of
/// them or none. Backups already made stay where they are.
#[utoipa::path(
    patch,
    path = "/server/backups/settings",
    operation_id = "change_backups",
    tag = "server",
    request_body = BackupsChange,
    responses(
        (status = 200, description = "Saved", body = BackupsPage),
        (status = 400, description = "The body isn't backups' settings", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 409, description = "The server's environment sets the folder", body = ApiError),
        (status = 422, description = "A field can't be used; `details.fields` says which", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change(
    State(state): State<AppState>,
    headers: HeaderMap,
    change: Result<Json<BackupsChange>, JsonRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let backups = take!(backups(&state));
    let Ok(Json(change)) = change else {
        return ApiError::new(ErrorCode::BadRequest, "serverBackups.notSettings").into_response();
    };
    let daily_at = match change.daily_at.as_deref().map(parse_hh_mm) {
        Some(None) => return invalid("daily_at", "serverBackups.timeFormat"),
        Some(Some(minutes)) => Some(minutes),
        None => None,
    };
    let folder = match change.folder {
        Some(Some(folder)) if folder.trim().is_empty() => Some(None),
        Some(Some(folder)) => Some(Some(PathBuf::from(folder.trim()))),
        Some(None) => Some(None),
        None => None,
    };
    let change = SettingsChange { daily_at, folder, keep_daily: change.keep_daily, keep_weekly: change.keep_weekly };
    if let Err(err) = backups.change_settings(change).await {
        return failed(&err);
    }
    match page(&state, backups).await {
        Ok(page) => Json(page).into_response(),
        Err(err) => failed(&err),
    }
}

/// Sets the backup passphrase, or a new one: backups from now on hold the
/// server's keys sealed with it. Older backups still open with the one
/// they were made with. The passphrase is never kept or shown.
#[utoipa::path(
    put,
    path = "/server/backups/passphrase",
    operation_id = "set_backup_passphrase",
    tag = "server",
    request_body = PassphraseRequest,
    responses(
        (status = 200, description = "Set", body = PassphraseInfo),
        (status = 400, description = "The body isn't a passphrase", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator's own session", body = ApiError),
        (status = 422, description = "It's too short or too long", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn set_passphrase(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<PassphraseRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = admin_session(&state, &headers).await {
        return *response;
    }
    let backups = take!(backups(&state));
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "serverBackups.notPassphrase").into_response();
    };
    match backups.set_passphrase(Passphrase::new(request.passphrase)).await {
        Ok(state) => Json(PassphraseInfo { set: rfc3339(state.set_at), current: state.current }).into_response(),
        Err(err) => failed(&err),
    }
}

pub(crate) fn facts(checked: &Checked) -> BackupFacts {
    let info = &checked.info;
    BackupFacts {
        made: rfc3339(info.made),
        kind: info.kind.map(kind_name),
        version: info.version.clone(),
        opens: match checked.opens {
            Opens::Current => "current",
            Opens::Older => "older",
        },
        keys: checked.bundle.is_some(),
        server_name: info.server_name.clone(),
        accounts: info.accounts,
        libraries: info.libraries,
        uploads_left_out: info.uploads_left_out,
    }
}

fn restore_failed(err: RestoreError) -> Response {
    match err {
        RestoreError::File(FileError::Damaged(why)) => {
            let reason = FileError::Damaged(why.clone()).problem();
            ApiError::new(ErrorCode::BackupDamaged, "serverBackups.damaged")
                .with_details(serde_json::json!({
                    "problem": why.to_string(),
                    "reason": reason.code,
                    "reason_values": reason.values,
                }))
                .into_response()
        }
        RestoreError::File(FileError::Newer { version }) => ApiError::new(
            ErrorCode::BackupNewer,
            match version.as_deref() {
                Some(v) => Text::new("serverBackups.newer").with("version", v).with("server", SERVER_VERSION),
                None => Text::new("serverBackups.newerUnknown").with("server", SERVER_VERSION),
            },
        )
        .with_details(serde_json::json!({ "version": version }))
        .into_response(),
        RestoreError::PassphraseNeeded => {
            ApiError::new(ErrorCode::PassphraseNeeded, "serverBackups.passphraseNeeded").into_response()
        }
        RestoreError::WrongPassphrase(_) => {
            ApiError::new(ErrorCode::WrongPassphrase, "serverBackups.wrongPassphrase").into_response()
        }
        RestoreError::Backup(err) => failed(&err),
        RestoreError::BackupFirst(err) => {
            tracing::error!("the backup before a restore failed: {err}");
            ApiError::new(ErrorCode::Internal, Text::new("serverBackups.backUpFirstFailed").with("why", err))
                .into_response()
        }
        err => {
            tracing::error!("a restore couldn't be prepared: {err}");
            ApiError::new(ErrorCode::Internal, "serverBackups.restoreNotPrepared").into_response()
        }
    }
}

/// Checks a backup in the list, thoroughly, before restoring it: whole,
/// from this version or an older one, and whether it holds the keys.
#[utoipa::path(
    get,
    path = "/server/backups/{id}/check",
    operation_id = "check_backup",
    tag = "server",
    params(("id" = String, Path, description = "The backup's id")),
    responses(
        (status = 200, description = "It can be restored", body = BackupFacts),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "No such backup", body = ApiError),
        (status = 422, description = "`backup_damaged` or `backup_newer`", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn check(State(state): State<AppState>, headers: HeaderMap, UrlPath(id): UrlPath<String>) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let backups = take!(backups(&state));
    let path = match backups.path_of(&id).await {
        Ok(Some(path)) => path,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return failed(&err),
    };
    match backups::file::check(&path, true).await {
        Ok(checked) => Json(facts(&checked)).into_response(),
        Err(err) => restore_failed(err.into()),
    }
}

/// The uploads' folder, and the file an upload id names: ids are hex, so
/// never a path.
fn upload_path(data: &Path, id: &str) -> Option<PathBuf> {
    let plain = (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit());
    plain.then(|| data.join(restore::UPLOADS).join(format!("{id}.backup")))
}

/// Writes an uploaded backup into the uploads' folder (one at a time; the
/// one before goes), then checks it.
async fn receive(state: &AppState, backups: &Backups, body: Body) -> Response {
    let Ok(_receiving) = state.receiving.try_lock() else {
        return ApiError::new(ErrorCode::Conflict, "serverBackups.uploadBusy").into_response();
    };
    let folder = backups.data().join(restore::UPLOADS);
    let _ = tokio::fs::remove_dir_all(&folder).await;
    if let Err(err) = backups::fs::create_private_dir(&folder) {
        tracing::error!("can't make the uploads' folder {}: {err}", folder.display());
        return ApiError::new(ErrorCode::Internal, "serverBackups.uploadNotKept").into_response();
    }
    let id = state.context.new_id().simple().to_string();
    let Some(path) = upload_path(backups.data(), &id) else {
        return ApiError::new(ErrorCode::Internal, "serverBackups.uploadNotKept").into_response();
    };
    if let Err(response) = write_body(&path, body).await {
        let _ = tokio::fs::remove_file(&path).await;
        return *response;
    }
    match backups::file::check(&path, true).await {
        Ok(checked) => Json(Uploaded { upload: id, backup: facts(&checked) }).into_response(),
        Err(err) => {
            let _ = tokio::fs::remove_file(&path).await;
            restore_failed(err.into())
        }
    }
}

async fn write_body(path: &Path, body: Body) -> Result<(), Box<Response>> {
    let internal = |err: std::io::Error| {
        tracing::error!("an uploaded backup couldn't be written: {err}");
        Box::new(ApiError::new(ErrorCode::Internal, "serverBackups.uploadNotKept").into_response())
    };
    let mut file = backups::fs::private_file(path).map(tokio::fs::File::from_std).map_err(internal)?;
    let mut stream = body.into_data_stream();
    let mut written = 0_u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| {
            Box::new(ApiError::new(ErrorCode::BadRequest, "serverBackups.uploadCutShort").into_response())
        })?;
        written = written.saturating_add(chunk.len() as u64);
        if written > UPLOAD_AT_MOST {
            return Err(Box::new(
                ApiError::new(
                    ErrorCode::TooLarge,
                    Text::new("serverBackups.uploadTooLarge").with("most", UPLOAD_AT_MOST / GIB),
                )
                .into_response(),
            ));
        }
        file.write_all(&chunk).await.map_err(internal)?;
    }
    file.sync_all().await.map_err(internal)?;
    Ok(())
}

/// Uploads a backup file to restore from (as when moving to a new
/// computer), and checks it. The body is the file itself. It's kept until
/// it's restored, another is uploaded, or the server restarts.
#[utoipa::path(
    post,
    path = "/server/backups/uploads",
    operation_id = "upload_backup",
    tag = "server",
    request_body(content = Vec<u8>, content_type = "application/octet-stream", description = "The backup file"),
    responses(
        (status = 200, description = "Uploaded and checked", body = Uploaded),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator's own session", body = ApiError),
        (status = 409, description = "A backup is being uploaded or restored", body = ApiError),
        (status = 413, description = "Over 64 GiB", body = ApiError),
        (status = 422, description = "`backup_damaged` or `backup_newer`", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn upload(State(state): State<AppState>, headers: HeaderMap, body: Body) -> Response {
    if let Err(response) = admin_session(&state, &headers).await {
        return *response;
    }
    let backups = take!(backups(&state));
    receive(&state, backups, body).await
}

/// Restores a backup, replacing everything: checks it and its passphrase,
/// backs up the server as it is now, then restarts on the backup.
/// Everyone signs in again afterwards. Each stage it reaches is on the
/// event stream (`backups_changed` with `restore`) and in the list's
/// `restoring`, for a screen to follow while this answers.
#[utoipa::path(
    post,
    path = "/server/backups/restore",
    operation_id = "restore_backup",
    tag = "server",
    request_body = RestoreRequest,
    responses(
        (status = 202, description = "Ready: the server restarts on it now", body = Restoring),
        (status = 400, description = "The body names no backup", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator's own session", body = ApiError),
        (status = 404, description = "No such backup or upload", body = ApiError),
        (status = 409, description = "A backup or restore is running, or a backup is being uploaded", body = ApiError),
        (status = 422, description = "`backup_damaged`, `backup_newer`, `passphrase_needed` or `wrong_passphrase`", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn restore(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<RestoreRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = admin_session(&state, &headers).await {
        return *response;
    }
    let backups = take!(backups(&state));
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "serverBackups.notWhatToRestore").into_response();
    };
    let (path, uploaded) = match (&request.backup, &request.upload) {
        (Some(id), None) => match backups.path_of(id).await {
            Ok(Some(path)) => (path, false),
            Ok(None) => return ApiError::not_found().into_response(),
            Err(err) => return failed(&err),
        },
        (None, Some(id)) => match upload_path(backups.data(), id) {
            Some(path) if path.is_file() => (path, true),
            _ => return ApiError::not_found().into_response(),
        },
        _ => return ApiError::new(ErrorCode::BadRequest, "serverBackups.backupOrUpload").into_response(),
    };
    let passphrase = request.passphrase.map(Passphrase::new);
    run_restore(&state, path, uploaded, passphrase, request.without_keys, true).await
}

/// Checks, prepares and starts a restore, in a task of its own: a client
/// that goes away part-way neither stops it half done nor stops the
/// restart that finishes it.
async fn run_restore(
    state: &AppState,
    path: PathBuf,
    uploaded: bool,
    passphrase: Option<Passphrase>,
    without_keys: bool,
    back_up_first: bool,
) -> Response {
    let state = state.clone();
    let task = tokio::spawn(async move {
        let Some(backups) = state.backups.get() else {
            return ApiError::new(ErrorCode::Unavailable, "serverBackups.notRunning").into_response();
        };
        // No upload starts (replacing the one before) while a restore runs.
        let Ok(_receiving) = state.receiving.try_lock() else {
            return ApiError::new(ErrorCode::Conflict, "serverBackups.uploadBusy").into_response();
        };
        if uploaded && !path.is_file() {
            return ApiError::not_found().into_response();
        }
        let prepared = backups.check_and_prepare_restore(&path, passphrase, without_keys, back_up_first).await;
        match prepared {
            Ok((_, before)) => {
                if uploaded {
                    let _ = tokio::fs::remove_file(&path).await;
                }
                let backed_up_first = before.and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
                let restarts = restart_soon(&state);
                (StatusCode::ACCEPTED, Json(Restoring { backed_up_first, restarts })).into_response()
            }
            Err(err) => restore_failed(err),
        }
    });
    task.await.unwrap_or_else(|err| {
        tracing::error!("a restore's task failed: {err}");
        ApiError::new(ErrorCode::Internal, "serverBackups.restoreFailed").into_response()
    })
}

/// Restarts the server once the answer's had time to go; answers whether
/// it can.
fn restart_soon(state: &AppState) -> bool {
    let Some(restart) = state.restart.get().cloned() else {
        tracing::warn!("a restore is ready, but this server can't restart itself: restart it to finish");
        return false;
    };
    tokio::spawn(async move {
        tokio::time::sleep(RESTART_AFTER).await;
        restart.send_replace(true);
    });
    true
}

/// Uploads a backup to a new server to restore it, with the setup code in
/// the `X-Setup-Code` header, while the server has no account yet. The body
/// is the file itself; it's checked.
#[utoipa::path(
    post,
    path = "/auth/setup/backups",
    operation_id = "setup_upload_backup",
    tag = "auth",
    params(("X-Setup-Code" = String, Header, description = "The setup code printed in the server's log")),
    request_body(content = Vec<u8>, content_type = "application/octet-stream", description = "The backup file"),
    responses(
        (status = 200, description = "Uploaded and checked", body = Uploaded),
        (status = 403, description = "The setup code is wrong", body = ApiError),
        (status = 409, description = "Already set up, or a backup is being uploaded or restored", body = ApiError),
        (status = 413, description = "Over 64 GiB", body = ApiError),
        (status = 422, description = "`backup_damaged` or `backup_newer`", body = ApiError),
        (status = 429, description = "Too many wrong codes", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn setup_upload(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let code = headers.get(SETUP_CODE_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    // Checked before the body is read: no one without it uploads anything.
    if let Err(err) = state.accounts.check_setup_code(&code, &device(&headers, address)).await {
        return crate::auth::error(err);
    }
    let backups = take!(backups(&state));
    receive(&state, backups, body).await
}

/// Restores an uploaded backup on a new server, with the setup code, while
/// it has no account yet; it restarts on the backup.
#[utoipa::path(
    post,
    path = "/auth/setup/restore",
    operation_id = "setup_restore",
    tag = "auth",
    request_body = SetupRestoreRequest,
    responses(
        (status = 202, description = "Ready: the server restarts on it now", body = Restoring),
        (status = 400, description = "The body isn't a restore", body = ApiError),
        (status = 403, description = "The setup code is wrong", body = ApiError),
        (status = 404, description = "No such upload", body = ApiError),
        (status = 409, description = "Already set up, or a backup is being uploaded", body = ApiError),
        (status = 422, description = "`backup_damaged`, `backup_newer`, `passphrase_needed` or `wrong_passphrase`", body = ApiError),
        (status = 429, description = "Too many wrong codes", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn setup_restore(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    request: Result<Json<SetupRestoreRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "serverBackups.notRestore").into_response();
    };
    if let Err(err) = state.accounts.check_setup_code(&request.code, &device(&headers, address)).await {
        return crate::auth::error(err);
    }
    let backups = take!(backups(&state));
    let Some(path) = upload_path(backups.data(), &request.upload).filter(|p| p.is_file()) else {
        return ApiError::not_found().into_response();
    };
    let passphrase = request.passphrase.map(Passphrase::new);
    run_restore(&state, path, true, passphrase, request.without_keys, false).await
}

/// Each change on the event stream, to administrators: `backups_changed`
/// with the `stage` a backup reached, the `file` it made, why it failed
/// (`reason` and `reason_values`, which clients word, and `error`, in
/// English for logs), the stage a restore reached as `restore` (with `keys`,
/// whether it puts the backup's keys in place, once that's known), or
/// nothing when the settings changed.
pub async fn send_changes(mut changes: tokio::sync::broadcast::Receiver<backups::Change>, hub: crate::Hub) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        let change = match changes.recv().await {
            Ok(change) => change,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        hub.publish(Event::new(EventType::BackupsChanged, Audience::Administrators, change_data(change)));
    }
}

/// What a `backups_changed` event says of `change`.
fn change_data(change: backups::Change) -> serde_json::Map<String, serde_json::Value> {
    let mut data = serde_json::Map::new();
    match change {
        backups::Change::Stage(stage) => {
            data.insert("stage".into(), stage.as_str().into());
        }
        backups::Change::Made { file } => {
            data.insert("file".into(), file.into());
        }
        backups::Change::Failed { error, reason } => {
            data.insert("error".into(), error.into());
            data.insert("reason".into(), reason.code.into());
            // As the list has them: none when there are none.
            if !reason.values.is_empty()
                && let Ok(values) = serde_json::to_value(reason.values)
            {
                data.insert("reason_values".into(), values);
            }
        }
        backups::Change::Restore(restoring) => {
            data.insert("restore".into(), restoring.stage.as_str().into());
            if let Some(keys) = restoring.keys {
                data.insert("keys".into(), keys.into());
            }
        }
        backups::Change::Settings => {}
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restores_events_say_its_keys_once_known() {
        let told = |stage, keys| {
            serde_json::Value::Object(change_data(backups::Change::Restore(backups::Restoring { stage, keys })))
        };
        assert_eq!(told(backups::RestoreStage::Checking, None), serde_json::json!({ "restore": "checking" }));
        assert_eq!(
            told(backups::RestoreStage::Unlocking, Some(true)),
            serde_json::json!({ "restore": "unlocking", "keys": true })
        );
        assert_eq!(told(backups::RestoreStage::Failed, None), serde_json::json!({ "restore": "failed" }));
        assert_eq!(
            told(backups::RestoreStage::Copying, Some(true)),
            serde_json::json!({ "restore": "copying", "keys": true })
        );
        assert_eq!(
            told(backups::RestoreStage::Ready, Some(false)),
            serde_json::json!({ "restore": "ready", "keys": false })
        );
    }

    #[test]
    fn times_of_day() {
        assert_eq!(parse_hh_mm("03:00"), Some(180));
        assert_eq!(parse_hh_mm("23:59"), Some(1439));
        for bad in ["24:00", "3:00", "03:60", "0300", "03:00:00", ""] {
            assert_eq!(parse_hh_mm(bad), None, "{bad}");
        }
        assert_eq!(hh_mm(185), "03:05");
    }

    #[test]
    fn upload_ids_are_never_paths() {
        let data = Path::new("/data");
        assert!(upload_path(data, "0193b2d47c1e7a519f0e3c2a1b4d5e6f").is_some());
        for bad in ["", "../x", "a/b", "abc.backup", "g1"] {
            assert!(upload_path(data, bad).is_none(), "{bad}");
        }
    }
}
