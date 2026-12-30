//! What a request carries, read as Jellyfin reads it: the app's
//! `Authorization` header, query parameters and JSON bodies with their
//! names in any case, lists repeated or joined by commas, numbers sent as
//! text.

use std::sync::OnceLock;

use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::HeaderMap;
use axum::http::request::Parts;
use serde_json::Value;

use crate::JfError;

/// The longest value taken from the header: apps send short names.
const HEADER_VALUE_AT_MOST: usize = 256;
/// The most query parameters a request is read with, and the longest: a
/// list of ids as long as an address can be (`Ids`; the HTTP server takes
/// addresses up to 64 KiB).
const PARAMS_AT_MOST: usize = 100;
const PARAM_AT_MOST: usize = 66_000;

/// What an app says of itself in `Authorization: MediaBrowser Client="…",
/// Device="…", DeviceId="…", Version="…", Token="…"` (also written `Emby`,
/// and sent as `X-Emby-Authorization`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Client {
    pub app: Option<String>,
    pub device: Option<String>,
    pub device_id: Option<String>,
    pub version: Option<String>,
    pub token: Option<String>,
}

impl Client {
    pub(crate) fn same_device(&self, token: &accounts::TokenViewer) -> bool {
        self.device_id.as_ref().is_none_or(|id| *id == token.device_id)
    }

    /// Reads the header's value; `None` when it isn't one of these.
    pub fn parse(value: &str) -> Option<Self> {
        let (scheme, rest) = value.trim().split_once(char::is_whitespace)?;
        if !scheme.eq_ignore_ascii_case("MediaBrowser") && !scheme.eq_ignore_ascii_case("Emby") {
            return None;
        }
        let mut client = Self::default();
        for part in split_params(rest) {
            let Some((key, value)) = part.split_once('=') else { continue };
            let value = value.trim().trim_matches('"');
            // Apps percent-encode values (names with commas and quotes),
            // some with `+` for spaces.
            let value = percent_decode(value).trim().to_owned();
            if value.is_empty() || value.chars().count() > HEADER_VALUE_AT_MOST || value.chars().any(char::is_control) {
                continue;
            }
            let slot = match key.trim().to_ascii_lowercase().as_str() {
                "client" => &mut client.app,
                "device" => &mut client.device,
                "deviceid" => &mut client.device_id,
                "version" => &mut client.version,
                "token" => &mut client.token,
                _ => continue,
            };
            *slot = Some(value);
        }
        Some(client)
    }

    /// From a request's headers: the authorization header, then the token
    /// headers apps send it in.
    pub fn of(headers: &HeaderMap) -> Self {
        let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
        let mut client = [header("authorization"), header("x-emby-authorization")]
            .into_iter()
            .flatten()
            .find_map(Self::parse)
            .unwrap_or_default();
        if client.token.is_none() {
            client.token = [header("x-emby-token"), header("x-mediabrowser-token")]
                .into_iter()
                .flatten()
                .map(str::trim)
                .find(|t| !t.is_empty())
                .map(str::to_owned);
        }
        client
    }
}

/// Whether a header, its name in lowercase, is one apps sign in and name
/// themselves with: those [`Client::of`] reads, and the others apps send
/// beside them (`X-Emby-Device-Id`).
pub(crate) fn is_app_header(name: &str) -> bool {
    matches!(name, "authorization" | "x-mediabrowser-token") || name.starts_with("x-emby-")
}

/// `a="1", b="x, y"`: the parameters, commas inside quotes kept.
fn split_params(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut start, mut quoted) = (0, false);
    for (i, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => {
                parts.push(text.get(start..i).unwrap_or_default());
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(text.get(start..).unwrap_or_default());
    parts
}

/// `%41+b` as `A b`; a `%` not followed by two hex digits is kept.
pub(crate) fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let hex = |at: usize| bytes.get(at).and_then(|c| char::from(*c).to_digit(16));
        match (b, hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push(u8::try_from(high * 16 + low).unwrap_or(b'?'));
                i += 3;
            }
            (b'+', ..) => {
                out.push(b' ');
                i += 1;
            }
            _ => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The first of `names` in a query string, matched in any case.
pub(crate) fn query_value(query: Option<&str>, names: &[&str]) -> Option<String> {
    query?.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        names.iter().any(|name| key.eq_ignore_ascii_case(name)).then(|| percent_decode(value)).filter(|v| !v.is_empty())
    })
}

/// Query parameters, their names in any case (`parentId`, `ParentId`), and
/// the seed its answer is shuffled by, once drawn
/// ([`crate::browse::seed_for`]).
#[derive(Debug, Clone, Default)]
pub(crate) struct Q(Vec<(String, String)>, OnceLock<u64>);

