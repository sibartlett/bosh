use accounts::moonbase::{Change, Settings, Switches};
use axum::Json;
use axum::extract::{FromRequest, FromRequestParts, Request, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use bytes::Bytes;
use serde_json::{Value, json};

use super::Session;
use crate::{AsAsked, Jellyfin};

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

    fn slot(self, values: &mut Settings) -> &mut Switches {
        match self {
            Self::Global => &mut values.global,
            Self::Desktop => &mut values.desktop,
            Self::Mobile => &mut values.mobile,
            Self::Tv => &mut values.tv,
        }
    }

    fn resolve(self, mut values: Settings) -> Switches {
        inherit(*self.slot(&mut values), values.global)
    }
}

impl FromRequestParts<Jellyfin> for Device {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _: &Jellyfin) -> Result<Self, StatusCode> {
        Self::from_path(&parts.extensions)?.ok_or(BAD)
    }
}

fn inherit(first: Switches, fallback: Switches) -> Switches {
    Switches { clock: first.clock.or(fallback.clock), autoplay: first.autoplay.or(fallback.autoplay) }
}

pub(super) fn resolve(values: Settings, device: &str) -> Result<Switches, StatusCode> {
    Ok(Device::parse(device)?.resolve(values))
}

pub(super) async fn resolved(
    State(jf): State<Jellyfin>,
    session: Session,
    device: Device,
) -> Result<Json<Switches>, StatusCode> {
    let saved =
        jf.inner.accounts.moonbase_settings(&session.token).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let values = saved.map(|s| s.settings).unwrap_or_default();
    let resolved = inherit(device.resolve(values), device.resolve(jf.inner.moonbase.policy.defaults));
    if resolved == Switches::default() {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(Json(resolved))
}

pub(super) async fn read(State(jf): State<Jellyfin>, session: Session) -> Answer {
    let mut saved = jf
        .inner
        .accounts
        .moonbase_settings(&session.token)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let mut body = json!({
        "schemaVersion": 2, "lastUpdated": saved.updated, "lastUpdatedBy": "unknown",
        "syncEnabled": true,
    });
    for (name, device) in Device::ALL {
        let values = *device.slot(&mut saved.settings);
        if device == Device::Global || values != Switches::default() {
            body[name] = json!(values);
        }
    }
    Ok(Json(body))
}

// Use the router's body limit, but never return or log a parser error.
// Only projected switches leave this extractor.
pub(super) struct Patch {
    values: Settings,
    replace: bool,
}

fn switches(value: &Value) -> Result<Switches, StatusCode> {
    let object = value.as_object().ok_or(BAD)?;
    let flag = |name: &str| object.get(name).map(|v| v.as_bool().ok_or(BAD)).transpose();
    Ok(Switches { clock: flag("use24HourClock")?, autoplay: flag("autoplayNextEpisode")? })
}

impl FromRequest<Jellyfin> for Patch {
    type Rejection = StatusCode;

    async fn from_request(request: Request, jf: &Jellyfin) -> Result<Self, StatusCode> {
        if !crate::users::is_json(request.headers()) {
            return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
        }
        let profile = Device::from_path(request.extensions())?;
        let bytes = Bytes::from_request(request, jf).await.map_err(|err| err.status())?;
        let body: Value = serde_json::from_slice(&bytes).map_err(|_| BAD)?;
        let mut values = Settings::default();
        let replace = if let Some(profile) = profile {
            *profile.slot(&mut values) = switches(&body["profile"])?;
            false
        } else {
            let settings = body["settings"].as_object().ok_or(BAD)?;
            if settings.get("schemaVersion").is_some_and(|v| v.as_u64() != Some(2)) {
                return Err(BAD);
            }
            for (name, device) in Device::ALL {
                if let Some(value) = settings.get(name) {
                    *device.slot(&mut values) = switches(value)?;
                }
            }
            match body.get("mergeMode") {
                None => false,
                Some(mode) if mode == "merge" => false,
                Some(mode) if mode == "replace" => true,
                _ => return Err(BAD),
            }
        };
        // A client sending only unsupported fields cannot erase good data.
        if values == Settings::default() {
            return Err(BAD);
        }
        Ok(Self { values, replace })
    }
}

async fn edit(jf: Jellyfin, session: Session, change: impl FnOnce(&mut Settings)) -> Result<Change, StatusCode> {
    let result =
        jf.inner.accounts.edit_moonbase_settings(&session.token, &session.presented, change).await.map_err(|err| {
            match err {
                accounts::AccountsError::NotFound => StatusCode::UNAUTHORIZED,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            }
        })?;
    if !matches!(result, Change::Unchanged) {
        jf.inner.moonbase.subscriptions.changed(session.token.profile);
    }
    Ok(result)
}

pub(super) async fn save(State(jf): State<Jellyfin>, session: Session, mut patch: Patch) -> Answer {
    let profile = session.token.profile;
    let change = edit(jf, session, |values| {
        if patch.replace {
            *values = patch.values;
        } else {
            for (_, device) in Device::ALL {
                let slot = device.slot(values);
                *slot = inherit(*device.slot(&mut patch.values), *slot);
            }
        }
    })
    .await?;
    Ok(Json(json!({"Success": true, "Created": matches!(change, Change::Created), "UserId": profile.to_string()})))
}

pub(super) async fn reset(State(jf): State<Jellyfin>, session: Session) -> Answer {
    edit(jf, session, |values| *values = Settings::default()).await?;
    Ok(Json(json!({"Success": true, "Message": ""})))
}

pub(super) async fn clear(State(jf): State<Jellyfin>, session: Session, device: Device) -> Answer {
    if device == Device::Global {
        return Err(BAD);
    }
    edit(jf, session, |values| *device.slot(values) = Switches::default()).await?;
    Ok(Json(json!({"Success": true, "Message": ""})))
}
