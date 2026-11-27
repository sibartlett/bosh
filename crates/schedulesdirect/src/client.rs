//! Calls to Schedules Direct: each with the account's token, got once and
//! kept until it expires (the service gives one a day, and counts every
//! sign-in), and the service's errors read into what they mean here.

use std::collections::VecDeque;
use std::io::Read;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use context::Context;
use integrations::{Call, Method, OutsideClient, OutsideError, Reason, StatusCode};
use reqwest::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_TYPE, HeaderName, HeaderValue};
use serde::Serialize;
use serde::de::DeserializeOwned;
use url::Url;
use zeroize::Zeroizing;

use crate::wire;

/// How long one call may take: the service answers a large schedule in a
/// few seconds, and gives itself up to ten minutes.
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// A token is renewed this long before it expires, so a sync never starts
/// with one about to.
const RENEW_BEFORE_MS: i64 = 10 * 60 * 1000;
/// A token is kept at most this long, whatever the service says.
const TOKEN_AT_MOST_MS: i64 = 24 * 60 * 60 * 1000;
/// Sign-ins a day, at most: the service allows 100 and blocks an address
/// past 500. A token lasts a day, so a handful is plenty.
pub(crate) const SIGN_INS_A_DAY: usize = 12;
/// After the service refuses the account (its password, a lapsed or
/// locked account), it's asked again no sooner than this, whatever reopens
/// the connection: each sign-in counts.
pub(crate) const AFTER_REFUSAL_MS: i64 = 6 * 60 * 60 * 1000;
/// After the service says it's offline, it's asked again no sooner than
/// this, as it asks.
pub(crate) const AFTER_OFFLINE_MS: i64 = 60 * 60 * 1000;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// What went wrong with a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SdError {
    /// The account can't be used: `reason` says why
    /// (`schedulesdirect.refused`, `.lapsed`, `.locked`…).
    Account(Reason),
    /// A lineup change the service refused: `reason` says why
    /// (`schedulesdirect.lineup_changes_used`, `.lineups_full`…).
    Lineup(Reason),
    /// A request the service refused alone (a country it doesn't know, a
    /// postal code in the wrong form): `reason` says which.
    Refused(Reason),
    /// The token expired or isn't known: got again, once.
    Token,
    /// The service asked to wait, is busy or offline.
    Busy(Reason),
    /// The service couldn't be reached.
    Unavailable(String),
    /// The answer can't be read.
    Malformed(String),
}

impl SdError {
    pub(crate) fn reason(&self) -> Reason {
        match self {
            Self::Account(reason) | Self::Lineup(reason) | Self::Refused(reason) | Self::Busy(reason) => reason.clone(),
            Self::Token => Reason::new("schedulesdirect.refused"),
            Self::Unavailable(_) => Reason::new("cant_connect"),
            Self::Malformed(_) => Reason::new("schedulesdirect.unreadable"),
        }
    }
}

impl std::fmt::Display for SdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(why) => write!(f, "Schedules Direct can't be reached: {why}"),
            Self::Malformed(why) => write!(f, "Schedules Direct's answer can't be read: {why}"),
            other => write!(f, "Schedules Direct: {}", other.reason().key),
        }
    }
}

impl From<SdError> for live_api::GuideError {
    fn from(err: SdError) -> Self {
        match err {
            SdError::Account(reason) => Self::Refused(reason),
            SdError::Busy(reason) if reason.key == "schedulesdirect.service_offline" => Self::Unavailable(reason.key),
            SdError::Busy(_) => Self::RateLimited,
            SdError::Unavailable(why) => Self::Unavailable(why),
            SdError::Token => Self::Refused(Reason::new("schedulesdirect.refused")),
            SdError::Malformed(why) => Self::Malformed(why),
            SdError::Lineup(reason) | SdError::Refused(reason) => Self::Malformed(reason.key),
        }
    }
}