impl Q {
    /// A query of these pairs, as an address would give them.
    #[cfg(test)]
    pub(crate) fn from_pairs(pairs: &[(&str, &str)]) -> Self {
        Self(pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(), OnceLock::new())
    }

    /// The seed this request shuffles by: `drawn` the first time it's asked.
    pub(crate) fn seed(&self, drawn: impl FnOnce() -> u64) -> u64 {
        *self.1.get_or_init(drawn)
    }

    /// What this asks, but for `limit` from `start`, shuffled by the same
    /// seed.
    pub(crate) fn paged(&self, start: usize, limit: usize) -> Self {
        let mut paged = self.without(&["StartIndex", "Limit"]);
        paged.0.push(("StartIndex".to_owned(), start.to_string()));
        paged.0.push(("Limit".to_owned(), limit.to_string()));
        paged
    }

    /// What this asks but for the parameters of these names, shuffled by the
    /// same seed.
    pub(crate) fn without(&self, names: &[&str]) -> Self {
        let named = |name: &str| names.iter().any(|n| name.eq_ignore_ascii_case(n));
        Self(self.0.iter().filter(|(name, _)| !named(name)).cloned().collect(), self.1.clone())
    }

    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.first(name).filter(|v| !v.is_empty())
    }

    pub(crate) fn only(&self, names: &[&str]) -> bool {
        self.0.iter().all(|(k, _)| names.iter().any(|name| k.eq_ignore_ascii_case(name)))
    }

    pub(crate) fn repeated(&self, name: &str) -> bool {
        self.0.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name)).nth(1).is_some()
    }

    /// The first value, including an explicitly blank one.
    pub(crate) fn first(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// A list: values joined by commas or `|`, or the parameter repeated.
    pub(crate) fn list(&self, name: &str) -> Vec<String> {
        self.0
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .flat_map(|(_, v)| v.split([',', '|']))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// A list of names: values joined by `|` (names may hold commas, so
    /// Jellyfin joins them so), or the parameter repeated.
    pub(crate) fn names(&self, name: &str) -> Vec<String> {
        self.0
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .flat_map(|(_, v)| v.split('|'))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// What the query asks of `names` alone: a hash of those parameters,
    /// in any order of names (a name's values in theirs), in any case.
    pub(crate) fn identity(&self, names: &[&str]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut asked: Vec<(String, &str)> = self
            .0
            .iter()
            .filter(|(k, _)| names.iter().any(|n| k.eq_ignore_ascii_case(n)))
            .map(|(k, v)| (k.to_ascii_lowercase(), v.as_str()))
            .collect();
        asked.sort_by(|a, b| a.0.cmp(&b.0));
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        asked.hash(&mut hasher);
        hasher.finish()
    }

    pub(crate) fn flag(&self, name: &str) -> Option<bool> {
        self.get(name).map(str::trim).filter(|v| !v.is_empty()).map(|v| v.eq_ignore_ascii_case("true") || v == "1")
    }

    /// Latest's limit defaults to 20 when absent, but unlike a nullable
    /// limit it can't be explicitly blank.
    fn invalid_limit(&self, latest: bool) -> bool {
        self.first("limit").map(str::trim).is_some_and(
            |v| {
                if v.is_empty() { latest } else { v.parse::<i32>().is_err() }
            },
        )
    }

    /// Jellyfin accepts up to 100 MB as input. Playback caps the response separately.
    pub(crate) fn bitrate_test_size(&self) -> Result<Option<u64>, JfError> {
        let Some(value) = self.first("size") else { return Ok(None) };
        match value.trim().parse::<u64>() {
            Ok(size @ 1..=100_000_000) => Ok(Some(size)),
            _ => Err(JfError::Validation(&["size"])),
        }
    }

    pub(crate) fn check_limit(&self) -> Result<(), JfError> {
        if self.invalid_limit(false) { Err(JfError::Validation(&["limit"])) } else { Ok(()) }
    }

    pub(crate) fn check_item_filters(&self, latest: bool) -> Result<(), JfError> {
        let invalid_played = self
            .get("isPlayed")
            .map(str::trim)
            .is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case("true") && !v.eq_ignore_ascii_case("false"));
        match (self.invalid_limit(latest), invalid_played) {
            (true, true) => Err(JfError::Validation(&["limit", "isPlayed"])),
            (true, false) => Err(JfError::Validation(&["limit"])),
            (false, true) => Err(JfError::Validation(&["isPlayed"])),
            (false, false) => Ok(()),
        }
    }

    pub(crate) fn number(&self, name: &str) -> Option<i64> {
        self.get(name).and_then(|v| v.trim().parse().ok())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Q {
    type Rejection = JfError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let pairs = axum::extract::Query::<Vec<(String, String)>>::try_from_uri(&parts.uri)
            .map_err(|_| JfError::BadRequest("jellyfin.unreadableQuery"))?
            .0;
        if pairs.len() > PARAMS_AT_MOST || pairs.iter().any(|(k, v)| k.len() + v.len() > PARAM_AT_MOST) {
            return Err(JfError::BadRequest("jellyfin.tooManyParameters"));
        }
        Ok(Self(pairs, OnceLock::new()))
    }
}

/// A request's JSON body, its keys read in any case. An empty or broken
/// body is an empty object.
pub(crate) struct Body(pub(crate) Value);

impl Body {
    pub(crate) fn get(&self, name: &str) -> Option<&Value> {
        field(&self.0, name)
    }

    pub(crate) fn str(&self, name: &str) -> Option<&str> {
        self.get(name).and_then(Value::as_str)
    }

    /// A number, sent as one or as text.
    pub(crate) fn number(&self, name: &str) -> Option<i64> {
        self.get(name).and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())))
    }

    /// A boolean, sent as one or as text (`"True"`).
    pub(crate) fn flag(&self, name: &str) -> Option<bool> {
        self.get(name).and_then(|v| v.as_bool().or_else(|| v.as_str().map(|s| s.eq_ignore_ascii_case("true"))))
    }
}

