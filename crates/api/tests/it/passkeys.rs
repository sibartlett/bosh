//! Passkeys through the API, as the web client uses them: where they
//! belong and whether this page is there, adding one, signing in with one
//! by itself, one as the second step in the waiting sign-in's cookie,
//! confirming with one, and the rules for removing them.

#![allow(clippy::unwrap_used)]

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::soft_passkey::SoftPasskey;
use crate::sso::{ADDRESS, PASSWORD, Setup, cookies, json, send, setup};

/// The owner, signed in, with passkeys belonging at the page's address.
pub(crate) async fn owner(s: &Setup) -> String {
    let (owner, _) = s.owner_with_provider().await;
    let body = json!({ "passkeys_address": ADDRESS });
    let response = send(&s.api, Method::PATCH, "/api/v1/sign-in/settings", &[&owner], Some(body)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let settings = json(response).await;
    assert_eq!(settings["passkeys"], json!({ "address": ADDRESS, "name": "bosh.example" }));
    owner
}

/// Adds a passkey to the account `cookie` is signed in to.
pub(crate) async fn add(s: &Setup, cookie: &str, authenticator: &mut SoftPasskey, body: Value) -> Value {
    let options = send(&s.api, Method::POST, "/api/v1/account/passkeys/options", &[cookie], Some(body)).await;
    assert_eq!(options.status(), StatusCode::OK);
    let answer = authenticator.create(&json(options).await);
    let body = json!({ "credential": answer, "name": "Chrome on a Mac" });
    let added = send(&s.api, Method::POST, "/api/v1/account/passkeys", &[cookie], Some(body)).await;
    assert_eq!(added.status(), StatusCode::OK);
    json(added).await
}

/// A challenge for one of the account's own passkeys, answered.
pub(crate) async fn own_answer(s: &Setup, cookie: &str, authenticator: &mut SoftPasskey) -> Value {
    let options = send(&s.api, Method::POST, "/api/v1/account/passkeys/challenge", &[cookie], None).await;
    assert_eq!(options.status(), StatusCode::OK);
    authenticator.get(&json(options).await)
}

#[tokio::test]
async fn the_sign_in_page_learns_where_passkeys_work() {
    let s = setup().await;
    let options = json(send(&s.api, Method::GET, "/api/v1/auth/sign-in-options", &[], None).await).await;
    assert!(options.get("passkeys").is_none(), "not chosen yet");
    let challenge = send(&s.api, Method::POST, "/api/v1/auth/passkey/challenge", &[], None).await;
    assert_eq!(challenge.status(), StatusCode::CONFLICT);
    assert_eq!(json(challenge).await["details"]["reason"], "passkeys_not_set_up");
    owner(&s).await;
    let options = json(send(&s.api, Method::GET, "/api/v1/auth/sign-in-options", &[], None).await).await;
    assert_eq!(options["passkeys"], json!({ "address": ADDRESS, "name": "bosh.example", "here": true }));
}

#[tokio::test]
async fn a_passkey_signs_in_by_itself() {
    let s = setup().await;
    let owner = owner(&s).await;
    let mut phone = SoftPasskey::at(ADDRESS);
    let added = add(&s, &owner, &mut phone, json!({ "password": PASSWORD })).await;
    assert_eq!(added["passkey"]["name"], "Chrome on a Mac");
    assert!(added.get("recovery_codes").is_none());
    let listed = json(send(&s.api, Method::GET, "/api/v1/account/passkeys", &[&owner], None).await).await;
    assert_eq!(listed["at_most"], 10);
    assert_eq!(listed["passkeys"][0]["works"], true);
    let me = json(send(&s.api, Method::GET, "/api/v1/me", &[&owner], None).await).await;
    assert_eq!(me["account"]["second_step"], true, "a passkey is a second step");

    let challenge = json(send(&s.api, Method::POST, "/api/v1/auth/passkey/challenge", &[], None).await).await;
    let answer = phone.get(&challenge["options"]);
    assert_eq!(listed["passkeys"][0]["credential"], answer["id"], "which of the browser's it is");
    assert_eq!(added["passkey"]["credential"], answer["id"]);
    let body = json!({ "id": challenge["id"], "credential": answer });
    let signed_in = send(&s.api, Method::POST, "/api/v1/auth/passkey", &[], Some(body.clone())).await;
    assert_eq!(signed_in.status(), StatusCode::OK);
    let session = cookies(&signed_in).into_iter().find(|c| c.starts_with("__Host-bosh_session=")).unwrap();
    assert_eq!(json(signed_in).await["account"]["name"], "Sam");
    // Confirmed: administration opens at once.
    let settings = send(&s.api, Method::GET, "/api/v1/sign-in/settings", &[&session], None).await;
    assert_eq!(settings.status(), StatusCode::OK);
    let again = send(&s.api, Method::POST, "/api/v1/auth/passkey", &[], Some(body)).await;
    assert_eq!(again.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let again = json(again).await;
    assert_eq!((again["code"].as_str(), again["details"]["reason"].as_str()), (Some("passkey_refused"), Some("gone")));
}

#[tokio::test]
async fn a_passkey_is_the_second_step_and_confirms() {
    let s = setup().await;
    let owner = owner(&s).await;
    let mut phone = SoftPasskey::at(ADDRESS);
    add(&s, &owner, &mut phone, json!({ "password": PASSWORD })).await;
    let answer = own_answer(&s, &owner, &mut phone).await;
    let body = json!({ "password": PASSWORD, "passkey": answer });
    let on = send(&s.api, Method::POST, "/api/v1/account/two-step/passkeys", &[&owner], Some(body)).await;
    assert_eq!(on.status(), StatusCode::OK);
    assert_eq!(json(on).await["recovery_codes"].as_array().unwrap().len(), 10);

    let body = json!({ "name": "Sam", "password": PASSWORD });
    let due = send(&s.api, Method::POST, "/api/v1/auth/sign-in", &[], Some(body)).await;
    let ticket = cookies(&due).into_iter().find(|c| c.starts_with("__Host-bosh_two_step=")).unwrap();
    assert_eq!(json(due).await["details"]["ways"], json!(["passkey", "recovery"]));
    let options = send(&s.api, Method::POST, "/api/v1/auth/two-step/passkey", &[&ticket], None).await;
    assert_eq!(options.status(), StatusCode::OK);
    let answer = phone.get(&json(options).await);
    let taken =
        send(&s.api, Method::POST, "/api/v1/auth/two-step", &[&ticket], Some(json!({ "passkey": answer }))).await;
    assert_eq!(taken.status(), StatusCode::OK);
    assert!(
        cookies(&taken).iter().any(|c| c.starts_with("__Host-bosh_session=") && c.len() > "__Host-bosh_session=".len())
    );

    // Confirming with a passkey alone.
    let answer = own_answer(&s, &owner, &mut phone).await;
    let confirmed =
        send(&s.api, Method::POST, "/api/v1/auth/confirm", &[&owner], Some(json!({ "passkey": answer }))).await;
    assert_eq!(confirmed.status(), StatusCode::NO_CONTENT);

    // And after the password, the second step of a change.
    let answer = own_answer(&s, &owner, &mut phone).await;
    let body = json!({ "password": PASSWORD, "passkey": answer });
    let codes = send(&s.api, Method::POST, "/api/v1/account/two-step/recovery-codes", &[&owner], Some(body)).await;
    assert_eq!(codes.status(), StatusCode::OK);
}

#[tokio::test]
async fn the_last_second_step_stays() {
    let s = setup().await;
    let owner = owner(&s).await;
    let mut owners = SoftPasskey::at(ADDRESS);
    add(&s, &owner, &mut owners, json!({ "password": PASSWORD })).await;
    let body = json!({ "two_step_required": true });
    let required = send(&s.api, Method::PATCH, "/api/v1/sign-in/settings", &[&owner], Some(body)).await;
    assert_eq!(required.status(), StatusCode::OK);
    let required = json(required).await;
    assert_eq!(required["recovery_codes"].as_array().unwrap().len(), 10, "the owner's own, at once");

    let listed = json(send(&s.api, Method::GET, "/api/v1/account/passkeys", &[&owner], None).await).await;
    let id = listed["passkeys"][0]["id"].as_str().unwrap().to_owned();
    let path = format!("/api/v1/account/passkeys/{id}");
    let last = send(&s.api, Method::DELETE, &path, &[&owner], None).await;
    assert_eq!(last.status(), StatusCode::CONFLICT);
    assert_eq!(json(last).await["details"]["reason"], "last_second_step");
    let renamed = send(&s.api, Method::PATCH, &path, &[&owner], Some(json!({ "name": "iPhone" }))).await;
    assert_eq!(renamed.status(), StatusCode::NO_CONTENT);

    // Not required, it still stays: turning two-step off asks more.
    let body = json!({ "two_step_required": false });
    send(&s.api, Method::PATCH, "/api/v1/sign-in/settings", &[&owner], Some(body)).await;
    let still = send(&s.api, Method::DELETE, &path, &[&owner], None).await;
    assert_eq!(still.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn an_administrators_turn_off_refuses_a_body_that_isnt_one() {
    let s = setup().await;
    let owner = owner(&s).await;
    let path = format!("/api/v1/accounts/{}/two-step/off", uuid::Uuid::nil());
    let body = json!({ "remove_passkeys": "yes" });
    let refused = send(&s.api, Method::POST, &path, &[&owner], Some(body)).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // No body is no more than turning it off: here, no such account.
    let none = send(&s.api, Method::POST, &path, &[&owner], None).await;
    assert_eq!(none.status(), StatusCode::NOT_FOUND);
}