/// The service's error code, as what it means here
/// (API-20141201, "Error codes").
pub(crate) fn error_of(code: i64) -> SdError {
    let reason = |key: &str| Reason::new(format!("schedulesdirect.{key}"));
    match code {
        // ACCOUNT_EXPIRED, ACCOUNT_INACTIVE.
        4001 | 4008 => SdError::Account(reason("lapsed")),
        // INVALID_HASH, INVALID_USER.
        4002 | 4003 => SdError::Account(reason("refused")),
        // ACCOUNT_LOCKOUT.
        4004 => SdError::Account(reason("locked")),
        // JSON_ACCOUNT_ACCESS_DISABLED, APPLICATION_DISABLED.
        4005 | 4007 => SdError::Account(reason("disabled")),
        // TOO_MANY_LOGINS, TOO_MANY_UNIQUE_IPS, MAX_NO_TOKEN_REQUESTS.
        4009 | 4010 | 1050 => SdError::Account(reason("too_many_sign_ins")),
        // CLIENT_UPGRADE_REQUIRED.
        4011 => SdError::Account(reason("upgrade_required")),
        // TOKEN_EXPIRED, TOKEN_MISSING, TOKEN_INVALID.
        4006 | 1004 | 1010 => SdError::Token,
        // SERVICE_OFFLINE, SERVER_BUSY, READ_ONLY.
        3000 => SdError::Busy(reason("service_offline")),
        3001 | 3002 => SdError::Busy(reason("busy")),
        // MAX_LINEUP_CHANGES_REACHED.
        4100 => SdError::Lineup(reason("lineup_changes_used")),
        // MAX_LINEUPS.
        4101 => SdError::Lineup(reason("lineups_full")),
        // DUPLICATE_LINEUP.
        2100 => SdError::Lineup(reason("lineup_already_added")),
        // LINEUP_NOT_FOUND, UNKNOWN_LINEUP, INVALID_LINEUP_DELETE,
        // LINEUP_WRONG_FORMAT, INVALID_LINEUP, LINEUP_DELETED.
        2101..=2107 => SdError::Lineup(reason("no_such_lineup")),
        // NO_LINEUPS.
        4102 => SdError::Lineup(reason("no_lineups")),
        // REQUIRED_PARAMETER_MISSING:COUNTRY, INVALID_PARAMETER:COUNTRY,
        // INVALID_COUNTRY.
        2004 | 2050 | 2108 => SdError::Refused(reason("no_such_country")),
        // REQUIRED_PARAMETER_MISSING:POSTALCODE, INVALID_PARAMETER:POSTALCODE.
        2005 | 2006 => SdError::Refused(reason("postal_code_refused")),
        code => SdError::Malformed(format!("error {code}")),
    }
}

/// The milliseconds since 1970 on `context`'s clock.
pub(crate) fn now_ms(context: &Context) -> i64 {
    let since = context.clock().now().duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

/// A token, and when it's to be renewed (ms since 1970).
struct Token {
    value: HeaderValue,
    renew_at: i64,
}

/// One connection's sign-ins, and the sessions of the credentials it was
/// opened with. Kept by the integration for each connection, across its
/// opens, so reopening it (a health check retrying, the server's settings
/// changing) never signs in more than the service allows, and reopening it
/// with the same credentials keeps their token.
pub(crate) struct Account {
    /// When each sign-in of the last day was (ms since 1970).
    sign_ins: Mutex<VecDeque<i64>>,
    /// The sessions, the newest last; a few at most.
    sessions: Mutex<Vec<Arc<Session>>>,
}

/// The sessions an account keeps, beyond those in use: the credentials
/// open now, and those of changes that didn't open.
const SESSIONS_AT_MOST: usize = 4;

/// One set of credentials: the user name and the password's SHA-1, in
/// lowercase hex (the password itself is never kept), with their token
/// and what the service last said of them. A connection whose settings
/// changed to ones that don't work keeps its own.
pub(crate) struct Session {
    username: Zeroizing<String>,
    hash: Zeroizing<String>,
    token: tokio::sync::Mutex<Option<Token>>,
    /// No calls before this, and why: the service refused the account, or
    /// said it's offline.
    held: Mutex<Option<(i64, SdError)>>,
}

impl Session {
    /// Why the service won't be asked now, if it won't.
    pub(crate) fn held(&self, now: i64) -> Option<SdError> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        match &*held {
            Some((until, why)) if *until > now => Some(why.clone()),
            Some(_) => {
                *held = None;
                None
            }
            None => None,
        }
    }

    fn hold(&self, until: i64, why: SdError) {
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = Some((until, why));
    }
}

/// The password as the service takes it: its SHA-1, in lowercase hex.
pub(crate) fn password_hash(password: &str) -> Zeroizing<String> {
    use sha1::{Digest, Sha1};
    let digest = Sha1::digest(password.as_bytes());
    let mut hex = Zeroizing::new(String::with_capacity(40));
    for byte in digest {
        hex.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        hex.push(char::from(b"0123456789abcdef"[usize::from(byte & 0xf)]));
    }
    hex
}