/// A key of a JSON object, in any case; `null` is no value.
pub(crate) fn field<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    value.as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v).filter(|v| !v.is_null())
}

impl<S: Send + Sync> FromRequest<S> for Body {
    type Rejection = JfError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let bytes = axum::body::Bytes::from_request(request, state)
            .await
            .map_err(|_| JfError::BadRequest("jellyfin.bodyTooLarge"))?;
        Ok(Self(serde_json::from_slice(&bytes).unwrap_or_else(|_| Value::Object(serde_json::Map::new()))))
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    #[test]
    fn reads_what_apps_say_of_themselves() {
        let client = Client::parse(
            r#"MediaBrowser Client="Swiftfin%20tvOS", Device="Living room, upstairs", DeviceId="abc", Version="1.2", Token="t""#,
        )
        .unwrap();
        assert_eq!(client.app.as_deref(), Some("Swiftfin tvOS"));
        assert_eq!(client.device.as_deref(), Some("Living room, upstairs"), "commas inside quotes");
        assert_eq!(client.device_id.as_deref(), Some("abc"));
        assert_eq!(client.version.as_deref(), Some("1.2"));
        assert_eq!(client.token.as_deref(), Some("t"));

        let emby = Client::parse(r#"Emby UserId="", Client="Infuse", Device="Apple TV", DeviceId="1", Version="8""#);
        assert_eq!(emby.unwrap().app.as_deref(), Some("Infuse"));
        assert!(Client::parse("Bearer abc").is_none());
        let long = format!("MediaBrowser Client=\"{}\"", "x".repeat(HEADER_VALUE_AT_MOST + 1));
        assert_eq!(Client::parse(&long).unwrap().app, None, "too long: left out");

        let mut headers = HeaderMap::new();
        headers.insert("x-emby-token", HeaderValue::from_static("u"));
        assert_eq!(Client::of(&headers).token.as_deref(), Some("u"));
        assert_eq!(query_value(Some("a=1&ApiKey=v"), &["api_key", "apikey"]).as_deref(), Some("v"));
        assert_eq!(query_value(Some("api_key="), &["api_key"]), None);
    }

    #[test]
    fn percent_signs_decode_where_they_can() {
        assert_eq!(percent_decode("a%20b+c%zz%4"), "a b c%zz%4");
        assert_eq!(percent_decode("%C3%A9"), "é");
    }

    #[test]
    fn bodies_and_queries_are_read_in_any_case() {
        let body = Body(serde_json::json!({ "username": "sam", "PositionTicks": "42", "IsPaused": "True" }));
        assert_eq!(body.str("Username"), Some("sam"));
        assert_eq!(body.number("positionticks"), Some(42));
        assert_eq!(body.flag("isPaused"), Some(true));
        let q = Q::from_pairs(&[("ids", "a,b"), ("Ids", "c"), ("Limit", "5")]);
        assert_eq!(q.list("IDS"), ["a", "b", "c"]);
        assert_eq!(q.number("limit"), Some(5));
    }
}
