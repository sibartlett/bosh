//! The Moonfin extension is separate from standard Jellyfin. Keep every
//! capability decision here. See docs/moonbase.md before enabling discovery.

mod ratings_order;
mod settings;
mod similar_progress;
mod stream;

use accounts::moonbase::{Settings, Switches};
use axum::extract::{FromRequestParts, Request, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::client::Q;
use crate::erased::{erased, get, post};
use crate::{Caller, Jellyfin, Presented};

#[derive(Default)]
pub(super) struct Moonbase {
    policy: Policy,
    subscriptions: stream::Subscriptions,
}

pub(super) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/moonfin/userratings/mine", get(ratings_order::mine))
        .route("/moonfin/collections/{id}/order", get(ratings_order::read).post(erased(ratings_order::save)))
        .route("/moonfin/ping", get(ping))
        .route("/moonfin/defaults", get(defaults))
        .route("/moonfin/items/{id}/similar", get(similar_progress::similar))
        .route("/moonfin/transcodes/mine", get(similar_progress::mine))
        .route("/moonfin/settings", get(settings::read).post(erased(settings::save)).delete(erased(settings::reset)))
        .route("/moonfin/settings/resolved/{profile}", get(settings::resolved))
        .route("/moonfin/settings/profile/{profile}", post(settings::save).delete(erased(settings::clear)))
        .route("/moonfin/settings/stream", get(stream::open))
}

struct Policy {
    sync: bool,
    defaults: Settings,
    #[cfg(test)]
    compatible: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            sync: true,
            defaults: Settings::default(),
            #[cfg(test)]
            compatible: false,
        }
    }
}

impl Policy {
    // No released client is known to keep keys local and gate all unsupported
    // controls. Only an isolated test server can answer positively.
    fn compatible_client(&self) -> bool {
        #[cfg(test)]
        if self.compatible {
            return true;
        }
        false
    }

    fn require_sync(&self) -> Result<(), StatusCode> {
        self.sync.then_some(()).ok_or(StatusCode::SERVICE_UNAVAILABLE)
    }

    fn capabilities(&self, device: &str) -> Result<Value, StatusCode> {
        let mut result = json!({
            "installed": true, "version": env!("CARGO_PKG_VERSION"), "settingsSyncEnabled": self.sync,
            "pushSupported": false, "notificationCenter": false, "avatarsSupported": false,
            "messagesSupported": false, "recommendationsSupported": false, "seerrEnabled": false,
            "mdblistAvailable": false, "tmdbAvailable": false, "tmdbThumbsSupported": false,
            "tmdbPersonLinksSupported": false, "tmdbReviewsSupported": false, "tmdbDetailsSupported": false,
            "discoverChartsSupported": false, "smartSearchEnabled": false, "calendarAvailable": false,
            "calendarReminders": false, "arrQueueAvailable": false, "clientLogSupported": false,
            "incompleteRecordingsSupported": false, "extendedCompleteShowingsSupported": false,
            "recordingOwnersSupported": false, "pinSupported": false, "socketRelay": false,
        });
        let defaults = settings::resolve(self.defaults, device)?;
        if defaults != Switches::default() {
            result["defaultSettings"] = json!(defaults);
        }
        Ok(result)
    }
}

async fn ping(State(jf): State<Jellyfin>, request: Request) -> Result<Json<Value>, StatusCode> {
    let policy = &jf.inner.moonbase.policy;
    if !policy.compatible_client() {
        return Err(StatusCode::NOT_FOUND);
    }
    let (mut parts, _) = request.into_parts();
    Caller::from_request_parts(&mut parts, &jf).await.map_err(|_| StatusCode::UNAUTHORIZED)?;
    let query = Q::from_request_parts(&mut parts, &jf).await.map_err(|_| StatusCode::BAD_REQUEST)?;
    policy.capabilities(query.get("profile").unwrap_or("global")).map(Json)
}

async fn defaults(State(jf): State<Jellyfin>, _: Caller) -> Json<Switches> {
    Json(jf.inner.moonbase.policy.defaults.global)
}

/// Check every personal request before reading a body. Even administrators
/// cannot select a different profile through the query.
struct SignedIn(Caller);

struct Session {
    token: accounts::TokenViewer,
    presented: String,
}

impl FromRequestParts<Jellyfin> for SignedIn {
    type Rejection = axum::response::Response;

