use std::time::Duration;

use accounts::{Accounts, Role, SessionViewer};
use api::UNCHECKED_AT_MOST;
use api::testing::auth::*;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::IntoResponse;
use uuid::Uuid;

#[tokio::test]
async fn a_request_is_refused_once_its_session_is_on_another_profile_but_not_what_it_did() {
    let (sam, kid) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let found = |profile, status: StatusCode| async move {
        as_asked(profile);
        status.into_response()
    };
    assert_eq!(asked_as(sam, found(sam, StatusCode::UNAUTHORIZED)).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(asked_as(sam, found(kid, StatusCode::UNAUTHORIZED)).await.status(), StatusCode::CONFLICT);
    // Done as Sam, and the session read again after, for its use of
    // administration (queue.rs): the change stands, and says so.
    assert_eq!(asked_as(sam, found(kid, StatusCode::OK)).await.status(), StatusCode::OK);
    // In a task of its own too.
    let apart =
        asked_as(sam, async move { tokio::spawn(still_as_asked(found(kid, StatusCode::FORBIDDEN))).await.unwrap() });
    assert_eq!(apart.await.status(), StatusCode::CONFLICT);
}

#[test]
fn a_request_was_asked_over_https_when_the_browser_says_its_page_is_there() {
    let says = |pairs: &[(&'static str, &'static str)]| {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(*name, HeaderValue::from_static(value));
        }
        asked_over_https(&headers)
    };
    let same = ("sec-fetch-site", "same-origin");
    assert!(says(&[("origin", "https://bosh.example"), same]));
    assert!(says(&[("host", "192.168.1.10"), ("referer", "https://bosh.example/"), same]), "whatever the host");
    assert!(!says(&[("origin", "http://localhost:2674"), same]), "this computer's needs no HTTPS");
    assert!(!says(&[same]), "no page to go by");
    assert!(!says(&[("origin", "https://auth.example"), ("sec-fetch-site", "cross-site")]));
    // A page on HTTPS that gave its own name Bosh's address.
    assert!(!says(&[("host", "other.example:2674"), ("referer", "https://other.example:2674/")]));
}

#[test]
fn the_session_token_is_found_among_cookies() {
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, HeaderValue::from_static("theme=dark; bosh_session=abc; other=1"));
    assert_eq!(session_token(&headers), Some("abc"));
    headers.insert(header::COOKIE, HeaderValue::from_static("bosh_session_old=abc"));
    assert_eq!(session_token(&headers), None);
    // The `__Host-` one wins, wherever it is: another name under the
    // domain can set the plain one, never it.
    headers.insert(header::COOKIE, HeaderValue::from_static("bosh_session=planted; __Host-bosh_session=abc"));
    assert_eq!(session_token(&headers), Some("abc"));
    headers.insert(header::COOKIE, HeaderValue::from_static("__Host-bosh_session=abc"));
    assert_eq!(session_token(&headers), Some("abc"));
}

#[test]
fn a_request_with_an_authorization_header_isnt_taken_by_its_cookie() {
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, HeaderValue::from_static("bosh_session=abc"));
    headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Basic dTpw"));
    assert_eq!(session_token(&headers), None);
    assert!(!has_bearer(&headers), "Basic isn't a bearer token");
    headers.insert(header::AUTHORIZATION, HeaderValue::from_static("bearer xyz"));
    assert!(has_bearer(&headers));
}

#[tokio::test]
async fn a_requests_session_is_read_once() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = std::sync::Arc::new(context::ManualClock::at_unix_secs(1_795_000_000));
    let context = context::Context::new(clock, std::sync::Arc::new(context::SeededRandom::new(1)));
    let accounts = Accounts::new(context, db);
    let token = "ab".repeat(32);
    let viewer = SessionViewer {
        session: Uuid::from_u128(1),
        account: Uuid::from_u128(2),
        profile: Uuid::from_u128(3),
        role: Role::Member,
        main: true,
        confirmed: false,
        confirmed_until: 0,
        password_change_needed: false,
        granted: false,
        two_step_setup_needed: false,
    };
    assert_eq!(find(&accounts, &token).await.unwrap(), None, "the database has no such session");
    // Found as the request came in: the database isn't asked again.
    let found = with_found(&token, Some(viewer), find(&accounts, &token)).await.unwrap();
    assert_eq!(found, Some(viewer));
    let other = with_found(&token, Some(viewer), find(&accounts, &"cd".repeat(32))).await.unwrap();
    assert_eq!(other, None, "another token is read for itself");
}

#[test]
fn a_sign_in_unchecked_too_long_ends() {
    let mut unchecked = Unchecked::default();
    let t = Duration::from_secs(1000);
    assert!(!unchecked.failed(t), "a hitch keeps it open");
    assert!(!unchecked.failed(t + UNCHECKED_AT_MOST - Duration::from_secs(1)));
    unchecked.checked();
    assert!(!unchecked.failed(t + UNCHECKED_AT_MOST), "counted again from a check that worked");
    assert!(unchecked.failed(t + UNCHECKED_AT_MOST * 2), "then it ends");
}

#[test]
fn the_cookie_is_secure_and_prefixed_only_from_https() {
    let mut headers = HeaderMap::new();
    let plain = session_cookie(&headers, "abc", 60);
    assert_eq!(plain, ["bosh_session=abc; Path=/; HttpOnly; SameSite=Lax; Max-Age=60"]);
    headers.insert(header::ORIGIN, HeaderValue::from_static("https://bosh.example"));
    let secure = session_cookie(&headers, "abc", 60);
    assert_eq!(
        secure,
        [
            "__Host-bosh_session=abc; Path=/; HttpOnly; SameSite=Lax; Max-Age=60; Secure",
            // The one a page on HTTPS was given before is cleared.
            "bosh_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0; Secure",
        ]
    );
}
