mod fields;
mod layout;
mod references;
mod strict;

use accounts::moonbase::{Change, Layer, Settings};
use axum::Json;
use axum::extract::{FromRequest, FromRequestParts, Request, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use bytes::Bytes;
use serde_json::{Value, json};

use super::SignedIn;
use crate::{AsAsked, Caller, Jellyfin, Presented};

type Answer = Result<Json<Value>, StatusCode>;
const BAD: StatusCode = StatusCode::BAD_REQUEST;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Device {
    Global,
    Desktop,
    Mobile,
    Tv,
}

impl Device {
    const ALL: [(&'static str, Self); 4] =
        [("global", Self::Global), ("desktop", Self::Desktop), ("mobile", Self::Mobile), ("tv", Self::Tv)];

    fn parse(name: &str) -> Result<Self, StatusCode> {
        Self::ALL.into_iter().find(|(s, _)| s.eq_ignore_ascii_case(name)).map(|(_, d)| d).ok_or(BAD)
    }

    fn from_path(extensions: &axum::http::Extensions) -> Result<Option<Self>, StatusCode> {
        let path = extensions.get::<AsAsked>().ok_or(BAD)?;
        path.part(3).as_deref().map(Self::parse).transpose()
    }

    fn slot(self, values: &mut Settings) -> &mut Layer {
        match self {
            Self::Global => &mut values.global,
            Self::Desktop => &mut values.desktop,
            Self::Mobile => &mut values.mobile,
            Self::Tv => &mut values.tv,
        }
    }

    fn resolve(self, mut values: Settings) -> Layer {
        let mut layer = std::mem::take(&mut values.global);
        merge(&mut layer, std::mem::take(self.slot(&mut values)));
        layer
    }
}

impl FromRequestParts<Jellyfin> for Device {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _: &Jellyfin) -> Result<Self, StatusCode> {
        Self::from_path(&parts.extensions)?.ok_or(BAD)
    }
}

// The two Home representations select one layout. A legacy order alone
// supersedes detailed sections, both on save and across inheritance.
fn merge(layer: &mut Layer, incoming: Layer) {
    if incoming.contains_key("homeRowOrder") {
        layer.remove("homeSections");
    }
    layer.extend(incoming);
}

pub(super) fn resolve(values: Settings, device: &str) -> Result<Layer, StatusCode> {
    Ok(Device::parse(device)?.resolve(values))
}

const INTERNAL: StatusCode = StatusCode::INTERNAL_SERVER_ERROR;

fn failure(err: accounts::AccountsError) -> StatusCode {
    match err {
        accounts::AccountsError::NotFound => StatusCode::UNAUTHORIZED,
        _ => INTERNAL,
    }
}

async fn load(
    jf: &Jellyfin,
    mut caller: Caller,
    presented: &str,
) -> Result<Option<accounts::moonbase::Saved>, StatusCode> {
    let accounts = &jf.inner.accounts;
    let Some(mut saved) = accounts.moonbase_settings(&caller.token).await.map_err(failure)? else { return Ok(None) };
    for (_, device) in Device::ALL {
        let slot = device.slot(&mut saved.settings);
        *slot = fields::project(slot).map_err(|_| INTERNAL)?;
    }
    references::filter(jf, &mut caller, &mut saved.settings, false).await?;
    accounts.moonbase_viewer(&caller.token, presented).await.map_err(failure)?;
    Ok(Some(saved))
}

pub(super) async fn resolved(
    State(jf): State<Jellyfin>,
    SignedIn(caller): SignedIn,
    Presented(presented): Presented,
    device: Device,
) -> Result<Json<Layer>, StatusCode> {
    let mut resolved = device.resolve(jf.inner.moonbase.policy.defaults.clone());
    if let Some(saved) = load(&jf, caller, &presented).await? {
        merge(&mut resolved, device.resolve(saved.settings));
    }
    if resolved.is_empty() {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(Json(resolved))
}

pub(super) async fn read(
    State(jf): State<Jellyfin>,
    SignedIn(caller): SignedIn,
    Presented(presented): Presented,
) -> Answer {
    let mut saved = load(&jf, caller, &presented).await?.ok_or(StatusCode::NOT_FOUND)?;
    let mut body = json!({
        "schemaVersion": 2, "lastUpdated": saved.updated, "lastUpdatedBy": "unknown",
        "syncEnabled": true,
    });
    for (name, device) in Device::ALL {
        let values = device.slot(&mut saved.settings);
        if device == Device::Global || !values.is_empty() {
            body[name] = Value::Object(std::mem::take(values));
        }
    }
    Ok(Json(body))
}

// Use the router's body limit, but never return or log a parser error.
pub(super) struct Patch {
    values: Settings,
    replace: bool,
}

impl FromRequest<Jellyfin> for Patch {
    type Rejection = StatusCode;

    async fn from_request(request: Request, jf: &Jellyfin) -> Result<Self, StatusCode> {
        if !crate::users::is_json(request.headers()) {
            return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
        }
        let profile = Device::from_path(request.extensions())?;
        let bytes = Bytes::from_request(request, jf).await.map_err(|err| err.status())?;
        let body = strict::parse(&bytes)?;
        let mut values = Settings::default();
        let replace = match body.get("mergeMode") {
            None => false,
            Some(mode) if mode == "merge" => false,
            Some(mode) if mode == "replace" && profile.is_none() => true,
            _ => return Err(BAD),
        };
        if let Some(profile) = profile {
            *profile.slot(&mut values) = fields::project(body["profile"].as_object().ok_or(BAD)?)?;
        } else {
            let settings = body["settings"].as_object().ok_or(BAD)?;
            if settings.get("schemaVersion").is_some_and(|v| v.as_u64() != Some(2)) {
                return Err(BAD);
            }
            for (name, device) in Device::ALL {
                if let Some(value) = settings.get(name) {
                    let source = value.as_object().ok_or(BAD)?;
                    let layer = fields::project(source)?;
                    // GET includes an empty global object for a device-only save.
                    if replace && !source.is_empty() && layer.is_empty() {
                        return Err(BAD);
                    }
                    *device.slot(&mut values) = layer;
                }
            }
        }
        if values == Settings::default() {
            return Err(BAD);
        }
        Ok(Self { values, replace })
    }
}

fn apply(mut saved: Settings, mut patch: Patch) -> Result<Settings, StatusCode> {
    for (_, device) in Device::ALL {
        let incoming = std::mem::take(device.slot(&mut patch.values));
        if incoming.is_empty() {
            continue;
        }
        let layer = device.slot(&mut saved);
        merge(layer, incoming);
        if serde_json::to_vec(layer).map_err(|_| INTERNAL)?.len() > 48 * 1024 {
            return Err(BAD);
        }
    }
    Ok(saved)
}

enum Operation {
    Save(Patch),
    Clear(Device),
    Reset,
}

async fn edit(jf: &Jellyfin, mut caller: Caller, presented: &str, operation: Operation) -> Result<Change, StatusCode> {
    let edit = jf.inner.accounts.edit_moonbase_settings(&caller.token, presented).await.map_err(failure)?;
    let after = match operation {
        Operation::Save(mut patch) => {
            caller.token = edit.viewer().clone();
            references::filter(jf, &mut caller, &mut patch.values, true).await?;
            let saved = if patch.replace { Settings::default() } else { edit.settings() };
            apply(saved, patch)?
        }
        Operation::Clear(device) => {
            let mut saved = edit.settings();
            device.slot(&mut saved).clear();
            saved
        }
        Operation::Reset => Settings::default(),
    };
    let result = edit.commit(after).await.map_err(failure)?;
    if !matches!(result, Change::Unchanged) {
        jf.inner.moonbase.subscriptions.changed(caller.token.profile);
    }
    Ok(result)
}

pub(super) async fn save(
    State(jf): State<Jellyfin>,
    SignedIn(caller): SignedIn,
    Presented(presented): Presented,
    patch: Patch,
) -> Answer {
    let profile = caller.token.profile;
    let change = edit(&jf, caller, &presented, Operation::Save(patch)).await?;
    Ok(Json(json!({"Success": true, "Created": matches!(change, Change::Created), "UserId": profile.to_string()})))
}

pub(super) async fn reset(
    State(jf): State<Jellyfin>,
    SignedIn(caller): SignedIn,
    Presented(presented): Presented,
) -> Answer {
    edit(&jf, caller, &presented, Operation::Reset).await?;
    Ok(Json(json!({"Success": true, "Message": ""})))
}

pub(super) async fn clear(
    State(jf): State<Jellyfin>,
    SignedIn(caller): SignedIn,
    Presented(presented): Presented,
    device: Device,
) -> Answer {
    if device == Device::Global {
        return Err(BAD);
    }
    edit(&jf, caller, &presented, Operation::Clear(device)).await?;
    Ok(Json(json!({"Success": true, "Message": ""})))
}