impl Account {
    pub(crate) fn new() -> Self {
        Self { sign_ins: Mutex::new(VecDeque::new()), sessions: Mutex::new(Vec::new()) }
    }

    /// The session of these credentials: the one kept, with its token and
    /// what the service said of them, or a new one.
    pub(crate) fn session(&self, username: &str, hash: Zeroizing<String>) -> Arc<Session> {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) =
            sessions.iter().position(|s| s.username.as_str() == username && s.hash.as_str() == hash.as_str())
        {
            let session = sessions.remove(at);
            sessions.push(session.clone());
            return session;
        }
        let session = Arc::new(Session {
            username: Zeroizing::new(username.to_owned()),
            hash,
            token: tokio::sync::Mutex::new(None),
            held: Mutex::new(None),
        });
        sessions.push(session.clone());
        // The oldest a connection no longer uses go: never one open.
        while sessions.len() > SESSIONS_AT_MOST
            && let Some(at) = sessions.iter().position(|s| Arc::strong_count(s) == 1)
        {
            sessions.remove(at);
        }
        session
    }

    /// How many sign-ins the last day had.
    pub(crate) fn sign_ins(&self, now: i64) -> usize {
        let mut sign_ins = self.sign_ins.lock().unwrap_or_else(PoisonError::into_inner);
        while sign_ins.front().is_some_and(|&at| now - at >= DAY_MS) {
            sign_ins.pop_front();
        }
        sign_ins.len()
    }

    fn signed_in(&self, at: i64) {
        self.sign_ins.lock().unwrap_or_else(PoisonError::into_inner).push_back(at);
    }
}

/// Calls to the service for one connection.
pub(crate) struct Client {
    pub(crate) http: OutsideClient,
    pub(crate) api: Url,
    pub(crate) context: Context,
    pub(crate) account: Arc<Account>,
    pub(crate) session: Arc<Session>,
}

/// What a call sends.
pub(crate) enum Body<'a, T: Serialize> {
    None,
    Json(&'a T),
}

impl Client {
    fn url(&self, path: &str) -> Result<Url, SdError> {
        self.api.join(path).map_err(|_| SdError::Malformed("an address".into()))
    }

    /// The session's token: the one kept, or a new one.
    async fn token(&self, stale: Option<&HeaderValue>) -> Result<HeaderValue, SdError> {
        let mut token = self.session.token.lock().await;
        let now = now_ms(&self.context);
        if let Some(kept) = token.as_ref()
            && kept.renew_at > now
            && stale != Some(&kept.value)
        {
            return Ok(kept.value.clone());
        }
        *token = None;
        if let Some(why) = self.session.held(now) {
            return Err(why);
        }
        if self.account.sign_ins(now) >= SIGN_INS_A_DAY {
            return Err(SdError::Account(Reason::new("schedulesdirect.too_many_sign_ins")));
        }
        let body = Zeroizing::new(
            serde_json::to_vec(&wire::TokenRequest { username: &self.session.username, password: &self.session.hash })
                .map_err(|err| SdError::Malformed(err.to_string()))?,
        );
        let mut call = Call::new(Method::POST, self.url("token")?).timeout(CALL_TIMEOUT).at_most(64 * 1024);
        call.headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        call.body = Some(body.to_vec());
        // A sign-in counts once the service has it: one that never reached
        // it (the network down) doesn't.
        let answer = match self.http.send(call).await {
            Ok(answer) => answer,
            // An answer too large was sent, and counted. (A timeout may
            // never have reached the service: it isn't counted.)
            Err(err @ OutsideError::TooLarge { .. }) => {
                self.account.signed_in(now);
                return Err(outside(err));
            }
            Err(err) => return Err(outside(err)),
        };
        self.account.signed_in(now);
        let got = match read_answer::<wire::TokenAnswer>(answer.status, &answer.headers, answer.body, 64 * 1024) {
            Ok(got) if got.code.unwrap_or(0) == 0 => got,
            Ok(got) => return Err(self.hold_sign_ins(error_of(got.code.unwrap_or(-1)), now)),
            // A token refused at signing in is the account refused.
            Err(SdError::Token) => {
                return Err(self.hold_sign_ins(SdError::Account(Reason::new("schedulesdirect.refused")), now));
            }
            Err(err) => return Err(self.hold_sign_ins(err, now)),
        };
        let value = got.token.filter(|t| !t.is_empty()).ok_or(SdError::Malformed("no token".into()))?;
        let mut value = HeaderValue::from_str(&value).map_err(|_| SdError::Malformed("the token".into()))?;
        value.set_sensitive(true);
        // How long it lasts by the service's own clock, so a clock that's
        // off here doesn't keep it too long.
        let lasts = match (got.token_expires, got.server_time) {
            (Some(expires), Some(server)) => (expires - server).saturating_mul(1000),
            (Some(expires), None) => expires.saturating_mul(1000) - now,
            _ => TOKEN_AT_MOST_MS,
        };
        let renew_at = now + lasts.clamp(0, TOKEN_AT_MOST_MS) - RENEW_BEFORE_MS;
        *token = Some(Token { value: value.clone(), renew_at });
        Ok(value)
    }

