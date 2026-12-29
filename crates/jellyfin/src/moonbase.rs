//! The Moonfin extension is separate from standard Jellyfin. Keep every
//! capability decision here. See docs/moonbase.md for client behavior.

mod ratings_order;
mod settings;
mod similar_progress;
mod stream;
mod tmdb;

use accounts::moonbase::{Layer, Settings};
use axum::extract::{FromRequestParts, State};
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
    tmdb: std::sync::OnceLock<tmdb::Source>,
    subscriptions: stream::Subscriptions,
}

pub(super) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/moonfin/customrows/items", get(tmdb::custom_rows))
        .route("/moonfin/tmdb/nextepisode", get(tmdb::next_episode))
        .route("/moonfin/tmdb/episoderating", get(tmdb::episode_rating))
        .route("/moonfin/tmdb/seasonratings", get(tmdb::season_ratings))
        .route("/moonfin/tmdb/details", get(tmdb::details))
        .route("/moonfin/tmdb/thumb", get(tmdb::thumb))
        .route("/moonfin/tmdb/personlinks", get(tmdb::person_links))
        .route("/moonfin/tmdb/reviews", get(tmdb::reviews))
        .route("/moonfin/tmdb/productioncompanies", get(tmdb::production_companies))
        .route("/moonfin/tmdb/studiologos", get(tmdb::studio_logos))
        .route("/moonfin/tmdb/studioimage/{id}", get(tmdb::studio_image))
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
}

impl Default for Policy {
    fn default() -> Self {
        Self { sync: true, defaults: Settings::default() }
    }
}

impl Policy {
    fn require_sync(&self) -> Result<(), StatusCode> {
        self.sync.then_some(()).ok_or(StatusCode::SERVICE_UNAVAILABLE)
    }

    fn capabilities(&self, device: &str) -> Result<Value, StatusCode> {
        let defaults = settings::resolve(self.defaults.clone(), device)?;
        let mut result = json!({
            "installed": true, "version": env!("CARGO_PKG_VERSION"), "settingsSyncEnabled": self.sync,
            "pushSupported": false, "notificationCenter": false, "avatarsSupported": false,
            "messagesSupported": false, "recommendationsSupported": true, "seerrEnabled": false,
            "mdblistAvailable": false, "tmdbAvailable": false, "tmdbThumbsSupported": false,
            "tmdbPersonLinksSupported": false, "tmdbReviewsSupported": false, "tmdbDetailsSupported": false,
            "discoverChartsSupported": false, "smartSearchEnabled": false, "calendarAvailable": false,
            "calendarReminders": false, "arrQueueAvailable": false, "clientLogSupported": false,
            "incompleteRecordingsSupported": false, "extendedCompleteShowingsSupported": false,
            "recordingOwnersSupported": false, "pinSupported": false, "socketRelay": false,
        });
        if !defaults.is_empty() {
            result["defaultSettings"] = json!(defaults);
        }
        Ok(result)
    }
}

async fn ping(State(jf): State<Jellyfin>, caller: Caller, query: Q) -> Result<Json<Value>, StatusCode> {
    let mut result = jf.inner.moonbase.policy.capabilities(query.get("profile").unwrap_or("global"))?;
    tmdb::advertise(&jf, &caller, &mut result).await;
    Ok(Json(result))
}

async fn defaults(State(jf): State<Jellyfin>, _: Caller) -> Json<Layer> {
    Json(jf.inner.moonbase.policy.defaults.global.clone())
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
    fn discovery_advertises_only_supported_features() {
        let mut policy = Policy::default();
        assert!(policy.require_sync().is_ok());
        let fresh = policy.capabilities("desktop").unwrap();
        assert!(fresh.get("defaultSettings").is_none());
        assert_eq!(fresh["installed"], true);
        assert_eq!(fresh["recommendationsSupported"], true);
        assert_eq!(fresh["settingsSyncEnabled"], true);
        for (key, value) in fresh.as_object().unwrap() {
            if !matches!(key.as_str(), "installed" | "version" | "settingsSyncEnabled" | "recommendationsSupported") {
                assert_eq!(value, false, "{key}");
            }
        }

        policy.sync = false;
        policy.defaults.global.insert("use24HourClock".into(), json!(true));
        policy.defaults.desktop.insert("autoplayNextEpisode".into(), json!(false));
        assert_eq!(policy.require_sync(), Err(StatusCode::SERVICE_UNAVAILABLE));
        let disabled = policy.capabilities("desktop").unwrap();
        assert_eq!(disabled["settingsSyncEnabled"], false);
        assert_eq!(disabled["defaultSettings"], json!({"use24HourClock":true,"autoplayNextEpisode":false}));
        assert_eq!(policy.capabilities("tv").unwrap()["defaultSettings"], json!({"use24HourClock":true}));
    }

    #[tokio::test]
    async fn disabled_sync_is_advertised_and_enforced() {
        use axum::body::Body;
        use axum::http::Request;
        use http_body_util::BodyExt;
        use tower::ServiceExt;

        let (_dir, _db, mut jf, _, credential) = crate::tests::signed_in().await;
        let policy = &mut std::sync::Arc::get_mut(&mut jf.inner).unwrap().moonbase.policy;
        policy.sync = false;
        policy.defaults.desktop.insert("use24HourClock".into(), json!(true));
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
