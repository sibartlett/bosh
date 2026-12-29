//! The account's saved device groups (playback.md#saved-device-groups).
//! These routes only read targets. No command or session comes from saving.

use std::collections::HashMap;

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use playback::groups::{self, Group, Member};
use serde::{Deserialize, Serialize};
use targets::{Capability, TargetKind, Who};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::language::Lang;
use crate::{AppState, Viewer, remote::browser_id};

#[derive(Serialize, ToSchema)]
pub(crate) struct DeviceGroups {
    can_edit: bool,
    /// The choices for a new group, by name.
    devices: Vec<GroupDevice>,
    groups: Vec<DeviceGroup>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct DeviceGroup {
    id: Uuid,
    name: String,
    version: i64,
    /// Visible members, including unavailable ones.
    members: Vec<GroupDevice>,
    /// Other members count toward both limits, but aren't named.
    hidden: usize,
}

#[derive(Clone, Serialize, ToSchema)]
pub(crate) struct GroupDevice {
    /// Stable target id from the remote socket.
    id: Uuid,
    name: String,
    apple_tv: bool,
    /// Reachable now. A future play must check again.
    available: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewDeviceGroup {
    name: String,
    /// Two to ten distinct target ids from the device choices.
    members: Vec<Uuid>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditDeviceGroup {
    /// The version that was opened for editing.
    version: i64,
    name: Option<String>,
    #[serde(default)]
    add: Vec<Uuid>,
    #[serde(default)]
    remove: Vec<Uuid>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct DeleteDeviceGroup {
    /// The version that was shown for confirmation.
    version: i64,
}

fn failed(err: impl std::fmt::Display) -> ApiError {
    tracing::error!("device groups couldn't be read or written: {err}");
    ApiError::new(ErrorCode::Internal, "errors.cantAnswerNow")
}

fn invalid_members() -> ApiError {
    ApiError::invalid("members", "groups.invalidMembers")
}

fn bad_request(_: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::BadRequest, "groups.notARequest")
}

async fn viewer(state: &AppState, headers: &HeaderMap) -> Result<Viewer, ApiError> {
    state.auth.viewer(headers).await.ok_or_else(ApiError::unauthorized)
}

fn group_error(err: groups::Error) -> ApiError {
    match err {
        groups::Error::NotFound => ApiError::not_found(),
        groups::Error::Changed => ApiError::new(ErrorCode::Conflict, "groups.changed"),
        groups::Error::Taken => ApiError::invalid("name", "groups.taken"),
        err => failed(err),
    }
}

async fn check_editor(state: &AppState, viewer: Viewer) -> Result<(), ApiError> {
    if state.seer.limits_seeing(viewer.profile).await.map_err(failed)? {
        return Err(ApiError::new(ErrorCode::Forbidden, "groups.limited"));
    }
    Ok(())
}

/// A fresh view of the account's players and the household's TVs. Never
/// forward a target's state, profile, pairing data or network address.
struct Devices {
    choices: Vec<Uuid>,
    by_id: HashMap<Uuid, GroupDevice>,
    sees_tvs: bool,
}

impl Devices {
    async fn read(state: &AppState, viewer: Viewer, language: Lang) -> Result<Self, ApiError> {
        let account = viewer.account;
        let known = match state.casting.get() {
            Some(casting) if state.accounts.is_home(account).await.map_err(failed)? => {
                casting.known_devices().await.map_err(failed)?
            }
            _ => None,
        };
        let sees_tvs = known.is_some();
        let tvs: HashMap<_, _> = known
            .into_iter()
            .flatten()
            .filter(|d| {
                d.found.protocol == cast::Protocol::AirPlay && cast::profiles::apple_tv(d.found.model.as_deref())
            })
            .map(|d| (cast::target_id(&d.found.key()), d.paired == Some(true)))
            .collect();
        let mut by_id = HashMap::new();
        for (device, name) in playback::Downloads::browser_names(&state.db, account).await.map_err(failed)? {
            let id = browser_id(account, device);
            by_id.insert(id, GroupDevice { id, name, apple_tv: false, available: false });
        }
        let mut choices = Vec::new();
        for target in state.targets.list(&Who { account, profile: viewer.profile }) {
            let id = target.id;
            let description = target.description;
            let paired = match description.kind {
                TargetKind::Player if description.device.is_some_and(|d| browser_id(account, d) == id) => true,
                TargetKind::Airplay => {
                    let Some(&paired) = tvs.get(&id) else { continue };
                    paired
                }
                _ => continue,
            };
            let available = paired && target.reachable && description.can.contains(&Capability::Play);
            if available {
                choices.push(id);
            }
            by_id.insert(
                id,
                GroupDevice {
                    id,
                    name: description.worded(language.0),
                    apple_tv: description.kind == TargetKind::Airplay,
                    available,
                },
            );
        }
        Ok(Self { choices, by_id, sees_tvs })
    }

    fn visible(&self, member: &Member) -> bool {
        !member.apple_tv || self.sees_tvs
    }

    fn device(&self, member: &Member) -> GroupDevice {
        self.by_id.get(&member.id).cloned().unwrap_or_else(|| GroupDevice {
            id: member.id,
            name: member.name.clone(),
            apple_tv: member.apple_tv,
            available: false,
        })
    }

    fn show(&self, group: Group) -> DeviceGroup {
        let members: Vec<_> = group.members.iter().filter(|m| self.visible(m)).map(|m| self.device(m)).collect();
        DeviceGroup {
            id: group.id,
            name: group.name,
            version: group.version,
            hidden: group.members.len() - members.len(),
            members,
        }
    }

    fn change(&self, group: &mut Group, add: &[Uuid], remove: &[Uuid]) -> Result<(), ApiError> {
        // Only explicit removals count. Losing sight of a member (even
        // since opening the editor) can never remove it.
        for id in remove {
            let at = group.members.iter().position(|m| m.id == *id && self.visible(m)).ok_or_else(invalid_members)?;
            group.members.remove(at);
        }
        if !(2..=10).contains(&(group.members.len() + add.len())) {
            return Err(invalid_members());
        }
        for id in add {
            if remove.contains(id) || group.members.iter().any(|m| m.id == *id) {
                return Err(invalid_members());
            }
            let device = self.by_id.get(id).filter(|d| d.available).ok_or_else(invalid_members)?;
            group.members.push(Member { id: *id, name: device.name.clone(), apple_tv: device.apple_tv });
        }
        Ok(())
    }
}

/// Lists saved groups and devices that can be added now. Uses the cast
/// menu's last discovery. Does not contact a device.
#[utoipa::path(
    get, path = "/together/groups", operation_id = "list_device_groups", tag = "remote",
    responses(
        (status = 200, description = "The account's groups and choices", body = DeviceGroups),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
) -> Result<Json<DeviceGroups>, ApiError> {
    let viewer = viewer(&state, &headers).await?;
    let groups = groups::list(&state.db, viewer.account).await.map_err(failed)?;
    let can_edit = !state.seer.limits_seeing(viewer.profile).await.map_err(failed)?;
    let devices = Devices::read(&state, viewer, language).await?;
    Ok(Json(DeviceGroups {
        can_edit,
        groups: groups.into_iter().map(|g| devices.show(g)).collect(),
        devices: devices.choices.iter().filter_map(|id| devices.by_id.get(id).cloned()).collect(),
    }))
}

/// Saves a selection for the account without starting playback.
#[utoipa::path(
    post, path = "/together/groups", operation_id = "create_device_group", tag = "remote",
    request_body = NewDeviceGroup,
    responses(
        (status = 201, description = "The saved group", body = DeviceGroup),
        (status = 400, description = "Malformed request", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile has viewing limits", body = ApiError),
        (status = 422, description = "Invalid or taken name, or invalid selection", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn create(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    body: Result<Json<NewDeviceGroup>, JsonRejection>,
) -> Result<(StatusCode, Json<DeviceGroup>), ApiError> {
    let viewer = viewer(&state, &headers).await?;
    let Json(body) = body.map_err(bad_request)?;
    let edit = EditDeviceGroup { version: 0, name: Some(body.name), add: body.members, remove: vec![] };
    Ok((StatusCode::CREATED, save(&state, language, viewer, None, edit).await?))
}

/// Renames a group or changes its selection. Omitted members stay.
#[utoipa::path(
    patch, path = "/together/groups/{id}", operation_id = "edit_device_group", tag = "remote",
    params(("id" = Uuid, Path, description = "The saved group")),
    request_body = EditDeviceGroup,
    responses(
        (status = 200, description = "The changed group", body = DeviceGroup),
        (status = 400, description = "Malformed request", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile has viewing limits", body = ApiError),
        (status = 404, description = "No such group in this account", body = ApiError),
        (status = 409, description = "The group changed", body = ApiError),
        (status = 422, description = "Invalid or taken name, or invalid selection", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn edit(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    body: Result<Json<EditDeviceGroup>, JsonRejection>,
) -> Result<Json<DeviceGroup>, ApiError> {
    let viewer = viewer(&state, &headers).await?;
    let Path(id) = path.map_err(|_| ApiError::not_found())?;
    save(&state, language, viewer, Some(id), body.map_err(bad_request)?.0).await
}

async fn save(
    state: &AppState,
    language: Lang,
    viewer: Viewer,
    id: Option<Uuid>,
    edit: EditDeviceGroup,
) -> Result<Json<DeviceGroup>, ApiError> {
    let mut tx = state.db.write().await.map_err(failed)?;
    check_editor(state, viewer).await?;
    let mut group = match id {
        Some(id) => groups::existing(&mut tx, viewer.account, id, edit.version).await.map_err(group_error)?,
        None => Group { id: state.context.new_id(), name: String::new(), version: 0, members: vec![] },
    };
    if let Some(name) = edit.name {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
            return Err(ApiError::invalid("name", "groups.invalidName"));
        }
        group.name = name.to_owned();
    }
    let devices = Devices::read(state, viewer, language).await?;
    devices.change(&mut group, &edit.add, &edit.remove)?;
    groups::save(&mut tx, viewer.account, &mut group).await.map_err(group_error)?;
    tx.commit().await.map_err(failed)?;
    Ok(Json(devices.show(group)))
}

/// Deletes the saved selection only.
#[utoipa::path(
    delete, path = "/together/groups/{id}", operation_id = "delete_device_group", tag = "remote",
    params(("id" = Uuid, Path, description = "The saved group"), DeleteDeviceGroup),
    responses(
        (status = 204, description = "Deleted"),
        (status = 400, description = "Missing or malformed version", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile has viewing limits", body = ApiError),
        (status = 404, description = "No such group in this account", body = ApiError),
        (status = 409, description = "The group changed", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<DeleteDeviceGroup>, QueryRejection>,
) -> Result<StatusCode, ApiError> {
    let viewer = viewer(&state, &headers).await?;
    let Path(id) = path.map_err(|_| ApiError::not_found())?;
    let Query(query) = query.map_err(bad_request)?;
    let mut tx = state.db.write().await.map_err(failed)?;
    check_editor(&state, viewer).await?;
    groups::existing(&mut tx, viewer.account, id, query.version).await.map_err(group_error)?;
    groups::delete(&mut tx, viewer.account, id).await.map_err(failed)?;
    tx.commit().await.map_err(failed)?;
    Ok(StatusCode::NO_CONTENT)
}
