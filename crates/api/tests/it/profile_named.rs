//! A request that names the profile it's for
//! (api.md#the-profile-a-request-is-for): held to it, and refused with
//! `profile_switched` once its session is on another, before anything is
//! read or written.

#![allow(clippy::unwrap_used)]

use std::convert::Infallible;

use api::Api;
use axum::body::Body;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::logs::{PASSWORD, Server, server};
use crate::sso::{json as body_of, web_request};

/// Sam's session, and the account's two profiles.
struct Household {
    server: Server,
    cookie: String,
    sam: String,
    kid: String,
}

/// Asks for `uri`, naming `profile` by the header when there's one.
async fn ask(api: &Api, method: Method, uri: &str, cookie: &str, profile: Option<&str>, body: Body) -> Response {
    let mut request = web_request(method, uri, &[cookie], Some(Value::Null)).map(|_| body);
    if let Some(profile) = profile {
        request.headers_mut().insert("x-bosh-profile", profile.parse().unwrap());
    }
    api.router().oneshot(request).await.unwrap()
}

/// An answer's status, and its body without the request's own id.
async fn told(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    let mut body = body_of(response).await;
    if let Some(body) = body.as_object_mut() {
        body.remove("request_id");
    }
    (status, body)
}

impl Household {
    async fn new() -> Self {
        let server = server().await;
        let cookie = server.owner().await;
        let mut house = Self { server, cookie, sam: String::new(), kid: String::new() };
        house.sam = house.get("/api/v1/me", None).await.1["profile"]["id"].as_str().unwrap().to_owned();
        let (status, kid) = house.send(Method::POST, "/api/v1/account/profiles", None, json!({ "name": "Kid" })).await;
        assert_eq!(status, StatusCode::CREATED, "{kid}");
        house.kid = kid["id"].as_str().unwrap().to_owned();
        house
    }

    async fn get(&self, uri: &str, profile: Option<&str>) -> (StatusCode, Value) {
        told(ask(&self.server.api, Method::GET, uri, &self.cookie, profile, Body::empty()).await).await
    }

    async fn send(&self, method: Method, uri: &str, profile: Option<&str>, body: Value) -> (StatusCode, Value) {
        told(ask(&self.server.api, method, uri, &self.cookie, profile, Body::from(body.to_string())).await).await
    }

    /// Opens a stream, as an `EventSource` does: with no header of its own.
    async fn open(&self, uri: &str) -> Response {
        ask(&self.server.api, Method::GET, uri, &self.cookie, None, Body::empty()).await
    }

