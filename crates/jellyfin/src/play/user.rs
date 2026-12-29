//! PlaybackInfo checks the requested profile before starting a movie or tuning a channel.

use axum::http::Method;
use serde::de::{Error, MapAccess, Visitor};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::client::{Body, Q};
use crate::{Caller, Jellyfin, JfError, JfResult};

/// Jellyfin accepts compact and dashed GUIDs and the latter in braces or parentheses.
fn guid(text: &str) -> Option<Uuid> {
    let text = text.trim();
    let id = match text.len() {
        38 if text.starts_with('(') => text.strip_prefix('(')?.strip_suffix(')')?,
        32 | 36 | 38 => text,
        _ => return None,
    };
    Uuid::try_parse(id).ok()
}

#[derive(Default)]
struct Posted {
    user: Option<Uuid>,
    options: Map<String, Value>,
}

impl<'de> serde::Deserialize<'de> for Posted {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(Fields)
    }
}

struct Fields;

impl<'de> Visitor<'de> for Fields {
    type Value = Posted;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("playbackInfoDto")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Posted, M::Error> {
        let mut posted = Posted::default();
        // Bind every occurrence in wire order. A later value can replace a
        // valid ID, but can't hide an earlier malformed one.
        while let Some(key) = map.next_key::<String>()? {
            if key.eq_ignore_ascii_case("UserId") {
                posted.user = map
                    .next_value::<Option<String>>()?
                    .map(|s| guid(&s).ok_or_else(|| M::Error::custom("UserId")))
                    .transpose()?;
            } else {
                posted.options.insert(key, map.next_value()?);
            }
        }
        Ok(posted)
    }
}

pub(super) async fn bind(
    jellyfin: &Jellyfin,
    caller: &mut Caller,
    method: Method,
    q: &Q,
    bytes: &[u8],
) -> JfResult<Body> {
    let posted = if method == Method::POST && !bytes.is_empty() {
        serde_json::from_slice::<Option<Posted>>(bytes)
            .map_err(|_| JfError::Validation(&["playbackInfoDto"]))?
            .unwrap_or_default()
    } else {
        Posted::default()
    };
    let query = q
        .first("userId")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| guid(s).ok_or(JfError::BadRequest("jellyfin.invalidUserId")))
        .transpose()?;
    if let Some(id) = query.or(posted.user).filter(|id| !id.is_nil() && *id != caller.token.profile) {
        if !caller.token.role.is_admin() {
            return Err(JfError::Forbidden);
        }
        let target = jellyfin.inner.accounts.household_profile(id).await?.ok_or(JfError::NotFound)?;
        let limits = jellyfin.effective(id, target.role.is_admin()).await?;
        // Administrators see every library and group. Narrow that view for
        // this decision only. The token still owns the stream and reports.
        caller.limits.access = limits.access;
        caller.limits.live = limits.live;
        caller.limits.playing.conversion &= limits.playing.conversion;
    }
    Ok(Body(Value::Object(posted.options)))
}