    /// Holds calls back after the service refused a sign-in, for whatever
    /// reason (a lapsed account too: each sign-in counts), or said it's
    /// offline; gives `err` back.
    fn hold_sign_ins(&self, err: SdError, now: i64) -> SdError {
        match &err {
            SdError::Account(_) => {
                self.session.hold(now + AFTER_REFUSAL_MS, err.clone());
                err
            }
            _ => self.hold(err, now),
        }
    }

    /// Holds calls back after the service refused the account or said it's
    /// offline; gives `err` back.
    fn hold(&self, err: SdError, now: i64) -> SdError {
        let wait = match &err {
            // A lapsed account still signs in and reads its status.
            SdError::Account(reason) if reason.key == "schedulesdirect.lapsed" => None,
            SdError::Account(_) | SdError::Token => Some(AFTER_REFUSAL_MS),
            SdError::Busy(reason) if reason.key == "schedulesdirect.service_offline" => Some(AFTER_OFFLINE_MS),
            _ => None,
        };
        if let Some(wait) = wait {
            self.session.hold(now + wait, err.clone());
        }
        err
    }

    /// Makes a call with the token, getting a new one once if the service
    /// says it expired, and reads its answer as `T`.
    pub(crate) async fn call<T: DeserializeOwned, B: Serialize>(
        &self,
        method: Method,
        path: &str,
        body: Body<'_, B>,
        at_most: usize,
        interactive: bool,
    ) -> Result<T, SdError> {
        if let Some(why) = self.session.held(now_ms(&self.context)) {
            return Err(why);
        }
        let body = match body {
            Body::None => None,
            Body::Json(body) => Some(serde_json::to_vec(body).map_err(|err| SdError::Malformed(err.to_string()))?),
        };
        let mut stale = None;
        loop {
            let token = self.token(stale.as_ref()).await?;
            let mut call = Call::new(method.clone(), self.url(path)?).timeout(CALL_TIMEOUT).at_most(at_most);
            if interactive {
                call = call.interactive();
            }
            call.headers.insert(HeaderName::from_static("token"), token.clone());
            call.headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("gzip, deflate"));
            if body.is_some() {
                call.headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            }
            call.body.clone_from(&body);
            let answer = self.http.send(call).await.map_err(outside)?;
            // A 429 or 503 has slowed the budget down already.
            let slowed = matches!(answer.status, StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE);
            match read_answer::<T>(answer.status, &answer.headers, answer.body, at_most) {
                Err(SdError::Token) if stale.is_none() => stale = Some(token),
                Err(SdError::Token) => {
                    // A new token refused too: it goes, and nothing more is
                    // tried for this call.
                    *self.session.token.lock().await = None;
                    return Err(SdError::Token);
                }
                // A lapsed account still signs in and reads its status:
                // only what it no longer pays for is refused.
                Err(err @ SdError::Account(_)) if err.reason().key == "schedulesdirect.lapsed" => return Err(err),
                Err(err @ SdError::Account(_)) => {
                    // A locked or disabled account: the token goes, and the
                    // service isn't asked again for a while.
                    *self.session.token.lock().await = None;
                    return Err(self.hold(err, now_ms(&self.context)));
                }
                Err(err @ SdError::Busy(_)) => {
                    if !slowed {
                        self.http.budget().slow_down(None);
                    }
                    return Err(self.hold(err, now_ms(&self.context)));
                }
                other => return other,
            }
        }
    }
}

fn outside(err: OutsideError) -> SdError {
    match err {
        OutsideError::TooLarge { .. } => SdError::Malformed("the answer is too large".into()),
        err => SdError::Unavailable(err.to_string()),
    }
}

