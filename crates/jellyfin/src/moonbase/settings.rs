mod fields;
mod layout;
mod references;
mod strict;

use accounts::moonbase::{Change, KeyChange, Keys, Layer, Resets, Settings};
use axum::Json;
use axum::extract::{FromRequest, FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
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
        [Self::Global.entry(), Self::Desktop.entry(), Self::Mobile.entry(), Self::Tv.entry()];

    const fn entry(self) -> (&'static str, Self) {
        (self.name(), self)
    }

    fn parse(name: &str) -> Result<Self, StatusCode> {
        Self::ALL.into_iter().find(|(s, _)| s.eq_ignore_ascii_case(name)).map(|(_, d)| d).ok_or(BAD)
    }

    fn from_path(extensions: &axum::http::Extensions) -> Result<Option<Self>, StatusCode> {
        let path = extensions.get::<AsAsked>().ok_or(BAD)?;
        path.part(3).as_deref().map(Self::parse).transpose()
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Desktop => "desktop",
            Self::Mobile => "mobile",
            Self::Tv => "tv",
        }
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
        accounts::AccountsError::NoSecretKey => StatusCode::SERVICE_UNAVAILABLE,
        _ => INTERNAL,
    }
}

async fn project(jf: &Jellyfin, caller: &mut Caller, saved: &Settings) -> Result<Settings, StatusCode> {
    let layer = |values| fields::project(values).map_err(|_| INTERNAL);
    let mut settings = Settings {
        global: layer(&saved.global)?,
        desktop: layer(&saved.desktop)?,
        mobile: layer(&saved.mobile)?,
        tv: layer(&saved.tv)?,
    };
    references::filter(jf, caller, &mut settings, false).await?;
    Ok(settings)
}

pub(super) async fn resolved(
    State(jf): State<Jellyfin>,
    SignedIn(mut caller): SignedIn,
    Presented(presented): Presented,
    device: Device,
) -> Result<Response, StatusCode> {
    let read = jf.inner.accounts.edit_moonbase_settings(&caller.token, &presented).await.map_err(failure)?;
    // The writer may have been busy while the profile's limits changed.
    caller.token = read.viewer().clone();
    caller.limits = jf.limits_of(&caller.token).await.map_err(|_| INTERNAL)?;
    let saved = project(&jf, &mut caller, read.settings()).await?;
    let mut resolved = device.resolve(jf.inner.moonbase.policy.defaults.clone());
    merge(&mut resolved, device.resolve(saved));
    layout::references(&mut resolved, None)?;
    resolved.extend(read.resolved_keys(device.name()).await.map_err(failure)?);
    if resolved.is_empty() {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(([(header::CACHE_CONTROL, "private, no-store")], Json(resolved)).into_response())
}

pub(super) async fn read(
    State(jf): State<Jellyfin>,
    SignedIn(mut caller): SignedIn,
    Presented(presented): Presented,
) -> Answer {
    let accounts = &jf.inner.accounts;
    let mut saved = accounts.moonbase_settings(&caller.token).await.map_err(failure)?.ok_or(StatusCode::NOT_FOUND)?;
    saved.settings = project(&jf, &mut caller, &saved.settings).await?;
    accounts.moonbase_viewer(&caller.token, &presented).await.map_err(failure)?;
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

pub(super) struct Upload(Caller, Resets);

impl FromRequestParts<Jellyfin> for Upload {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, jf: &Jellyfin) -> Result<Self, Self::Rejection> {
        let SignedIn(caller) = SignedIn::from_request_parts(parts, jf).await?;
        let resets = jf.inner.accounts.moonbase_resets(&caller.token).await.map_err(|e| failure(e).into_response())?;
        Ok(Self(caller, resets))
    }
}

// Use the router's body limit, but never return or log a parser error.
pub(super) struct Patch {
    values: Settings,
    keys: Keys,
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
        let mut body = strict::parse(&bytes)?;
        let mut keys = Keys::default();
        let mut values = Settings::default();
        let replace = match body.get("mergeMode") {
            None => false,
            Some(mode) if mode == "merge" => false,
            Some(mode) if mode == "replace" && profile.is_none() => true,
            _ => return Err(BAD),
        };
        if let Some(profile) = profile {
            let source = body.get_mut("profile").and_then(Value::as_object_mut).ok_or(BAD)?;
            keys.extract(profile.name(), source).ok_or(BAD)?;
            *profile.slot(&mut values) = fields::project(source)?;
        } else {
            let settings = body.get_mut("settings").and_then(Value::as_object_mut).ok_or(BAD)?;
            if settings.get("schemaVersion").is_some_and(|v| v.as_u64() != Some(2)) {
                return Err(BAD);
            }
            for (name, device) in Device::ALL {
                if let Some(value) = settings.get_mut(name) {
                    let source = value.as_object_mut().ok_or(BAD)?;
                    let nonempty = !source.is_empty();
                    keys.extract(name, source).ok_or(BAD)?;
                    let layer = fields::project(source)?;
                    // GET includes an empty global object for a device-only save.
                    if replace && nonempty && layer.is_empty() {
                        return Err(BAD);
                    }
                    *device.slot(&mut values) = layer;
                }
            }
        }
        if values == Settings::default() && keys.is_empty() {
            return Err(BAD);
        }
        Ok(Self { values, keys, replace })
    }
}

fn apply(mut saved: Settings, mut values: Settings) -> Result<Settings, StatusCode> {
    let mut selections = Vec::new();
    for (_, device) in Device::ALL {
        let incoming = std::mem::take(device.slot(&mut values));
        if incoming.contains_key("mediaBarExternalLists") {
            selections.push(device);
        }
        if incoming.is_empty() {
            continue;
        }
        let layer = device.slot(&mut saved);
        merge(layer, incoming);
        if serde_json::to_vec(layer).map_err(|_| INTERNAL)?.len() > 48 * 1024 {
            return Err(BAD);
        }
    }
    layout::saved_references(&mut saved, &selections)?;
    Ok(saved)
}

enum Operation {
    Save(Patch, Resets),
    Clear(Device),
    Reset,
}

async fn edit(jf: &Jellyfin, mut caller: Caller, presented: &str, operation: Operation) -> Result<Change, StatusCode> {
    let edit = jf.inner.accounts.edit_moonbase_settings(&caller.token, presented).await.map_err(failure)?;
    let (after, keys) = match operation {
        Operation::Save(mut patch, resets) => {
            caller.token = edit.viewer().clone();
            references::filter(jf, &mut caller, &mut patch.values, true).await?;
            let saved = if patch.replace { Settings::default() } else { edit.settings().clone() };
            (apply(saved, patch.values)?, KeyChange::Save(patch.keys, resets))
        }
        Operation::Clear(device) => {
            let mut saved = edit.settings().clone();
            device.slot(&mut saved).clear();
            (saved, KeyChange::Clear(device.name()))
        }
        Operation::Reset => (Settings::default(), KeyChange::Reset),
    };
    let result = edit.commit(after, keys).await.map_err(failure)?;
    if matches!(result, Change::ResetDuringUpload) {
        return Err(StatusCode::CONFLICT);
    }
    if !matches!(result, Change::Unchanged) {
        jf.inner.moonbase.subscriptions.changed(caller.token.profile);
    }
    Ok(result)
}

pub(super) async fn save(
    State(jf): State<Jellyfin>,
    Upload(caller, resets): Upload,
    Presented(presented): Presented,
    patch: Patch,
) -> Answer {
    let profile = caller.token.profile;
    let change = edit(&jf, caller, &presented, Operation::Save(patch, resets)).await?;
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