    /// Another tab switches the session.
    async fn switch(&self, profile: &str) {
        let (status, body) = self.send(Method::POST, "/api/v1/auth/switch", None, json!({ "profile": profile })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    /// What a change begun as Sam is told, with the session switched to the
    /// kid as its body comes in: it's read once the request was let in, and
    /// another tab's request, in a task of its own, switches just then.
    async fn switched_meanwhile(&self, method: Method, uri: &str, change: Value) -> (StatusCode, Option<String>) {
        let (api, cookie) = (self.server.api.clone(), self.cookie.clone());
        let to = json!({ "profile": self.kid }).to_string();
        let body = Body::from_stream(futures_util::stream::once(async move {
            let switched = tokio::spawn(async move {
                ask(&api, Method::POST, "/api/v1/auth/switch", &cookie, None, Body::from(to)).await.status()
            });
            assert_eq!(switched.await.unwrap(), StatusCode::OK);
            Ok::<_, Infallible>(change.to_string())
        }));
        let (status, body) = told(ask(&self.server.api, method, uri, &self.cookie, Some(&self.sam), body).await).await;
        (status, body["code"].as_str().map(str::to_owned))
    }

    async fn make_the_kid_an_administrator(&self) {
        let role = format!("/api/v1/profiles/{}/role", self.kid);
        let (status, body) = self.send(Method::PUT, &role, None, json!({ "role": "administrator" })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    /// The session's profile confirms for administration.
    async fn confirm(&self) {
        let (status, body) =
            self.send(Method::POST, "/api/v1/auth/confirm", None, json!({ "password": PASSWORD })).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    }

    async fn playlists(&self) -> Vec<Value> {
        let (status, body) = self.get("/api/v1/playlists", None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["items"].as_array().unwrap().clone()
    }
}

fn a_playlist() -> Value {
    json!({ "title": "Rainy days", "works": [] })
}

#[tokio::test]
async fn a_request_is_held_to_the_profile_it_names() {
    let house = Household::new().await;
    let (sam, kid) = (house.sam.as_str(), house.kid.as_str());
    let refused = json!({ "code": "profile_switched", "message": "The server can't answer that now. Try again." });

    // Its own, and none: as ever.
    assert_eq!(house.get("/api/v1/playlists", Some(sam)).await.0, StatusCode::OK);
    assert_eq!(house.get("/api/v1/playlists", None).await.0, StatusCode::OK);

    // Naming a profile doesn't choose it, the account's own or one that
    // isn't there: the same answer to both.
    assert_eq!(house.get("/api/v1/playlists", Some(kid)).await, (StatusCode::CONFLICT, refused.clone()));
    let nobody = Uuid::from_u128(7).to_string();
    assert_eq!(house.get("/api/v1/playlists", Some(&nobody)).await, (StatusCode::CONFLICT, refused.clone()));

    // Switched: what's still sent as Sam does nothing, on a route open
    // before a password is changed too.
    house.switch(kid).await;
    for uri in ["/api/v1/playlists", "/api/v1/me", "/api/v1/account", "/api/v1/server/settings"] {
        assert_eq!(house.get(uri, Some(sam)).await, (StatusCode::CONFLICT, refused.clone()), "{uri}");
    }
    assert_eq!(
        house.send(Method::POST, "/api/v1/playlists", Some(sam), a_playlist()).await,
        (StatusCode::CONFLICT, refused.clone())
    );
    assert_eq!(house.playlists().await, Vec::<Value>::new(), "nothing was made for the kid");
    let (status, body) = house.send(Method::POST, "/api/v1/playlists", Some(kid), a_playlist()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    house.switch(sam).await;
    assert_eq!(house.playlists().await, Vec::<Value>::new(), "nor for Sam");

    // One that can't be read is a mistake, not a switch.
    assert_eq!(house.get("/api/v1/playlists", Some("sam")).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(house.get("/api/v1/events?for_profile=sam", None).await.0, StatusCode::BAD_REQUEST);

    // Signed out says so, not that the profile switched.
    let signed_out = |cookie: &'static str| {
        ask(&house.server.api, Method::GET, "/api/v1/playlists", cookie, Some(sam), Body::empty())
    };
    assert_eq!(signed_out("").await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(signed_out("bosh_session=0123").await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_switch_while_a_changes_body_comes_in_is_seen_too() {
    let house = Household::new().await;
    let refused = (StatusCode::CONFLICT, Some("profile_switched".to_owned()));
    assert_eq!(house.switched_meanwhile(Method::POST, "/api/v1/playlists", a_playlist()).await, refused);
    assert_eq!(house.playlists().await, Vec::<Value>::new());
    house.switch(&house.sam).await;
    assert_eq!(house.playlists().await, Vec::<Value>::new());

    // Nor by a change carried on in a task of its own, to a profile that
    // could make it too.
    house.make_the_kid_an_administrator().await;
    house.switch(&house.kid).await;
    house.confirm().await;
    house.switch(&house.sam).await;
    let off = json!({ "service": "email", "audience": "off" });
    assert_eq!(house.switched_meanwhile(Method::PUT, "/api/v1/server/notifications", off.clone()).await, refused);
    assert_eq!(house.send(Method::PUT, "/api/v1/server/notifications", None, off).await.0, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_stream_is_the_profiles_that_began_it() {
    let house = Household::new().await;
    let (sam, kid) = (house.sam.as_str(), house.kid.as_str());
    house.make_the_kid_an_administrator().await;

    let events = |profile: &str| format!("/api/v1/events?for_profile={profile}");
    let follow = |profile: &str| format!("/api/v1/server/logs/follow?log=server&for_profile={profile}");
    assert_eq!(house.open(&events(sam)).await.status(), StatusCode::OK);
    let following = house.open(&follow(sam)).await;
    assert_eq!(following.status(), StatusCode::OK);

    // Another administrator of the account, confirmed: a stream opened
    // again as Sam isn't theirs, and Sam's ends at its next check.
    house.switch(kid).await;
    assert_eq!(house.open(&events(sam)).await.status(), StatusCode::CONFLICT);
    assert_eq!(house.open(&follow(sam)).await.status(), StatusCode::CONFLICT);
    assert_eq!(house.open(&events(kid)).await.status(), StatusCode::OK);
    house.confirm().await;
    house.server.clock.advance(std::time::Duration::from_secs(30));
    let ended = tokio::time::timeout(std::time::Duration::from_secs(20), following.into_body().collect()).await;
    assert!(ended.is_ok(), "Sam's stream goes on for another profile");
}