/// An answer, unpacked and read: an error object, whatever its status,
/// is the service's error.
fn read_answer<T: DeserializeOwned>(
    status: StatusCode,
    headers: &reqwest::header::HeaderMap,
    body: Vec<u8>,
    at_most: usize,
) -> Result<T, SdError> {
    let body = unpack(headers, body, at_most)?;
    // An object with a code that isn't 0 is an error, whatever the status.
    if body.first() == Some(&b'{')
        && let Ok(answer) = serde_json::from_slice::<wire::Answer>(&body)
        && let Some(code) = answer.code.filter(|&code| code != 0)
        && answer.response.is_some()
    {
        return Err(error_of(code));
    }
    match status {
        status if status.is_success() => {
            serde_json::from_slice(&body).map_err(|err| SdError::Malformed(format!("line {}", err.line())))
        }
        StatusCode::TOO_MANY_REQUESTS => Err(SdError::Busy(Reason::new("schedulesdirect.busy"))),
        StatusCode::SERVICE_UNAVAILABLE => Err(SdError::Busy(Reason::new("schedulesdirect.service_offline"))),
        // The service names a token's trouble (4006, 1004, 1010); a bare
        // 401 is one too, but a bare 403 is something in the way.
        StatusCode::UNAUTHORIZED => Err(SdError::Token),
        status if status.is_server_error() => Err(SdError::Unavailable(format!("it answered {}", status.as_u16()))),
        status => Err(SdError::Malformed(format!("it answered {}", status.as_u16()))),
    }
}

/// The answer's body as sent, unpacked from gzip or deflate, and no larger
/// than `at_most` once unpacked.
fn unpack(headers: &reqwest::header::HeaderMap, body: Vec<u8>, at_most: usize) -> Result<Vec<u8>, SdError> {
    let encoding =
        headers.get(CONTENT_ENCODING).and_then(|e| e.to_str().ok()).unwrap_or("").trim().to_ascii_lowercase();
    let limit = u64::try_from(at_most).unwrap_or(u64::MAX).saturating_add(1);
    let read = |reader: &mut dyn Read| -> Result<Vec<u8>, SdError> {
        let mut out = Vec::new();
        reader.take(limit).read_to_end(&mut out).map_err(|_| SdError::Malformed("the answer is damaged".into()))?;
        if out.len() > at_most {
            return Err(SdError::Malformed("the answer is too large".into()));
        }
        Ok(out)
    };
    match encoding.as_str() {
        "" | "identity" => Ok(body),
        "gzip" | "x-gzip" => read(&mut flate2::read::MultiGzDecoder::new(body.as_slice())),
        // "deflate" is zlib by HTTP, raw deflate by the service's docs.
        "deflate" => read(&mut flate2::read::ZlibDecoder::new(body.as_slice()))
            .or_else(|_| read(&mut flate2::read::DeflateDecoder::new(body.as_slice()))),
        _ => Err(SdError::Malformed("an encoding it can't read".into())),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn the_password_goes_as_its_sha1() {
        // SHA-1 of "password".
        assert_eq!(password_hash("password").as_str(), "5baa61e4c9b93f3f0682250b6cf8331b7ee68fd8");
    }

    #[test]
    fn answers_are_unpacked_within_their_bound() {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&[b' '; 10_000]).unwrap();
        let packed = gz.finish().unwrap();
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        assert_eq!(unpack(&headers, packed.clone(), 10_000).unwrap().len(), 10_000);
        assert!(unpack(&headers, packed, 9_999).is_err(), "too large once unpacked");

        let mut raw = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        raw.write_all(b"{}").unwrap();
        headers.insert(CONTENT_ENCODING, HeaderValue::from_static("deflate"));
        assert_eq!(unpack(&headers, raw.finish().unwrap(), 100).unwrap(), b"{}");
    }

    #[test]
    fn an_error_object_is_an_error_whatever_its_status() {
        let headers = reqwest::header::HeaderMap::new();
        let body = br#"{"response":"ACCOUNT_EXPIRED","code":4001,"message":"Expired."}"#.to_vec();
        let read = read_answer::<serde_json::Value>(StatusCode::OK, &headers, body, 1024);
        assert_eq!(read.unwrap_err(), SdError::Account(Reason::new("schedulesdirect.lapsed")));
        let ok = br#"{"code":0,"response":"OK"}"#.to_vec();
        assert!(read_answer::<serde_json::Value>(StatusCode::OK, &headers, ok, 1024).is_ok());
    }
}