    async fn from_request_parts(parts: &mut Parts, jf: &Jellyfin) -> Result<Self, Self::Rejection> {
        use axum::response::IntoResponse;
        let caller = Caller::from_request_parts(parts, jf).await.map_err(IntoResponse::into_response)?;
        jf.inner.moonbase.policy.require_sync().map_err(IntoResponse::into_response)?;
        let q = Q::from_request_parts(parts, jf).await.map_err(IntoResponse::into_response)?;
        for user in q.list("userId") {
            crate::items::check_user(&caller, &user).map_err(IntoResponse::into_response)?;
        }
        Ok(Self(caller))
    }
}

impl FromRequestParts<Jellyfin> for Session {
    type Rejection = axum::response::Response;

    async fn from_request_parts(parts: &mut Parts, jf: &Jellyfin) -> Result<Self, Self::Rejection> {
        use axum::response::IntoResponse;
        let SignedIn(caller) = SignedIn::from_request_parts(parts, jf).await?;
        let Presented(presented) =
            Presented::from_request_parts(parts, jf).await.map_err(IntoResponse::into_response)?;
        Ok(Self { token: caller.token, presented })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_is_closed_even_when_direct_sync_works() {
        let mut policy = Policy::default();
        assert!(!policy.compatible_client());
        assert!(policy.require_sync().is_ok());
        let fresh = policy.capabilities("desktop").unwrap();
        assert!(fresh.get("defaultSettings").is_none());
        assert_eq!(fresh["pushSupported"], false);
        assert_eq!(fresh["settingsSyncEnabled"], true);
        for (key, value) in fresh.as_object().unwrap() {
            if !matches!(key.as_str(), "installed" | "version" | "settingsSyncEnabled") {
                assert_eq!(value, false, "{key}");
            }
        }

        policy.sync = false;
        policy.defaults.global.clock = Some(true);
        policy.defaults.desktop.autoplay = Some(false);
        assert_eq!(policy.require_sync(), Err(StatusCode::SERVICE_UNAVAILABLE));
        let disabled = policy.capabilities("desktop").unwrap();
        assert_eq!(disabled["settingsSyncEnabled"], false);
        assert_eq!(disabled["defaultSettings"], json!({"use24HourClock":true,"autoplayNextEpisode":false}));
        assert_eq!(policy.capabilities("tv").unwrap()["defaultSettings"], json!({"use24HourClock":true}));
    }

    #[tokio::test]
    async fn only_the_isolated_fixture_can_advertise_and_disable_sync() {
        use axum::body::Body;
        use axum::http::Request;
        use http_body_util::BodyExt;
        use tower::ServiceExt;

        let (_dir, _db, mut jf, _, credential) = crate::tests::signed_in().await;
        let policy = &mut std::sync::Arc::get_mut(&mut jf.inner).unwrap().moonbase.policy;
        policy.compatible = true;
        policy.sync = false;
        policy.defaults.desktop.clock = Some(true);
        let router = jf.router();
        let ping = "/Moonfin/Ping?profile=desktop";
        let anonymous = Request::get(ping).body(Body::empty()).unwrap();
        assert_eq!(router.clone().oneshot(anonymous).await.unwrap().status(), 401);
        let send = |method, path| {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header("x-emby-token", credential.expose())
                .body(Body::empty())
                .unwrap();
            router.clone().oneshot(request)
        };
        let answer = send("GET", ping).await.unwrap();
        assert_eq!(answer.status(), 200);
        let data: Value = serde_json::from_slice(&answer.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(data["defaultSettings"], json!({"use24HourClock":true}));
        assert_eq!(data["settingsSyncEnabled"], false);
        assert_eq!(data["pushSupported"], false);
        assert_eq!(send("GET", "/Moonfin/Defaults").await.unwrap().status(), 200);
        for (method, path) in [
            ("GET", "/Moonfin/Settings"),
            ("HEAD", "/Moonfin/Settings"),
            ("POST", "/Moonfin/Settings"),
            ("DELETE", "/Moonfin/Settings"),
            ("GET", "/Moonfin/Settings/Resolved/desktop"),
            ("POST", "/Moonfin/Settings/Profile/tv"),
            ("DELETE", "/Moonfin/Settings/Profile/tv"),
            ("GET", "/Moonfin/Settings/Stream"),
        ] {
            assert_eq!(send(method, path).await.unwrap().status(), 503);
        }
    }
}
