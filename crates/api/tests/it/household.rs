//! The household through the API, as the web client uses it: who may do
//! what, for the owner, an administrator, a member, an account's main
//! profile and its other profiles, another account, and no one signed in.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use accounts::Accounts;
use api::{Api, SessionAuth};
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

const PASSWORD: &str = "correct horse battery";
const OTHER: &str = "another fine password";

struct Server {
    _dir: tempfile::TempDir,
    db: db::Db,
    api: Served,
    accounts: Accounts,
    connections: integrations::Connections,
    clock: Arc<ManualClock>,
}

async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let accounts = Accounts::new(context.clone(), db.clone());
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(smtp::Smtp)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts.clone(),
        catalog::Catalog::new(context, db.clone()),
        connections.clone(),
        jobs,
        Arc::new(SessionAuth::new(accounts.clone())),
    );
    Server { _dir: dir, db, api: api.into(), accounts, connections, clock }
}

/// A request as the web client sends it: JSON, with `X-Requested-With`.
async fn send(s: &Server, method: Method, uri: &str, cookie: Option<&str>, body: Option<Value>) -> Response {
    let mut request = Request::builder().method(method).uri(uri).header("x-requested-with", "web");
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        }
        None => Body::empty(),
    };
    s.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

/// The status and body of a request.
async fn call(s: &Server, method: Method, uri: &str, cookie: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
    let response = send(s, method, uri, cookie, body).await;
    (response.status(), json(response).await)
}

fn cookie(response: &Response) -> String {
    let set = response.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap();
    set.split(';').next().unwrap().to_owned()
}

/// Sets the server up: Sam is the owner. Sam's cookie, and Sam's profile.
async fn owner(s: &Server) -> (String, String) {
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    let body = json!({ "code": code, "name": "Sam", "password": PASSWORD });
    let response = send(s, Method::POST, "/api/v1/auth/setup", None, Some(body)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = cookie(&response);
    let me = json(response).await;
    (cookie, me["profile"]["id"].as_str().unwrap().to_owned())
}

/// Someone joins by an invitation `by` makes: their cookie, and who they
/// are.
async fn join(s: &Server, by: &str, name: &str, role: &str) -> (String, Value) {
    let (status, made) =
        call(s, Method::POST, "/api/v1/invitations", Some(by), Some(json!({ "role": role, "note": name }))).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let code = made["code"].as_str().unwrap();
    let body = json!({ "code": code, "name": name, "password": PASSWORD });
    let response = send(s, Method::POST, "/api/v1/auth/invitations/accept", None, Some(body)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = cookie(&response);
    (cookie, json(response).await)
}

fn id(v: &Value) -> String {
    v["id"].as_str().unwrap().to_owned()
}

async fn sign_in(s: &Server, name: &str, password: &str) -> String {
    let body = json!({ "name": name, "password": password });
    let response = send(s, Method::POST, "/api/v1/auth/sign-in", None, Some(body)).await;
    assert_eq!(response.status(), StatusCode::OK, "{name} signs in");
    cookie(&response)
}

#[tokio::test]
async fn signed_out_nothing_opens() {
    let s = server().await;
    let (_, sam) = owner(&s).await;
    for (method, uri) in [
        (Method::GET, "/api/v1/account".to_owned()),
        (Method::GET, "/api/v1/account/profiles".to_owned()),
        (Method::GET, "/api/v1/account/sessions".to_owned()),
        (Method::GET, "/api/v1/accounts".to_owned()),
        (Method::GET, "/api/v1/invitations".to_owned()),
        (Method::GET, format!("/api/v1/profiles/{sam}")),
        (Method::GET, format!("/api/v1/profiles/{sam}/picture")),
        (Method::DELETE, format!("/api/v1/profiles/{sam}/pin")),
        (Method::POST, "/api/v1/auth/confirm".to_owned()),
        (Method::POST, "/api/v1/auth/switch".to_owned()),
    ] {
        let body = match uri.as_str() {
            "/api/v1/auth/confirm" => Some(json!({ "password": PASSWORD })),
            "/api/v1/auth/switch" => Some(json!({ "profile": sam })),
            _ => None,
        };
        let (status, body) = call(&s, method.clone(), &uri, None, body).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}: {body}");
    }
}

#[tokio::test]
async fn administration_asks_for_the_password_again_after_four_hours() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    // Signing in counts as confirming.
    assert_eq!(call(&s, Method::GET, "/api/v1/accounts", Some(&sam), None).await.0, StatusCode::OK);
    // Each use keeps it 4 hours more.
    s.clock.advance(Duration::from_secs(3 * 3600));
    assert_eq!(call(&s, Method::GET, "/api/v1/server/settings", Some(&sam), None).await.0, StatusCode::OK);
    s.clock.advance(Duration::from_secs(3 * 3600));
    assert_eq!(call(&s, Method::GET, "/api/v1/server/settings", Some(&sam), None).await.0, StatusCode::OK);

    s.clock.advance(Duration::from_secs(4 * 3600 + 1));
    let (status, body) = call(&s, Method::GET, "/api/v1/accounts", Some(&sam), None).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::FORBIDDEN, Some("confirmation_required")));
    // Settings' other routes ask too; a work's tools and the account's own
    // pages don't.
    let (status, body) = call(&s, Method::GET, "/api/v1/server/settings", Some(&sam), None).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::FORBIDDEN, Some("confirmation_required")));
    assert_eq!(call(&s, Method::GET, "/api/v1/libraries/problems", Some(&sam), None).await.0, StatusCode::OK);
    assert_eq!(call(&s, Method::GET, "/api/v1/account", Some(&sam), None).await.0, StatusCode::OK);

    let wrong = json!({ "password": "not the password" });
    let (status, body) = call(&s, Method::POST, "/api/v1/auth/confirm", Some(&sam), Some(wrong)).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("wrong_password")));
    let right = json!({ "password": PASSWORD });
    assert_eq!(call(&s, Method::POST, "/api/v1/auth/confirm", Some(&sam), Some(right)).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&s, Method::GET, "/api/v1/accounts", Some(&sam), None).await.0, StatusCode::OK);
}

#[tokio::test]
async fn what_a_page_reads_again_by_itself_doesnt_keep_administration_confirmed() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let polled = [
        "/api/v1/network/proxies",
        "/api/v1/network/address",
        "/api/v1/network/places",
        "/api/v1/connections",
        "/api/v1/moving-in/plex",
        "/api/v1/moving-in/plex/plan",
        "/api/v1/moving-in/plex/sign-in",
        "/api/v1/libraries/background",
        "/api/v1/libraries/background/previews/failed",
        "/api/v1/server/backups",
        "/api/v1/other-apps/settings",
        "/api/v1/live/guides",
        "/api/v1/jobs",
        "/api/v1/activity/sessions",
        "/api/v1/activity/sessions/count",
        "/api/v1/activity/server",
        "/api/v1/activity/dashboard",
        "/api/v1/accounts",
        "/api/v1/server/notifications",
        "/api/v1/server/logs/follow",
        "/api/v1/server/logs/levels",
    ];
    // A page left open, asking every hour, answered while it's confirmed
    // (503 for what this server doesn't have).
    for _ in 0..3 {
        s.clock.advance(Duration::from_secs(3600));
        for uri in polled {
            let (status, body) = call(&s, Method::GET, uri, Some(&sam), None).await;
            assert!(!matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN), "{uri}: {status} {body}");
        }
    }
    s.clock.advance(Duration::from_secs(3601));
    for uri in polled {
        let (status, body) = call(&s, Method::GET, uri, Some(&sam), None).await;
        assert_eq!(
            (status, body["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("confirmation_required")),
            "{uri}: {body}"
        );
    }
}

#[tokio::test]
async fn invitations_make_accounts_once() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let limits = json!({
        "libraries": null,
        "age_limit": { "kind": "rating", "country": "gb", "rating": "12A" },
        "labels_hidden": ["Scary"],
        "labels_shown": [],
        "show_mode": "as_well",
    });
    // More labels than a profile's limits keep are refused as they are.
    let many: Vec<String> = (0..=50).map(|n| format!("label {n}")).collect();
    let too_many = json!({ "labels_hidden": many });
    let body = json!({ "note": "Priya", "role": "member", "home": true, "limits": too_many, "days": 7 });
    let (status, refused) = call(&s, Method::POST, "/api/v1/invitations", Some(&sam), Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["details"]["fields"]["labels_hidden"], "A limit can hide, or show, at most 50 labels.");

    let body = json!({ "note": "Priya", "role": "member", "home": true, "limits": limits, "days": 7 });
    let (status, made) = call(&s, Method::POST, "/api/v1/invitations", Some(&sam), Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let code = made["code"].as_str().unwrap().to_owned();
    assert_eq!(code.len(), 19);
    assert_eq!(made["path"], format!("/invite/{code}"));
    assert_eq!(made["invitation"]["state"], "waiting");
    assert_eq!(made["invitation"]["limits"]["age_limit"]["country"], "GB", "tidied as it's kept");

    let (status, list) = call(&s, Method::GET, "/api/v1/invitations", Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!list.to_string().contains(&code), "the code is shown once: {list}");

    let (status, preview) = call(&s, Method::GET, &format!("/api/v1/auth/invitations/{code}"), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(preview["made_by"], "Sam");
    assert!(preview.get("note").is_none() && preview.get("limits").is_none(), "{preview}");
    // Typed in another case, without dashes.
    let typed = code.replace('-', "").to_lowercase();
    assert_eq!(call(&s, Method::GET, &format!("/api/v1/auth/invitations/{typed}"), None, None).await.0, StatusCode::OK);

    let accept = json!({ "code": code, "name": "Sam", "password": OTHER });
    let (status, body) = call(&s, Method::POST, "/api/v1/auth/invitations/accept", None, Some(accept)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "the name is taken: {body}");
    let accept = json!({ "code": code, "name": "priya", "password": OTHER, "profile_name": "Priya" });
    let response = send(&s, Method::POST, "/api/v1/auth/invitations/accept", None, Some(accept.clone())).await;
    assert_eq!(response.status(), StatusCode::OK);
    let priya = cookie(&response);
    let me = json(response).await;
    assert_eq!(me["profile"]["role"], "member");
    assert_eq!(me["profile"]["name"], "Priya");
    assert_eq!(me["profile"]["main"], true);
    let (_, account) = call(&s, Method::GET, "/api/v1/account", Some(&priya), None).await;
    assert_eq!(account["home"], true);

    let again = json!({ "code": code, "name": "priya2", "password": OTHER });
    let (status, body) = call(&s, Method::POST, "/api/v1/auth/invitations/accept", None, Some(again)).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::CONFLICT, Some("invitation_gone")));
    assert_eq!(body["details"]["gone"], "used");
    let (_, list) = call(&s, Method::GET, "/api/v1/invitations", Some(&sam), None).await;
    assert_eq!(list[0]["state"], "used");
    assert_eq!(list[0]["used_by"], "priya");
    // Withdrawing it now says so in words for the administrator, not the invitee's.
    let withdraw = format!("/api/v1/invitations/{}", id(&list[0]));
    let (status, body) = call(&s, Method::DELETE, &withdraw, Some(&sam), None).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::CONFLICT, Some("invitation_gone")));
    assert_eq!(body["details"]["gone"], "used");
    assert_eq!(
        body["message"],
        "This invitation was used before it could be withdrawn, so it has made an account. To stop that account signing in, disable it on its page."
    );

    // A member can't make, list or withdraw them.
    assert_eq!(call(&s, Method::GET, "/api/v1/invitations", Some(&priya), None).await.0, StatusCode::FORBIDDEN);
    let member = json!({ "role": "member" });
    assert_eq!(
        call(&s, Method::POST, "/api/v1/invitations", Some(&priya), Some(member)).await.0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn an_invitations_age_limit_can_be_a_birthday() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let invite = |month: u8, year: u16| {
        let limits = json!({ "age_limit": { "kind": "birthday", "month": month, "year": year } });
        json!({ "role": "member", "limits": limits, "days": 7 })
    };
    let (status, refused) = call(&s, Method::POST, "/api/v1/invitations", Some(&sam), Some(invite(1, 2030))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["details"]["fields"]["age_limit"], "A birthday needs a month and a year, not in the future.");
    let (status, made) = call(&s, Method::POST, "/api/v1/invitations", Some(&sam), Some(invite(3, 2016))).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["invitation"]["limits"]["age_limit"], json!({ "kind": "birthday", "month": 3, "year": 2016 }));
}

#[tokio::test]
async fn invitations_are_withdrawn_expire_and_resist_guessing() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let make = |days: u32| {
        call(&s, Method::POST, "/api/v1/invitations", Some(&sam), Some(json!({ "role": "member", "days": days })))
    };
    let (_, one) = make(1).await;
    let (_, two) = make(7).await;
    let (status, body) = make(31).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let withdrawn = format!("/api/v1/invitations/{}", id(&two["invitation"]));
    let (status, body) = call(&s, Method::DELETE, &withdrawn, Some(&sam), None).await;
    assert_eq!((status, body["state"].as_str()), (StatusCode::OK, Some("withdrawn")));
    let code = two["code"].as_str().unwrap();
    let (status, body) = call(&s, Method::GET, &format!("/api/v1/auth/invitations/{code}"), None, None).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::CONFLICT, Some("invitation_gone")));
    assert_eq!(body["details"]["gone"], "withdrawn", "it says how");
    assert_eq!(body["message"], "This invitation was withdrawn. Ask for another.");

    s.clock.advance(Duration::from_secs(25 * 3600));
    let code = one["code"].as_str().unwrap();
    let (status, body) = call(&s, Method::GET, &format!("/api/v1/auth/invitations/{code}"), None, None).await;
    assert_eq!((status, body["details"]["gone"].as_str()), (StatusCode::CONFLICT, Some("expired")));
    let confirm = json!({ "password": PASSWORD });
    assert_eq!(
        call(&s, Method::POST, "/api/v1/auth/confirm", Some(&sam), Some(confirm)).await.0,
        StatusCode::NO_CONTENT
    );
    let (_, list) = call(&s, Method::GET, "/api/v1/invitations", Some(&sam), None).await;
    let states: Vec<&str> = list.as_array().unwrap().iter().map(|i| i["state"].as_str().unwrap()).collect();
    assert_eq!(states, ["withdrawn", "expired"]);

    for _ in 0..5 {
        let (status, _) = call(&s, Method::GET, "/api/v1/auth/invitations/AAAA-BBBB-CCCC-DDDD", None, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    let held = send(&s, Method::GET, "/api/v1/auth/invitations/AAAA-BBBB-CCCC-DDDD", None, None).await;
    assert_eq!(held.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(held.headers().contains_key(header::RETRY_AFTER));
}

#[tokio::test]
async fn only_the_owner_makes_administrators() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (alex, alex_me) = join(&s, &sam, "alex", "administrator").await;
    assert_eq!(alex_me["profile"]["role"], "administrator");
    let (jo, jo_me) = join(&s, &sam, "jo", "member").await;
    let jo_profile = id(&jo_me["profile"]);

    // An administrator invites members, not administrators, and makes no
    // one an administrator.
    let admin = json!({ "role": "administrator" });
    let (status, body) = call(&s, Method::POST, "/api/v1/invitations", Some(&alex), Some(admin)).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("owner_only")));
    let to_admin = json!({ "role": "administrator" });
    let role = format!("/api/v1/profiles/{jo_profile}/role");
    let (status, body) = call(&s, Method::PUT, &role, Some(&alex), Some(to_admin.clone())).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("owner_only")));
    // A member isn't told more than that it's for administrators.
    let (status, body) = call(&s, Method::PUT, &role, Some(&jo), Some(to_admin.clone())).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("admins_only")));

    // The owner does; Jo's other profile can be one only while Jo is.
    let (_, kid) = call(&s, Method::POST, "/api/v1/account/profiles", Some(&jo), Some(json!({ "name": "Kid" }))).await;
    let kid_role = format!("/api/v1/profiles/{}/role", id(&kid));
    let (status, body) = call(&s, Method::PUT, &kid_role, Some(&sam), Some(to_admin.clone())).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("admin_under_member")));
    let (status, body) = call(&s, Method::PUT, &role, Some(&sam), Some(to_admin.clone())).await;
    assert_eq!((status, body["role"].as_str()), (StatusCode::OK, Some("administrator")));
    assert_eq!(call(&s, Method::PUT, &kid_role, Some(&sam), Some(to_admin)).await.0, StatusCode::OK);
    // Jo made a member again takes Kid with them.
    let member = json!({ "role": "member" });
    assert_eq!(call(&s, Method::PUT, &role, Some(&sam), Some(member)).await.0, StatusCode::OK);
    let (_, kid_now) = call(&s, Method::GET, &format!("/api/v1/profiles/{}", id(&kid)), Some(&jo), None).await;
    assert_eq!(kid_now["role"], "member");

    // Nobody changes the owner's role.
    let (_, sam_me) = call(&s, Method::GET, "/api/v1/me", Some(&sam), None).await;
    let owner_role = format!("/api/v1/profiles/{}/role", id(&sam_me["profile"]));
    let (status, body) = call(&s, Method::PUT, &owner_role, Some(&sam), Some(json!({ "role": "member" }))).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("owners_role")));
}

#[tokio::test]
async fn ownership_is_handed_over_with_the_password() {
    let s = server().await;
    let (sam, sam_profile) = owner(&s).await;
    let (alex, alex_me) = join(&s, &sam, "alex", "administrator").await;
    let (_, jo_me) = join(&s, &sam, "jo", "member").await;
    let to_alex = format!("/api/v1/profiles/{}/ownership", id(&alex_me["profile"]));
    let to_jo = format!("/api/v1/profiles/{}/ownership", id(&jo_me["profile"]));

    let (status, _) = call(&s, Method::POST, &to_alex, Some(&alex), Some(json!({ "password": PASSWORD }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "only the owner");
    let (status, body) = call(&s, Method::POST, &to_jo, Some(&sam), Some(json!({ "password": PASSWORD }))).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::CONFLICT, Some("not_an_administrator")));
    let (status, body) = call(&s, Method::POST, &to_alex, Some(&sam), Some(json!({ "password": "wrong one!" }))).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("wrong_password")));

    let (status, _) = call(&s, Method::POST, &to_alex, Some(&sam), Some(json!({ "password": PASSWORD }))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&sam), None).await;
    assert_eq!(me["profile"]["role"], "administrator");
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&alex), None).await;
    assert_eq!(me["profile"]["role"], "owner");
    assert_eq!(me["server"]["owner"], me["profile"]["name"], "the owner now");
    let (_, account) = call(&s, Method::GET, "/api/v1/account", Some(&alex), None).await;
    assert_eq!(account["home"], true, "the owner's account is always home");
    // Sam's account now holds an administrator: the new owner's to manage.
    let (_, sam_account) = call(&s, Method::GET, "/api/v1/account", Some(&sam), None).await;
    let disable = format!("/api/v1/accounts/{}", id(&sam_account));
    let (status, _) = call(&s, Method::PATCH, &disable, Some(&alex), Some(json!({ "disabled": true }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&sam), None).await.0, StatusCode::UNAUTHORIZED);
    let _ = sam_profile;
}

#[tokio::test]
async fn the_owners_account_stays_and_administrators_manage_members() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (alex, _) = join(&s, &sam, "alex", "administrator").await;
    let (jo, _) = join(&s, &sam, "jo", "member").await;
    let (_, accounts) = call(&s, Method::GET, "/api/v1/accounts", Some(&sam), None).await;
    let account_of = |name: &str| {
        let a = accounts.as_array().unwrap().iter().find(|a| a["name"] == name).unwrap();
        format!("/api/v1/accounts/{}", id(a))
    };
    let (sams, alexs, jos) = (account_of("Sam"), account_of("alex"), account_of("jo"));
    assert_eq!(accounts[0]["home"], true);
    assert_eq!(accounts[0]["profiles"][0]["role"], "owner");
    assert!(!accounts.to_string().contains("limits"), "{accounts}");

    // The owner's account is never disabled, deleted or away from home.
    for (method, body) in [
        (Method::PATCH, Some(json!({ "disabled": true }))),
        (Method::PATCH, Some(json!({ "home": false }))),
        (Method::DELETE, None),
    ] {
        let (status, body) = call(&s, method, &sams, Some(&alex), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    // An account with an administrator is the owner's to manage.
    let (status, body) = call(&s, Method::PATCH, &alexs, Some(&alex), Some(json!({ "home": true }))).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("owner_only")));
    let new = json!({ "password": "a brand new password" });
    let (status, _) = call(&s, Method::POST, &format!("{alexs}/password"), Some(&alex), Some(new)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // A member manages nothing, and another account isn't there for them.
    assert_eq!(call(&s, Method::GET, "/api/v1/accounts", Some(&jo), None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(call(&s, Method::GET, &alexs, Some(&jo), None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(&s, Method::GET, &format!("{alexs}/sessions"), Some(&jo), None).await.0, StatusCode::NOT_FOUND);

    // An administrator sets a member's password: signed out everywhere,
    // and asked to choose their own.
    let new = json!({ "password": "a brand new password" });
    assert_eq!(
        call(&s, Method::POST, &format!("{jos}/password"), Some(&alex), Some(new)).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&jo), None).await.0, StatusCode::UNAUTHORIZED);
    let jo = sign_in(&s, "jo", "a brand new password").await;
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&jo), None).await;
    assert_eq!(me["account"]["password_change_needed"], true);
    let change = json!({ "current": "a brand new password", "new": OTHER });
    assert_eq!(
        call(&s, Method::POST, "/api/v1/account/password", Some(&jo), Some(change)).await.0,
        StatusCode::NO_CONTENT
    );
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&jo), None).await;
    assert_eq!(me["account"]["password_change_needed"], false);

    // Disabling signs out at once; enabling lets them back in.
    let (status, body) = call(&s, Method::PATCH, &jos, Some(&alex), Some(json!({ "disabled": true }))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["disabled"].is_string());
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&jo), None).await.0, StatusCode::UNAUTHORIZED);
    let refused =
        send(&s, Method::POST, "/api/v1/auth/sign-in", None, Some(json!({ "name": "jo", "password": OTHER }))).await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(call(&s, Method::PATCH, &jos, Some(&alex), Some(json!({ "disabled": false }))).await.0, StatusCode::OK);
    sign_in(&s, "jo", OTHER).await;

    // Renaming to a name that's taken is refused; deleting goes for good.
    let (status, body) = call(&s, Method::PATCH, &jos, Some(&alex), Some(json!({ "name": "SAM" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(call(&s, Method::DELETE, &jos, Some(&alex), None).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&s, Method::GET, &jos, Some(&alex), None).await.0, StatusCode::NOT_FOUND);
    let gone =
        send(&s, Method::POST, "/api/v1/auth/sign-in", None, Some(json!({ "name": "jo", "password": OTHER }))).await;
    assert_eq!(gone.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_administrator_makes_an_account_directly() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let body = json!({ "name": "grandad", "password": "cedar-pebble-73-harbor", "profile_name": "Grandad" });
    let (status, account) = call(&s, Method::POST, "/api/v1/accounts", Some(&sam), Some(body.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "{account}");
    assert_eq!(account["password_change_needed"], true);
    assert_eq!(account["profiles"][0]["name"], "Grandad");
    assert_eq!(account["profiles"][0]["role"], "member");
    assert_eq!(
        call(&s, Method::POST, "/api/v1/accounts", Some(&sam), Some(body)).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let grandad = sign_in(&s, "grandad", "cedar-pebble-73-harbor").await;
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&grandad), None).await;
    assert_eq!(me["account"]["password_change_needed"], true);
}

#[tokio::test]
async fn a_main_profile_looks_after_its_accounts_profiles() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (jo, jo_me) = join(&s, &sam, "jo", "member").await;
    let (alex, _) = join(&s, &sam, "alex", "member").await;
    let jo_profile = id(&jo_me["profile"]);

    let (status, kid) =
        call(&s, Method::POST, "/api/v1/account/profiles", Some(&jo), Some(json!({ "name": "Kid" }))).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!((kid["role"].as_str(), kid["main"].as_bool()), (Some("member"), Some(false)));
    let kid_id = id(&kid);
    let kid_uri = format!("/api/v1/profiles/{kid_id}");

    // Jo names and sets Kid's PIN; another account doesn't see Kid.
    let (status, renamed) =
        call(&s, Method::PATCH, &kid_uri, Some(&jo), Some(json!({ "name": "Mila", "subtitles": "always" }))).await;
    assert_eq!(
        (status, renamed["name"].as_str(), renamed["subtitles"].as_str()),
        (StatusCode::OK, Some("Mila"), Some("always"))
    );
    assert_eq!(
        call(&s, Method::PUT, &format!("{kid_uri}/pin"), Some(&jo), Some(json!({ "pin": "1234" }))).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(call(&s, Method::GET, &kid_uri, Some(&alex), None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        call(&s, Method::PATCH, &kid_uri, Some(&alex), Some(json!({ "name": "X" }))).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(call(&s, Method::DELETE, &kid_uri, Some(&alex), None).await.0, StatusCode::NOT_FOUND);

    // Switched to Kid (no PIN from the main profile), Kid looks after
    // only itself.
    let (status, me) =
        call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(json!({ "profile": kid_id }))).await;
    assert_eq!((status, me["profile"]["name"].as_str()), (StatusCode::OK, Some("Mila")));
    let jo_uri = format!("/api/v1/profiles/{jo_profile}");
    let (status, body) = call(&s, Method::GET, &jo_uri, Some(&jo), None).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("not_yours")));
    assert_eq!(call(&s, Method::GET, "/api/v1/account", Some(&jo), None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(call(&s, Method::GET, "/api/v1/account/sessions", Some(&jo), None).await.0, StatusCode::FORBIDDEN);
    let (status, body) =
        call(&s, Method::POST, "/api/v1/account/profiles", Some(&jo), Some(json!({ "name": "Another" }))).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("main_profile_only")));
    let change = json!({ "current": PASSWORD, "new": OTHER });
    assert_eq!(
        call(&s, Method::POST, "/api/v1/account/password", Some(&jo), Some(change)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(call(&s, Method::PATCH, &kid_uri, Some(&jo), Some(json!({ "language": "fr" }))).await.0, StatusCode::OK);
    assert_eq!(
        call(&s, Method::PUT, &format!("{kid_uri}/pin"), Some(&jo), Some(json!({ "pin": "4321" }))).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(call(&s, Method::DELETE, &kid_uri, Some(&jo), None).await.0, StatusCode::FORBIDDEN, "not itself");
    // Kid sees the account's profiles to switch to, never limits.
    let (status, picks) = call(&s, Method::GET, "/api/v1/account/profiles", Some(&jo), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picks.as_array().unwrap().len(), 2);
    let text = picks.to_string();
    assert!(!text.contains("limit") && !text.contains("label") && !text.contains("birth"), "{text}");
    assert_eq!(picks[1]["current"], true);

    // Back to Jo: Jo has no PIN, so nothing's asked. With one, it is.
    let back = json!({ "profile": jo_profile });
    assert_eq!(call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(back.clone())).await.0, StatusCode::OK);
    assert_eq!(
        call(&s, Method::PUT, &format!("{jo_uri}/pin"), Some(&jo), Some(json!({ "pin": "9876" }))).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(json!({ "profile": kid_id }))).await.0,
        StatusCode::OK
    );
    let (_, picks) = call(&s, Method::GET, "/api/v1/account/profiles", Some(&jo), None).await;
    assert_eq!(picks[0]["pin_needed"], true, "{picks}");
    let (status, body) = call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(back.clone())).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::FORBIDDEN, Some("pin_needed")));
    let wrong = json!({ "profile": jo_profile, "pin": "0000" });
    let (status, body) = call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(wrong)).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("wrong_pin")));
    let right = json!({ "profile": jo_profile, "pin": "9876" });
    let (status, me) = call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(right)).await;
    assert_eq!((status, me["profile"]["main"].as_bool()), (StatusCode::OK, Some(true)));
    // Another account's profile is never switched to.
    let (_, alex_me) = call(&s, Method::GET, "/api/v1/me", Some(&alex), None).await;
    let theirs = json!({ "profile": id(&alex_me["profile"]) });
    assert_eq!(call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(theirs)).await.0, StatusCode::NOT_FOUND);

    // Jo deletes Kid; the main profile goes only with the account.
    assert_eq!(call(&s, Method::DELETE, &kid_uri, Some(&jo), None).await.0, StatusCode::NO_CONTENT);
    let (status, body) = call(&s, Method::DELETE, &jo_uri, Some(&jo), None).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("main_profile")));
}

#[tokio::test]
async fn pins_are_the_profiles_and_its_main_profiles() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (jo, _) = join(&s, &sam, "jo", "member").await;
    let (_, kid) = call(&s, Method::POST, "/api/v1/account/profiles", Some(&jo), Some(json!({ "name": "Kid" }))).await;
    let (_, teen) =
        call(&s, Method::POST, "/api/v1/account/profiles", Some(&jo), Some(json!({ "name": "Teen" }))).await;
    let pin = |p: &Value| format!("/api/v1/profiles/{}/pin", id(p));

    // An administrator removes a PIN, but never sets one.
    let (status, body) = call(&s, Method::PUT, &pin(&kid), Some(&sam), Some(json!({ "pin": "1234" }))).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("pin_not_yours")));
    let (status, _) = call(&s, Method::PUT, &pin(&kid), Some(&jo), Some(json!({ "pin": "12a4" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        call(&s, Method::PUT, &pin(&kid), Some(&jo), Some(json!({ "pin": "1234" }))).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&s, Method::PUT, &pin(&teen), Some(&jo), Some(json!({ "pin": "5678" }))).await.0,
        StatusCode::NO_CONTENT
    );

    // A sibling doesn't set or remove another's PIN.
    assert_eq!(
        call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(json!({ "profile": id(&kid) }))).await.0,
        StatusCode::OK
    );
    assert_eq!(call(&s, Method::DELETE, &pin(&teen), Some(&jo), None).await.0, StatusCode::FORBIDDEN);
    // Switching to a sibling with a PIN asks for it: 5 wrong in 15
    // minutes, then a wait.
    for _ in 0..5 {
        let wrong = json!({ "profile": id(&teen), "pin": "0000" });
        assert_eq!(
            call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(wrong)).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let right = json!({ "profile": id(&teen), "pin": "5678" });
    assert_eq!(
        call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(right.clone())).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    s.clock.advance(Duration::from_secs(15 * 60));
    assert_eq!(call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(right)).await.0, StatusCode::OK);

    let admin_removes = call(&s, Method::DELETE, &pin(&kid), Some(&sam), None).await;
    assert_eq!(admin_removes.0, StatusCode::NO_CONTENT);
    let (_, picks) = call(&s, Method::GET, "/api/v1/account/profiles", Some(&jo), None).await;
    let kid_pick = picks.as_array().unwrap().iter().find(|p| p["id"] == kid["id"]).unwrap();
    assert_eq!(kid_pick["pin_needed"], false);
}

#[tokio::test]
async fn switching_ends_confirmed_administration() {
    let s = server().await;
    let (sam, sam_profile) = owner(&s).await;
    let (_, kid) = call(&s, Method::POST, "/api/v1/account/profiles", Some(&sam), Some(json!({ "name": "Kid" }))).await;
    assert_eq!(call(&s, Method::GET, "/api/v1/accounts", Some(&sam), None).await.0, StatusCode::OK);
    assert_eq!(
        call(&s, Method::POST, "/api/v1/auth/switch", Some(&sam), Some(json!({ "profile": id(&kid) }))).await.0,
        StatusCode::OK
    );
    let (status, body) = call(&s, Method::GET, "/api/v1/accounts", Some(&sam), None).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("admins_only")));
    assert_eq!(call(&s, Method::GET, "/api/v1/server/settings", Some(&sam), None).await.0, StatusCode::FORBIDDEN);
    // An administrator's profile with no PIN opens from the account's
    // others; its administration asks for the password again.
    let back = json!({ "profile": sam_profile });
    assert_eq!(call(&s, Method::POST, "/api/v1/auth/switch", Some(&sam), Some(back)).await.0, StatusCode::OK);
    let (status, body) = call(&s, Method::GET, "/api/v1/accounts", Some(&sam), None).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::FORBIDDEN, Some("confirmation_required")));
}

#[tokio::test]
async fn sessions_are_listed_and_signed_out() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let laptop = sign_in(&s, "Sam", PASSWORD).await;
    let phone = sign_in(&s, "Sam", PASSWORD).await;
    let (status, list) = call(&s, Method::GET, "/api/v1/account/sessions", Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK);
    let list = list.as_array().unwrap().clone();
    assert_eq!(list.len(), 3);
    assert_eq!(list.iter().filter(|s| s["current"] == true).count(), 1);
    assert!(!Value::Array(list.clone()).to_string().contains(&laptop[13..]), "no token in the list");

    // Sign out one: the laptop.
    let (_, laptop_list) = call(&s, Method::GET, "/api/v1/account/sessions", Some(&laptop), None).await;
    let laptop_id = id(laptop_list.as_array().unwrap().iter().find(|s| s["current"] == true).unwrap());
    let end = format!("/api/v1/account/sessions/{laptop_id}");
    assert_eq!(call(&s, Method::DELETE, &end, Some(&sam), None).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&laptop), None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(&s, Method::DELETE, &end, Some(&sam), None).await.0, StatusCode::NOT_FOUND);

    // A password changed without signing out keeps the phone in, but its
    // administration is asked again.
    let keep = json!({ "current": PASSWORD, "new": OTHER, "sign_out_elsewhere": false });
    assert_eq!(
        call(&s, Method::POST, "/api/v1/account/password", Some(&sam), Some(keep)).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&phone), None).await.0, StatusCode::OK);
    let (status, body) = call(&s, Method::GET, "/api/v1/accounts", Some(&phone), None).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::FORBIDDEN, Some("confirmation_required")));
    assert_eq!(
        call(&s, Method::GET, "/api/v1/accounts", Some(&sam), None).await.0,
        StatusCode::OK,
        "this session stays"
    );
    // By default it signs out everywhere else.
    let wrong = json!({ "current": PASSWORD, "new": PASSWORD });
    let (status, body) = call(&s, Method::POST, "/api/v1/account/password", Some(&sam), Some(wrong)).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("wrong_password")));
    let out = json!({ "current": OTHER, "new": PASSWORD });
    assert_eq!(
        call(&s, Method::POST, "/api/v1/account/password", Some(&sam), Some(out)).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&phone), None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&sam), None).await.0, StatusCode::OK);

    // Signing out everywhere else keeps this session.
    let phone = sign_in(&s, "Sam", PASSWORD).await;
    assert_eq!(
        call(&s, Method::POST, "/api/v1/account/sign-out-everywhere", Some(&sam), None).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&phone), None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&sam), None).await.0, StatusCode::OK);
}

#[tokio::test]
async fn an_administrator_sees_and_ends_a_members_sessions() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (jo, jo_me) = join(&s, &sam, "jo", "member").await;
    let jos = format!("/api/v1/accounts/{}", id(&jo_me["account"]));
    let (status, list) = call(&s, Method::GET, &format!("{jos}/sessions"), Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["current"], false);
    assert_eq!(
        call(&s, Method::POST, &format!("{jos}/sign-out-everywhere"), Some(&sam), None).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&jo), None).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_deleted_profiles_sessions_end_with_it() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (jo, _) = join(&s, &sam, "jo", "member").await;
    let (_, kid) = call(&s, Method::POST, "/api/v1/account/profiles", Some(&jo), Some(json!({ "name": "Kid" }))).await;
    let tv = sign_in(&s, "jo", PASSWORD).await;
    assert_eq!(
        call(&s, Method::POST, "/api/v1/auth/switch", Some(&tv), Some(json!({ "profile": id(&kid) }))).await.0,
        StatusCode::OK
    );
    // An administrator deletes it: the TV isn't left on Jo's profile.
    assert_eq!(
        call(&s, Method::DELETE, &format!("/api/v1/profiles/{}", id(&kid)), Some(&sam), None).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&tv), None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&jo), None).await.0, StatusCode::OK);
}

#[tokio::test]
async fn an_administrator_reaches_the_owners_household_no_more_than_its_account() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (_, kid) = call(&s, Method::POST, "/api/v1/account/profiles", Some(&sam), Some(json!({ "name": "Kid" }))).await;
    let (alex, _) = join(&s, &sam, "alex", "administrator").await;
    let (_, sam_me) = call(&s, Method::GET, "/api/v1/me", Some(&sam), None).await;
    let kids = format!("/api/v1/profiles/{}", id(&kid));
    for (method, uri, body) in [
        (Method::DELETE, kids.clone(), None),
        (Method::PATCH, kids.clone(), Some(json!({ "name": "Renamed" }))),
        (Method::DELETE, format!("{kids}/pin"), None),
        (Method::DELETE, format!("{kids}/picture"), None),
        (Method::POST, format!("/api/v1/accounts/{}/profiles", id(&sam_me["account"])), Some(json!({ "name": "X" }))),
    ] {
        let (status, answer) = call(&s, method.clone(), &uri, Some(&alex), body).await;
        assert_eq!(
            (status, answer["details"]["reason"].as_str()),
            (StatusCode::FORBIDDEN, Some("owner_only")),
            "{method} {uri}"
        );
    }
    // Seeing it is any administrator's; a PIN is never one's to set.
    assert_eq!(call(&s, Method::GET, &kids, Some(&alex), None).await.0, StatusCode::OK);
    let (status, answer) =
        call(&s, Method::PUT, &format!("{kids}/pin"), Some(&alex), Some(json!({ "pin": "1234" }))).await;
    assert_eq!((status, answer["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("pin_not_yours")));
}

#[tokio::test]
async fn an_account_has_at_most_fifty_profiles() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    for n in 1..50 {
        let (status, _) =
            call(&s, Method::POST, "/api/v1/account/profiles", Some(&sam), Some(json!({ "name": format!("P{n}") })))
                .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let (status, body) =
        call(&s, Method::POST, "/api/v1/account/profiles", Some(&sam), Some(json!({ "name": "One more" }))).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::CONFLICT, Some("too_many_profiles")));
}

#[tokio::test]
async fn a_picture_is_an_image_and_its_accounts() {
    let s = server().await;
    let (sam, sam_profile) = owner(&s).await;
    let (jo, _) = join(&s, &sam, "jo", "member").await;
    let uri = format!("/api/v1/profiles/{sam_profile}/picture");
    let put = |cookie: &str, bytes: &'static [u8]| {
        let request = Request::put(&uri)
            .header("x-requested-with", "web")
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "image/png")
            .body(Body::from(bytes))
            .unwrap();
        s.api.router().oneshot(request)
    };
    let svg = put(&sam, b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>").await.unwrap();
    assert_eq!(svg.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(put(&jo, b"\x89PNG\r\n\x1a\n0000").await.unwrap().status(), StatusCode::NOT_FOUND);
    let set = put(&sam, b"\x89PNG\r\n\x1a\n0000").await.unwrap();
    assert_eq!(set.status(), StatusCode::OK);
    let profile = json(set).await;
    assert!(profile["picture"].as_str().unwrap().starts_with(&uri));
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&sam), None).await;
    assert_eq!(me["profile"]["picture"], profile["picture"], "who is signed in has it too");
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&jo), None).await;
    assert!(me["profile"].get("picture").is_none(), "none without one: {me}");
    assert_eq!(me["server"]["owner"], "Sam", "for the words that name who runs the server");
    assert_eq!(me["server"]["country"], "US");

    let got = send(&s, Method::GET, &uri, Some(&sam), None).await;
    assert_eq!(got.status(), StatusCode::OK);
    assert_eq!(got.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(send(&s, Method::GET, &uri, Some(&jo), None).await.status(), StatusCode::NOT_FOUND, "another account's");
    assert_eq!(send(&s, Method::DELETE, &uri, Some(&sam), None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(send(&s, Method::GET, &uri, Some(&sam), None).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_profiles_language_is_a_tag() {
    let s = server().await;
    let (sam, sam_profile) = owner(&s).await;
    let uri = format!("/api/v1/profiles/{sam_profile}");
    let (status, body) = call(&s, Method::PATCH, &uri, Some(&sam), Some(json!({ "language": "english" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) =
        call(&s, Method::PATCH, &uri, Some(&sam), Some(json!({ "language": "pt-BR", "audio_language": "ja" }))).await;
    assert_eq!(
        (status, body["language"].as_str(), body["audio_language"].as_str()),
        (StatusCode::OK, Some("pt-BR"), Some("ja"))
    );
    let (_, body) = call(&s, Method::PATCH, &uri, Some(&sam), Some(json!({ "language": null }))).await;
    assert_eq!(
        (body["language"].clone(), body["audio_language"].as_str()),
        (Value::Null, Some("ja")),
        "null clears one"
    );
}

#[tokio::test]
async fn a_new_profiles_audio_is_its_own_language_and_the_original_is_kept_as_such() {
    let s = server().await;
    let (sam, sam_profile) = owner(&s).await;
    let (jo, jo_me) = join(&s, &sam, "jo", "member").await;
    let (_, kid) = call(&s, Method::POST, "/api/v1/account/profiles", Some(&jo), Some(json!({ "name": "Kid" }))).await;
    // Made in setup, by joining and in Account: none, their own language.
    for (cookie, profile) in [(&sam, sam_profile.clone()), (&jo, id(&jo_me["profile"])), (&jo, id(&kid))] {
        let (_, body) = call(&s, Method::GET, &format!("/api/v1/profiles/{profile}"), Some(cookie), None).await;
        assert_eq!(body["audio_language"], Value::Null, "{body}");
    }
    let uri = format!("/api/v1/profiles/{sam_profile}");
    let (status, body) = call(&s, Method::PATCH, &uri, Some(&sam), Some(json!({ "audio_language": "original" }))).await;
    assert_eq!((status, body["audio_language"].as_str()), (StatusCode::OK, Some("original")));
    // Subtitles have no original language.
    let (status, _) = call(&s, Method::PATCH, &uri, Some(&sam), Some(json!({ "subtitle_language": "original" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, body) = call(&s, Method::PATCH, &uri, Some(&sam), Some(json!({ "audio_language": null }))).await;
    assert_eq!(body["audio_language"], Value::Null, "back to its own");
}

#[tokio::test]
async fn a_profiles_interface_language_is_kept_and_who_is_signed_in_carries_its_languages() {
    let s = server().await;
    let (sam, sam_profile) = owner(&s).await;
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&sam), None).await;
    assert_eq!(me["profile"]["language"], Value::Null, "{me}");
    assert_eq!(me["profile"]["interface_language"], Value::Null, "{me}");
    assert!(me["server"]["language"].is_string(), "the server's, its own when it chose none: {me}");
    let uri = format!("/api/v1/profiles/{sam_profile}");
    let change = json!({ "language": "nl", "interface_language": "de" });
    let (status, body) = call(&s, Method::PATCH, &uri, Some(&sam), Some(change)).await;
    assert_eq!((status, body["interface_language"].as_str()), (StatusCode::OK, Some("de")), "{body}");
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&sam), None).await;
    assert_eq!(
        (me["profile"]["language"].as_str(), me["profile"]["interface_language"].as_str()),
        (Some("nl"), Some("de"))
    );
    // The server has only English: its words still come in English.
    let (status, body) = call(&s, Method::GET, "/api/v1/nothing-here", Some(&sam), None).await;
    assert_eq!((status, body["message"].as_str()), (StatusCode::NOT_FOUND, Some("There's nothing here.")));
    let (status, body) = call(&s, Method::PATCH, &uri, Some(&sam), Some(json!({ "interface_language": "x" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body["details"]["fields"]["interface_language"].is_string(), "{body}");
    let (_, body) = call(&s, Method::PATCH, &uri, Some(&sam), Some(json!({ "interface_language": null }))).await;
    assert_eq!(body["interface_language"], Value::Null);
}

#[tokio::test]
async fn a_profiles_library_order_is_its_own_and_its_main_profiles() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (jo, jo_me) = join(&s, &sam, "jo", "member").await;
    let (_, kid) = call(&s, Method::POST, "/api/v1/account/profiles", Some(&jo), Some(json!({ "name": "Kid" }))).await;
    let kids = format!("/api/v1/profiles/{}/libraries", id(&kid));
    let jos = format!("/api/v1/profiles/{}/libraries", id(&jo_me["profile"]));
    let shared = json!({ "order": null, "hidden": [] });
    assert_eq!(call(&s, Method::PUT, &kids, Some(&jo), Some(shared.clone())).await.0, StatusCode::NO_CONTENT);
    let (status, body) = call(&s, Method::PUT, &kids, Some(&sam), Some(shared.clone())).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("not_yours")));
    let unknown = json!({ "hidden": [Uuid::from_u128(5)] });
    assert_eq!(call(&s, Method::PUT, &kids, Some(&jo), Some(unknown)).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(json!({ "profile": id(&kid) }))).await.0,
        StatusCode::OK
    );
    assert_eq!(call(&s, Method::PUT, &kids, Some(&jo), Some(shared.clone())).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&s, Method::PUT, &jos, Some(&jo), Some(shared)).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_account_says_its_cap_its_sessions_place_and_the_servers_language() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (_, account) = call(&s, Method::GET, "/api/v1/account", Some(&sam), None).await;
    assert_eq!(account["profiles_at_most"], 50);
    let (_, sessions) = call(&s, Method::GET, "/api/v1/account/sessions", Some(&sam), None).await;
    // A request with no address known is no home network's.
    assert_eq!(sessions[0]["home_network"], false, "{sessions}");
    // A member reads the server's language, for "The server's (English)".
    let (jo, _) = join(&s, &sam, "jo", "member").await;
    let (status, server) = call(&s, Method::GET, "/api/v1/server", Some(&jo), None).await;
    assert_eq!((status, server["language"].as_str()), (StatusCode::OK, Some("en")));
}

#[tokio::test]
async fn a_refused_language_names_its_own_field() {
    let s = server().await;
    let (sam, sam_profile) = owner(&s).await;
    let uri = format!("/api/v1/profiles/{sam_profile}");
    for field in ["language", "audio_language", "subtitle_language"] {
        let (status, body) = call(&s, Method::PATCH, &uri, Some(&sam), Some(json!({ field: "english" }))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        let fields = body["details"]["fields"].as_object().unwrap();
        assert_eq!(fields.keys().collect::<Vec<_>>(), [field], "{body}");
    }
}

/// Adds a library, of a folder made for it, as `cookie`: its id.
async fn library(s: &Server, cookie: &str, name: &str) -> String {
    let folder = s._dir.path().join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let body = json!({ "name": name, "kind": "movies", "locations": [{ "root": folder.to_str().unwrap() }] });
    let (status, added) = call(s, Method::POST, "/api/v1/libraries", Some(cookie), Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    id(&added)
}

fn names(list: &Value) -> Vec<&str> {
    list["items"].as_array().unwrap().iter().map(|l| l["name"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn a_profile_hides_libraries_without_pinning_an_order() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (movies, shows) = (library(&s, &sam, "Movies").await, library(&s, &sam, "Shows").await);
    let (jo, jo_me) = join(&s, &sam, "jo", "member").await;
    let (_, kid) = call(&s, Method::POST, "/api/v1/account/profiles", Some(&jo), Some(json!({ "name": "Kid" }))).await;
    let jos = format!("/api/v1/profiles/{}/libraries", id(&jo_me["profile"]));
    let kids = format!("/api/v1/profiles/{}/libraries", id(&kid));

    let (status, own) = call(&s, Method::GET, &jos, Some(&jo), None).await;
    assert_eq!(
        (status, own["own_order"].as_bool(), names(&own)),
        (StatusCode::OK, Some(false), vec!["Movies", "Shows"])
    );
    // Hiding keeps the shared order: a new library comes in its place.
    let hide = json!({ "hidden": [movies] });
    assert_eq!(call(&s, Method::PUT, &format!("{jos}/hidden"), Some(&jo), Some(hide)).await.0, StatusCode::NO_CONTENT);
    let (_, own) = call(&s, Method::GET, &jos, Some(&jo), None).await;
    assert_eq!((own["own_order"].as_bool(), own["items"][0]["hidden"].as_bool()), (Some(false), Some(true)));
    let order = json!({ "libraries": [shows, movies] });
    assert_eq!(call(&s, Method::PUT, "/api/v1/libraries/order", Some(&sam), Some(order)).await.0, StatusCode::OK);
    let (_, own) = call(&s, Method::GET, &jos, Some(&jo), None).await;
    assert_eq!((own["own_order"].as_bool(), names(&own)), (Some(false), vec!["Shows", "Movies"]), "{own}");
    // An order of its own stays through hiding and showing.
    let set = json!({ "order": [movies, shows], "hidden": [movies] });
    assert_eq!(call(&s, Method::PUT, &jos, Some(&jo), Some(set)).await.0, StatusCode::NO_CONTENT);
    let show = json!({ "hidden": [] });
    assert_eq!(call(&s, Method::PUT, &format!("{jos}/hidden"), Some(&jo), Some(show)).await.0, StatusCode::NO_CONTENT);
    let (_, own) = call(&s, Method::GET, &jos, Some(&jo), None).await;
    assert_eq!((own["own_order"].as_bool(), names(&own)), (Some(true), vec!["Movies", "Shows"]));
    assert!(own["items"].as_array().unwrap().iter().all(|l| l.get("hidden").is_none()), "{own}");
    // "Use the shared order".
    let shared = json!({ "order": null, "hidden": [] });
    assert_eq!(call(&s, Method::PUT, &jos, Some(&jo), Some(shared)).await.0, StatusCode::NO_CONTENT);
    let (_, own) = call(&s, Method::GET, &jos, Some(&jo), None).await;
    assert_eq!((own["own_order"].as_bool(), names(&own)), (Some(false), vec!["Shows", "Movies"]));

    // The main profile reads and sets another profile's; that profile
    // reads its own; nobody else does.
    assert_eq!(call(&s, Method::GET, &kids, Some(&jo), None).await.0, StatusCode::OK);
    let unknown = json!({ "hidden": [Uuid::from_u128(5)] });
    assert_eq!(
        call(&s, Method::PUT, &format!("{kids}/hidden"), Some(&jo), Some(unknown)).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (status, body) = call(&s, Method::GET, &kids, Some(&sam), None).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("not_yours")));
    let hide = json!({ "hidden": [shows] });
    let (status, body) = call(&s, Method::PUT, &format!("{kids}/hidden"), Some(&sam), Some(hide.clone())).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("not_yours")));
    let (other, _) = join(&s, &sam, "pat", "member").await;
    assert_eq!(call(&s, Method::GET, &kids, Some(&other), None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        call(&s, Method::PUT, &format!("{kids}/hidden"), Some(&other), Some(hide)).await.0,
        StatusCode::NOT_FOUND
    );
    let switch = json!({ "profile": id(&kid) });
    assert_eq!(call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(switch)).await.0, StatusCode::OK);
    assert_eq!(call(&s, Method::GET, &kids, Some(&jo), None).await.0, StatusCode::OK, "its own");
    assert_eq!(call(&s, Method::GET, &jos, Some(&jo), None).await.0, StatusCode::FORBIDDEN, "its main profile's");
}

/// Another account's limits are administration, to read and to change; a
/// household's own aren't.
#[tokio::test]
async fn another_accounts_limits_ask_to_confirm() {
    let s = server().await;
    let (sam, sams) = owner(&s).await;
    let (jo, me) = join(&s, &sam, "Jo", "member").await;
    let jos = me["profile"]["id"].as_str().unwrap().to_owned();
    let new = async |who: &str| {
        let (status, kid) =
            call(&s, Method::POST, "/api/v1/account/profiles", Some(who), Some(json!({ "name": "Kid" }))).await;
        assert_eq!(status, StatusCode::CREATED, "{kid}");
        id(&kid)
    };
    let (sams_kid, jos_kid) = (new(&sam).await, new(&jo).await);
    let asked = |profile: &str| {
        let limits = format!("/api/v1/profiles/{profile}/limits");
        let sees = format!("/api/v1/profiles/{profile}/sees");
        let checked = format!("{sees}/check?q=heat");
        let age = json!({ "age": { "how": "age", "age": 9 } });
        [
            (Method::GET, limits.clone(), None),
            (Method::GET, sees, None),
            (Method::GET, checked, None),
            (Method::PUT, limits, Some(age)),
        ]
    };
    let age_of = async |who: &str, profile: &str| {
        call(&s, Method::GET, &format!("/api/v1/profiles/{profile}/limits"), Some(who), None).await.1["limits"]["age"]
            .clone()
    };

    s.clock.advance(Duration::from_secs(4 * 3600 + 1));
    for profile in [&jos, &jos_kid] {
        for (method, uri, body) in asked(profile) {
            let (status, answer) = call(&s, method.clone(), &uri, Some(&sam), body).await;
            assert_eq!(
                (status, answer["code"].as_str()),
                (StatusCode::FORBIDDEN, Some("confirmation_required")),
                "{method} {uri}"
            );
        }
        assert_eq!(age_of(&jo, profile).await, Value::Null, "not changed");
    }
    // Their own account's, and a member's own, ask nothing.
    for (who, profile) in [(&sam, &sams_kid), (&jo, &jos_kid)] {
        for (method, uri, body) in asked(profile) {
            let (status, answer) = call(&s, method.clone(), &uri, Some(who), body).await;
            assert_eq!(status, StatusCode::OK, "{method} {uri}: {answer}");
        }
    }
    assert_eq!(age_of(&sam, &sams).await, Value::Null, "their own limits are read");

    let confirm = json!({ "password": PASSWORD });
    let (status, _) = call(&s, Method::POST, "/api/v1/auth/confirm", Some(&sam), Some(confirm)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    for (method, uri, body) in asked(&jos) {
        let (status, answer) = call(&s, method.clone(), &uri, Some(&sam), body).await;
        assert_eq!(status, StatusCode::OK, "{method} {uri}: {answer}");
    }
    // Reading them again by itself, a page left open doesn't keep it confirmed; a change does.
    let [read, sees, _, change] = asked(&jos);
    s.clock.advance(Duration::from_secs(3 * 3600));
    for (method, uri, body) in [read.clone(), sees, read.clone()] {
        assert_eq!(call(&s, method, &uri, Some(&sam), body).await.0, StatusCode::OK);
    }
    s.clock.advance(Duration::from_secs(3600 + 1));
    assert_eq!(call(&s, read.0.clone(), &read.1, Some(&sam), None).await.0, StatusCode::FORBIDDEN);
    let confirm = json!({ "password": PASSWORD });
    call(&s, Method::POST, "/api/v1/auth/confirm", Some(&sam), Some(confirm)).await;
    s.clock.advance(Duration::from_secs(3 * 3600));
    assert_eq!(call(&s, change.0, &change.1, Some(&sam), change.2).await.0, StatusCode::OK);
    s.clock.advance(Duration::from_secs(3 * 3600));
    assert_eq!(call(&s, read.0, &read.1, Some(&sam), None).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_profiles_libraries_are_those_its_limits_let_it_see() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (movies, shows) = (library(&s, &sam, "Movies").await, library(&s, &sam, "Shows").await);
    let (jo, _) = join(&s, &sam, "jo", "member").await;
    let (_, kid) = call(&s, Method::POST, "/api/v1/account/profiles", Some(&jo), Some(json!({ "name": "Kid" }))).await;
    let kids = format!("/api/v1/profiles/{}", id(&kid));
    let limits = json!({ "libraries": [movies] });
    let (status, body) = call(&s, Method::PUT, &format!("{kids}/limits"), Some(&jo), Some(limits)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, own) = call(&s, Method::GET, &format!("{kids}/libraries"), Some(&jo), None).await;
    assert_eq!(names(&own), ["Movies"]);
    // Hiding among what it sees leaves the rest as they were.
    let hidden = format!("{kids}/libraries/hidden");
    let (status, _) = call(&s, Method::PUT, &hidden, Some(&jo), Some(json!({ "hidden": [shows] }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "Kid doesn't see Shows");
    let all = json!({ "libraries": null });
    assert_eq!(call(&s, Method::PUT, &format!("{kids}/limits"), Some(&jo), Some(all.clone())).await.0, StatusCode::OK);
    let both = json!({ "hidden": [shows] });
    assert_eq!(call(&s, Method::PUT, &hidden, Some(&jo), Some(both)).await.0, StatusCode::NO_CONTENT);
    let only = json!({ "libraries": [movies] });
    assert_eq!(call(&s, Method::PUT, &format!("{kids}/limits"), Some(&jo), Some(only)).await.0, StatusCode::OK);
    assert_eq!(
        call(&s, Method::PUT, &hidden, Some(&jo), Some(json!({ "hidden": [] }))).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(call(&s, Method::PUT, &format!("{kids}/limits"), Some(&jo), Some(all)).await.0, StatusCode::OK);
    let (_, own) = call(&s, Method::GET, &format!("{kids}/libraries"), Some(&jo), None).await;
    let shows_hidden =
        own["items"].as_array().unwrap().iter().find(|l| l["name"] == "Shows").map(|l| l["hidden"].clone());
    assert_eq!(shows_hidden, Some(json!(true)), "still hidden: {own}");
}

#[tokio::test]
async fn settings_orders_the_shared_libraries_whatever_the_administrators_own_order() {
    let s = server().await;
    let (sam, sam_profile) = owner(&s).await;
    let (movies, shows) = (library(&s, &sam, "Movies").await, library(&s, &sam, "Shows").await);
    let own = json!({ "order": [shows, movies], "hidden": [] });
    let mine = format!("/api/v1/profiles/{sam_profile}/libraries");
    assert_eq!(call(&s, Method::PUT, &mine, Some(&sam), Some(own)).await.0, StatusCode::NO_CONTENT);
    let (status, shared) = call(&s, Method::GET, "/api/v1/libraries/order", Some(&sam), None).await;
    assert_eq!((status, names(&shared)), (StatusCode::OK, vec!["Movies", "Shows"]));
    let (_, listed) = call(&s, Method::GET, "/api/v1/libraries", Some(&sam), None).await;
    assert_eq!(names(&listed), ["Shows", "Movies"], "Sam's own");
    // Moving one in Settings moves the shared order, not Sam's.
    let third = library(&s, &sam, "Music").await;
    let order = json!({ "libraries": [movies, third, shows] });
    let (status, answer) = call(&s, Method::PUT, "/api/v1/libraries/order", Some(&sam), Some(order)).await;
    assert_eq!((status, names(&answer)), (StatusCode::OK, vec!["Shows", "Movies", "Music"]), "as Sam lists them");
    let (_, shared) = call(&s, Method::GET, "/api/v1/libraries/order", Some(&sam), None).await;
    assert_eq!(names(&shared), ["Movies", "Music", "Shows"]);
    // A member doesn't read it.
    let (jo, _) = join(&s, &sam, "jo", "member").await;
    assert_eq!(call(&s, Method::GET, "/api/v1/libraries/order", Some(&jo), None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(call(&s, Method::GET, "/api/v1/libraries/order", None, None).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_administrators_other_profile_is_its_main_profiles_to_look_after() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (alex, alex_me) = join(&s, &sam, "alex", "administrator").await;
    let (_, teen) =
        call(&s, Method::POST, "/api/v1/account/profiles", Some(&alex), Some(json!({ "name": "Teen" }))).await;
    let (_, kid) =
        call(&s, Method::POST, "/api/v1/account/profiles", Some(&alex), Some(json!({ "name": "Kid" }))).await;
    let role = format!("/api/v1/profiles/{}/role", id(&teen));
    let (status, body) = call(&s, Method::PUT, &role, Some(&sam), Some(json!({ "role": "administrator" }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Alex's session switches to Teen, an administrator but not the main
    // profile.
    let switch = json!({ "profile": id(&teen) });
    assert_eq!(call(&s, Method::POST, "/api/v1/auth/switch", Some(&alex), Some(switch)).await.0, StatusCode::OK);
    let kids = format!("/api/v1/profiles/{}", id(&kid));
    let mains = format!("/api/v1/profiles/{}", id(&alex_me["profile"]));
    for (method, uri, body) in [
        (Method::GET, kids.clone(), None),
        (Method::PATCH, kids.clone(), Some(json!({ "name": "Renamed" }))),
        (Method::DELETE, kids.clone(), None),
        (Method::DELETE, format!("{kids}/pin"), None),
        (Method::DELETE, format!("{kids}/picture"), None),
        (Method::GET, mains.clone(), None),
        (Method::PATCH, mains, Some(json!({ "name": "Renamed" }))),
        (Method::GET, format!("{kids}/libraries"), None),
    ] {
        let (status, answer) = call(&s, method.clone(), &uri, Some(&alex), body).await;
        assert_eq!(
            (status, answer["details"]["reason"].as_str()),
            (StatusCode::FORBIDDEN, Some("not_yours")),
            "{method} {uri}: {answer}"
        );
    }
    // Nor its limits, which are its main profile's to set.
    for (method, uri, body) in [
        (Method::GET, format!("{kids}/limits"), None),
        (Method::PUT, format!("{kids}/limits"), Some(json!({ "age": null }))),
        (Method::GET, format!("{kids}/sees"), None),
    ] {
        let (status, answer) = call(&s, method.clone(), &uri, Some(&alex), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {answer}");
    }
    // Teen is an administrator all the same, for another account's.
    let (jo, jo_me) = join(&s, &sam, "jo", "member").await;
    drop(jo);
    let jos = format!("/api/v1/profiles/{}", id(&jo_me["profile"]));
    let confirm = json!({ "password": PASSWORD });
    assert_eq!(
        call(&s, Method::POST, "/api/v1/auth/confirm", Some(&alex), Some(confirm)).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(call(&s, Method::GET, &jos, Some(&alex), None).await.0, StatusCode::OK);
}

#[tokio::test]
async fn an_administrators_invitation_is_the_owners_to_withdraw() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (alex, _) = join(&s, &sam, "alex", "administrator").await;
    let (_, admin) =
        call(&s, Method::POST, "/api/v1/invitations", Some(&sam), Some(json!({ "role": "administrator" }))).await;
    let (_, member) =
        call(&s, Method::POST, "/api/v1/invitations", Some(&sam), Some(json!({ "role": "member" }))).await;
    let admins = format!("/api/v1/invitations/{}", id(&admin["invitation"]));
    let members = format!("/api/v1/invitations/{}", id(&member["invitation"]));
    let (status, body) = call(&s, Method::DELETE, &admins, Some(&alex), None).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("owner_only")));
    let (status, body) = call(&s, Method::DELETE, &members, Some(&alex), None).await;
    assert_eq!((status, body["state"].as_str()), (StatusCode::OK, Some("withdrawn")));
    let (status, body) = call(&s, Method::DELETE, &admins, Some(&sam), None).await;
    assert_eq!((status, body["state"].as_str()), (StatusCode::OK, Some("withdrawn")));
}

#[tokio::test]
async fn an_invitation_whose_limits_cant_be_read_says_so() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (_, made) = call(&s, Method::POST, "/api/v1/invitations", Some(&sam), Some(json!({ "role": "member" }))).await;
    let (_, list) = call(&s, Method::GET, "/api/v1/invitations", Some(&sam), None).await;
    assert_eq!(list[0]["limits_unreadable"], false);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE invitations SET limits = '{\"from\": \"another version\"' WHERE id = ?1")
        .bind(Uuid::parse_str(&id(&made["invitation"])).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (status, list) = call(&s, Method::GET, "/api/v1/invitations", Some(&sam), None).await;
    assert_eq!((status, list[0]["limits_unreadable"].as_bool()), (StatusCode::OK, Some(true)), "{list}");
    let code = made["code"].as_str().unwrap();
    let accept = json!({ "code": code, "name": "priya", "password": OTHER });
    let (status, body) = call(&s, Method::POST, "/api/v1/auth/invitations/accept", None, Some(accept)).await;
    assert_eq!(
        (status, body["details"]["reason"].as_str()),
        (StatusCode::CONFLICT, Some("invitation_unreadable")),
        "accepting it is refused: {body}"
    );
    let withdraw = format!("/api/v1/invitations/{}", id(&made["invitation"]));
    assert_eq!(call(&s, Method::DELETE, &withdraw, Some(&sam), None).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_password_an_administrator_set_is_changed_before_anything_else() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let body = json!({ "name": "grandad", "password": "cedar-pebble-73-harbor" });
    assert_eq!(call(&s, Method::POST, "/api/v1/accounts", Some(&sam), Some(body)).await.0, StatusCode::CREATED);
    let grandad = sign_in(&s, "grandad", "cedar-pebble-73-harbor").await;
    for (method, uri) in [
        (Method::GET, "/api/v1/libraries"),
        (Method::GET, "/api/v1/home"),
        (Method::HEAD, "/api/v1/libraries"),
        (Method::GET, "/api/v1/account/sessions"),
        (Method::POST, "/api/v1/account/profiles"),
    ] {
        let (status, body) = call(&s, method.clone(), uri, Some(&grandad), Some(json!({ "name": "X" }))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
        if method != Method::HEAD {
            assert_eq!(body["details"]["reason"], "password_change_needed", "{method} {uri}");
        }
    }
    // Who it is, the profiles to pick from, and the server stay open.
    for uri in ["/api/v1/me", "/api/v1/account", "/api/v1/account/profiles", "/api/v1/server"] {
        assert_eq!(call(&s, Method::GET, uri, Some(&grandad), None).await.0, StatusCode::OK, "{uri}");
    }
    // Others aren't held back by it.
    assert_eq!(call(&s, Method::GET, "/api/v1/account", Some(&sam), None).await.0, StatusCode::OK);
    let change = json!({ "current": "cedar-pebble-73-harbor", "new": OTHER });
    assert_eq!(
        call(&s, Method::POST, "/api/v1/account/password", Some(&grandad), Some(change)).await.0,
        StatusCode::NO_CONTENT
    );
    let (status, me) = call(&s, Method::GET, "/api/v1/me", Some(&grandad), None).await;
    assert_eq!((status, me["account"]["password_change_needed"].as_bool()), (StatusCode::OK, Some(false)));
    assert_eq!(call(&s, Method::GET, "/api/v1/account", Some(&grandad), None).await.0, StatusCode::OK);
}

#[tokio::test]
async fn the_owners_and_administrators_sessions_are_the_owners_alone() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (alex, alex_me) = join(&s, &sam, "alex", "administrator").await;
    let (blake, blake_me) = join(&s, &sam, "blake", "administrator").await;
    let (jo, jo_me) = join(&s, &sam, "jo", "member").await;
    let (_, sam_me) = call(&s, Method::GET, "/api/v1/me", Some(&sam), None).await;
    let account = |me: &Value| format!("/api/v1/accounts/{}", id(&me["account"]));
    let (sams, alexs, blakes, jos) = (account(&sam_me), account(&alex_me), account(&blake_me), account(&jo_me));
    let session_of = |list: &Value| id(&list[0]);

    // The owner sees everyone's.
    for uri in [&sams, &alexs, &blakes, &jos] {
        let (status, list) = call(&s, Method::GET, &format!("{uri}/sessions"), Some(&sam), None).await;
        assert_eq!((status, list.as_array().map(Vec::len)), (StatusCode::OK, Some(1)), "{uri}");
    }
    let (_, sam_sessions) = call(&s, Method::GET, &format!("{sams}/sessions"), Some(&sam), None).await;
    let (_, blake_sessions) = call(&s, Method::GET, &format!("{blakes}/sessions"), Some(&sam), None).await;

    // Another administrator is asked to confirm first, as for anything of
    // administration's.
    s.clock.advance(Duration::from_secs(5 * 3600));
    for (method, uri) in [
        (Method::GET, format!("{sams}/sessions")),
        (Method::DELETE, format!("{blakes}/sessions/{}", session_of(&blake_sessions))),
        (Method::POST, format!("{blakes}/sign-out-everywhere")),
    ] {
        let (status, body) = call(&s, method.clone(), &uri, Some(&alex), None).await;
        assert_eq!(
            (status, body["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("confirmation_required")),
            "{method} {uri}"
        );
    }
    for cookie in [&sam, &alex] {
        let confirm = json!({ "password": PASSWORD });
        assert_eq!(
            call(&s, Method::POST, "/api/v1/auth/confirm", Some(cookie), Some(confirm)).await.0,
            StatusCode::NO_CONTENT
        );
    }
    // Then sees members' and its own, not the owner's or another
    // administrator's, nor when they were last used, and ends none of them.
    let (_, listed) = call(&s, Method::GET, "/api/v1/accounts", Some(&alex), None).await;
    let last_seen =
        |name: &str| listed.as_array().unwrap().iter().find(|a| a["name"] == name).unwrap().get("last_seen").is_some();
    assert_eq!((last_seen("Sam"), last_seen("blake"), last_seen("jo"), last_seen("alex")), (false, false, true, true));
    // How many watch now shows where last use does, once playing can be
    // told: this server plays nothing.
    assert!(listed.as_array().unwrap().iter().all(|a| a.get("watching").is_none()), "{listed}");
    let (_, listed_by_sam) = call(&s, Method::GET, &blakes, Some(&sam), None).await;
    assert!(listed_by_sam.get("last_seen").is_some(), "the owner sees it: {listed_by_sam}");
    let (status, _) = call(&s, Method::GET, &format!("{jos}/sessions"), Some(&alex), None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(&s, Method::GET, &format!("{alexs}/sessions"), Some(&alex), None).await;
    assert_eq!(status, StatusCode::OK, "its own");
    for (uri, list) in [(&sams, &sam_sessions), (&blakes, &blake_sessions)] {
        let (status, _) = call(&s, Method::GET, &format!("{uri}/sessions"), Some(&alex), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        let end = format!("{uri}/sessions/{}", session_of(list));
        assert_eq!(call(&s, Method::DELETE, &end, Some(&alex), None).await.0, StatusCode::NOT_FOUND, "{end}");
        let out = format!("{uri}/sign-out-everywhere");
        assert_eq!(call(&s, Method::POST, &out, Some(&alex), None).await.0, StatusCode::NOT_FOUND, "{out}");
    }
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&sam), None).await.0, StatusCode::OK, "still signed in");
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&blake), None).await.0, StatusCode::OK, "still signed in");

    // The owner ends an administrator's.
    let end = format!("{blakes}/sessions/{}", session_of(&blake_sessions));
    assert_eq!(call(&s, Method::DELETE, &end, Some(&sam), None).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&s, Method::GET, "/api/v1/me", Some(&blake), None).await.0, StatusCode::UNAUTHORIZED);
    drop(jo);
}

#[tokio::test]
async fn a_profiles_appearance_is_its_own_to_choose() {
    let s = server().await;
    let (sam, sam_profile) = owner(&s).await;
    let (jo, jo_me) = join(&s, &sam, "jo", "member").await;
    let (_, kid) = call(&s, Method::POST, "/api/v1/account/profiles", Some(&jo), Some(json!({ "name": "Kid" }))).await;
    let (sam_uri, jo_uri, kid_uri) = (
        format!("/api/v1/profiles/{sam_profile}"),
        format!("/api/v1/profiles/{}", id(&jo_me["profile"])),
        format!("/api/v1/profiles/{}", id(&kid)),
    );

    // Every profile starts at Bosh's own, a Kids profile too, and /me says so.
    let bosh = json!({ "theme": "bosh", "fonts": "bosh", "size": "standard" });
    assert_eq!(jo_me["profile"]["appearance"], bosh);
    assert_eq!(kid["appearance"], bosh);
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&jo), None).await;
    assert_eq!(me["profile"]["appearance"], bosh);

    // The profile itself changes it, naming only what changes, and the
    // answer has the whole of it; /me and a new sign-in say the same.
    let (status, changed) =
        call(&s, Method::PATCH, &jo_uri, Some(&jo), Some(json!({ "appearance": { "theme": "plum" } }))).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["appearance"], json!({ "theme": "plum", "fonts": "bosh", "size": "standard" }));
    let both = json!({ "appearance": { "fonts": "clear", "size": "larger" } });
    let (_, changed) = call(&s, Method::PATCH, &jo_uri, Some(&jo), Some(both)).await;
    let jos = json!({ "theme": "plum", "fonts": "clear", "size": "larger" });
    assert_eq!(changed["appearance"], jos);
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&jo), None).await;
    assert_eq!(me["profile"]["appearance"], jos);
    let again =
        send(&s, Method::POST, "/api/v1/auth/sign-in", None, Some(json!({ "name": "jo", "password": PASSWORD })));
    assert_eq!(json(again.await).await["profile"]["appearance"], jos);

    // Only names from the server's lists, each refused by its own field.
    for (field, wrong) in [
        ("theme", json!("orange")),
        ("theme", json!("Tide")),
        ("fonts", json!("comic")),
        ("size", json!("huge")),
        ("size", json!(2)),
    ] {
        let (status, body) =
            call(&s, Method::PATCH, &jo_uri, Some(&jo), Some(json!({ "appearance": { field: wrong } }))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{field}: {wrong} → {body}");
        if wrong.is_string() {
            assert!(body["details"]["fields"][format!("appearance.{field}")].is_string(), "{body}");
        }
    }
    let (status, _) =
        call(&s, Method::PATCH, &jo_uri, Some(&jo), Some(json!({ "appearance": { "colour": "tide" } }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "nor other fields");
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&jo), None).await;
    assert_eq!(me["profile"]["appearance"], jos, "a refused change changes nothing");

    // The account's main profile sets Kid's name, never its look; nothing
    // of the request is taken.
    let (status, body) = call(
        &s,
        Method::PATCH,
        &kid_uri,
        Some(&jo),
        Some(json!({ "name": "Mila", "appearance": { "theme": "tide" } })),
    )
    .await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("appearance_not_yours")));
    let (_, kid_now) = call(&s, Method::GET, &kid_uri, Some(&jo), None).await;
    assert_eq!((kid_now["name"].as_str(), &kid_now["appearance"]), (Some("Kid"), &bosh));

    // Nor does the owner, confirmed, for anyone else: their own only.
    let tide = json!({ "appearance": { "theme": "tide" } });
    let (status, body) = call(&s, Method::PATCH, &jo_uri, Some(&sam), Some(tide.clone())).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("appearance_not_yours")));
    let (status, mine) = call(&s, Method::PATCH, &sam_uri, Some(&sam), Some(tide)).await;
    assert_eq!((status, mine["appearance"]["theme"].as_str()), (StatusCode::OK, Some("tide")));

    // Kid, from its own session, chooses its own; switching back answers
    // with Jo's, so the client draws Jo's at once.
    let (status, me) =
        call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(json!({ "profile": id(&kid) }))).await;
    assert_eq!((status, &me["profile"]["appearance"]), (StatusCode::OK, &bosh));
    let (status, kid_now) =
        call(&s, Method::PATCH, &kid_uri, Some(&jo), Some(json!({ "appearance": { "theme": "cocoa" } }))).await;
    assert_eq!((status, kid_now["appearance"]["theme"].as_str()), (StatusCode::OK, Some("cocoa")));
    let back = json!({ "profile": id(&jo_me["profile"]) });
    let (status, me) = call(&s, Method::POST, "/api/v1/auth/switch", Some(&jo), Some(back)).await;
    assert_eq!((status, &me["profile"]["appearance"]), (StatusCode::OK, &jos));
}

#[tokio::test]
async fn a_profiles_autoplay_is_its_own_to_turn_off() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (jo, jo_me) = join(&s, &sam, "jo", "member").await;
    let jo_uri = format!("/api/v1/profiles/{}", id(&jo_me["profile"]));

    // On to start with, and /me says so.
    assert_eq!(jo_me["profile"]["playing"], json!({ "autoplay": true }));
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&jo), None).await;
    assert_eq!(me["profile"]["playing"], json!({ "autoplay": true }));

    // The profile turns it off.
    let off = json!({ "playing": { "autoplay": false } });
    let (status, changed) = call(&s, Method::PATCH, &jo_uri, Some(&jo), Some(off.clone())).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["playing"], json!({ "autoplay": false }));
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&jo), None).await;
    assert_eq!(me["profile"]["playing"], json!({ "autoplay": false }));

    // No one else does, the owner neither.
    let on = json!({ "playing": { "autoplay": true } });
    let (status, body) = call(&s, Method::PATCH, &jo_uri, Some(&sam), Some(on)).await;
    assert_eq!((status, body["details"]["reason"].as_str()), (StatusCode::FORBIDDEN, Some("playing_not_yours")));
    let (_, me) = call(&s, Method::GET, "/api/v1/me", Some(&jo), None).await;
    assert_eq!(me["profile"]["playing"], json!({ "autoplay": false }));
}

#[tokio::test]
async fn a_change_of_appearance_reaches_the_profiles_other_clients_alone() {
    let s = server().await;
    let (sam, sam_profile) = owner(&s).await;
    let (jo, _) = join(&s, &sam, "jo", "member").await;
    let mut sams = send(&s, Method::GET, "/api/v1/events", Some(&sam), None).await.into_body();
    let mut jos = send(&s, Method::GET, "/api/v1/events", Some(&jo), None).await.into_body();
    let uri = format!("/api/v1/profiles/{sam_profile}");
    let change = json!({ "appearance": { "theme": "slate", "size": "larger" } });
    assert_eq!(call(&s, Method::PATCH, &uri, Some(&sam), Some(change)).await.0, StatusCode::OK);
    let sent = chunk(&mut sams).await;
    assert!(sent.contains("event: profile_changed\n"), "{sent}");
    assert!(sent.contains(&format!("\"profile\":\"{sam_profile}\"")), "{sent}");
    assert!(sent.contains(r#""appearance":{"fonts":"bosh","size":"larger","theme":"slate"}"#), "{sent}");
    let elsewhere = tokio::time::timeout(Duration::from_millis(200), jos.frame()).await;
    assert!(elsewhere.is_err(), "Jo isn't told of Sam's");
    // A change of anything else says nothing of appearance.
    assert_eq!(call(&s, Method::PATCH, &uri, Some(&sam), Some(json!({ "name": "Samuel" }))).await.0, StatusCode::OK);
    let quiet = tokio::time::timeout(Duration::from_millis(200), sams.frame()).await;
    assert!(quiet.is_err(), "nothing for a name");
    // A change of language says so, for its clients to ask who they are again.
    let change = json!({ "interface_language": "de" });
    assert_eq!(call(&s, Method::PATCH, &uri, Some(&sam), Some(change)).await.0, StatusCode::OK);
    let sent = chunk(&mut sams).await;
    assert!(sent.contains("event: profile_changed\n") && sent.contains(r#""languages":true"#), "{sent}");
    let elsewhere = tokio::time::timeout(Duration::from_millis(200), jos.frame()).await;
    assert!(elsewhere.is_err(), "nor of Sam's language");

    // The server's language changes: Jo, who follows it, is told; Sam,
    // with a language of his own, isn't.
    assert_eq!(call(&s, Method::PATCH, &uri, Some(&sam), Some(json!({ "language": "fr" }))).await.0, StatusCode::OK);
    chunk(&mut sams).await;
    let change = json!({ "language": "de" });
    let (status, body) = call(&s, Method::PATCH, "/api/v1/server/settings", Some(&sam), Some(change)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sent = loop {
        let sent = chunk(&mut jos).await;
        if sent.contains("event: profile_changed\n") {
            break sent;
        }
    };
    assert!(sent.contains(r#""languages":true"#), "{sent}");
    let sams_now = tokio::time::timeout(Duration::from_millis(200), async {
        loop {
            if chunk(&mut sams).await.contains("profile_changed") {
                break;
            }
        }
    })
    .await;
    assert!(sams_now.is_err(), "Sam keeps his own");
}

#[tokio::test]
async fn an_appearance_chosen_before_one_taken_already_is_let_be() {
    let s = server().await;
    let (sam, sam_profile) = owner(&s).await;
    let uri = format!("/api/v1/profiles/{sam_profile}");
    let page = "0b6f3c1e-1d2a-4c5b-8e9f-000000000001";
    let choose = |look: Value, n: u64| {
        let mut look = look;
        look["order"] = json!({ "page": page, "n": n });
        json!({ "appearance": look })
    };
    let theme = |v: &Value| v["appearance"]["theme"].as_str().map(str::to_owned);
    // The later choice arrives first (sent as the tab closed); the earlier one, still on its way, after.
    let (status, now) = call(&s, Method::PATCH, &uri, Some(&sam), Some(choose(json!({ "theme": "slate" }), 2))).await;
    assert_eq!((status, theme(&now).as_deref()), (StatusCode::OK, Some("slate")));
    let (status, now) = call(&s, Method::PATCH, &uri, Some(&sam), Some(choose(json!({ "theme": "tide" }), 1))).await;
    assert_eq!((status, theme(&now).as_deref()), (StatusCode::OK, Some("slate")), "the last choice wins");
    // Only the parts a later choice set stand: an earlier choice's other part is taken.
    let earlier = choose(json!({ "theme": "tide", "size": "larger" }), 1);
    let (_, now) = call(&s, Method::PATCH, &uri, Some(&sam), Some(earlier)).await;
    assert_eq!((theme(&now).as_deref(), now["appearance"]["size"].as_str()), (Some("slate"), Some("larger")));
    // The same choice again (sent twice) and a later one are taken.
    let (_, now) = call(&s, Method::PATCH, &uri, Some(&sam), Some(choose(json!({ "theme": "slate" }), 2))).await;
    assert_eq!(theme(&now).as_deref(), Some("slate"));
    let (_, now) = call(&s, Method::PATCH, &uri, Some(&sam), Some(choose(json!({ "theme": "cocoa" }), 3))).await;
    assert_eq!(theme(&now).as_deref(), Some("cocoa"));
    // An older choice's name not in the list is still refused, naming the field.
    let (status, body) = call(&s, Method::PATCH, &uri, Some(&sam), Some(choose(json!({ "theme": "neon" }), 1))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // A refused choice counts for nothing: the one after it is taken.
    let wrong = choose(json!({ "theme": "neon" }), 9);
    assert_eq!(call(&s, Method::PATCH, &uri, Some(&sam), Some(wrong)).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, now) = call(&s, Method::PATCH, &uri, Some(&sam), Some(choose(json!({ "theme": "plum" }), 4))).await;
    assert_eq!(theme(&now).as_deref(), Some("plum"));
    // Without an order, as before: taken as it comes.
    let plain = json!({ "appearance": { "theme": "tide" } });
    let (_, now) = call(&s, Method::PATCH, &uri, Some(&sam), Some(plain)).await;
    assert_eq!(theme(&now).as_deref(), Some("tide"));
    // Another page orders its own choices: none of this page's hold it back.
    let other = json!({ "appearance": { "theme": "slate", "order": { "page": "0b6f3c1e-1d2a-4c5b-8e9f-000000000002", "n": 1 } } });
    let (_, now) = call(&s, Method::PATCH, &uri, Some(&sam), Some(other)).await;
    assert_eq!(theme(&now).as_deref(), Some("slate"));
}

#[tokio::test]
async fn a_change_of_picture_reaches_the_profiles_other_clients() {
    let s = server().await;
    let (sam, sam_profile) = owner(&s).await;
    let mut sams = send(&s, Method::GET, "/api/v1/events", Some(&sam), None).await.into_body();
    let uri = format!("/api/v1/profiles/{sam_profile}/picture");
    let request = Request::put(&uri)
        .header("x-requested-with", "web")
        .header(header::COOKIE, &sam)
        .header(header::CONTENT_TYPE, "image/png")
        .body(Body::from(&b"\x89PNG\r\n\x1a\n0000"[..]))
        .unwrap();
    let set = s.api.router().oneshot(request).await.unwrap();
    assert_eq!(set.status(), StatusCode::OK);
    let sent = chunk(&mut sams).await;
    assert!(sent.contains("event: profile_changed\n"), "{sent}");
    assert!(sent.contains(&format!("\"picture\":\"{uri}?v=")), "{sent}");
    assert!(!sent.contains("\"appearance\""), "only what changed: {sent}");
    // Removed: the picture is null.
    assert_eq!(call(&s, Method::DELETE, &uri, Some(&sam), None).await.0, StatusCode::NO_CONTENT);
    let sent = chunk(&mut sams).await;
    assert!(sent.contains("event: profile_changed\n"), "{sent}");
    assert!(sent.contains("\"picture\":null"), "{sent}");
}

async fn chunk(body: &mut Body) -> String {
    let frame = tokio::time::timeout(Duration::from_secs(5), body.frame()).await.unwrap().unwrap().unwrap();
    String::from_utf8(frame.into_data().unwrap_or_default().to_vec()).unwrap()
}

#[tokio::test]
async fn notification_preferences_tests_and_read_cutoffs_belong_to_one_profile() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (alex, _) = join(&s, &sam, "Alex", "member").await;
    let settings = "/api/v1/notifications/settings";
    let history = "/api/v1/notifications";
    let test = "/api/v1/notifications/test";
    let read = "/api/v1/notifications/read";
    assert_eq!(send(&s, Method::GET, history, None, None).await.status(), StatusCode::UNAUTHORIZED);
    let (status, mut prefs) = call(&s, Method::GET, settings, Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(prefs["summary_at"], 540);
    assert_eq!(prefs["kinds"]["disk_low"]["bosh"], true);
    prefs["kinds"]["disk_low"]["bosh"] = json!(false);
    assert_eq!(
        send(&s, Method::PUT, settings, Some(&sam), Some(prefs.clone())).await.status(),
        StatusCode::BAD_REQUEST
    );
    prefs["kinds"]["disk_low"]["bosh"] = json!(true);
    prefs["quiet"] = json!({"from":1320,"until":420});
    assert_eq!(call(&s, Method::PUT, settings, Some(&sam), Some(prefs.clone())).await.1, prefs);
    assert_eq!(send(&s, Method::PUT, settings, Some(&alex), Some(prefs)).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        send(&s, Method::POST, test, Some(&sam), Some(json!({"body":"custom"}))).await.status(),
        StatusCode::BAD_REQUEST
    );
    for _ in 0..4 {
        assert_eq!(send(&s, Method::POST, test, Some(&sam), None).await.status(), StatusCode::NO_CONTENT);
    }
    let page = call(&s, Method::GET, "/api/v1/notifications?limit=1", Some(&sam), None).await.1;
    assert_eq!(page["unread"], 4);
    assert_eq!(page["items"][0]["kind"], "test");
    let next = format!("{history}?after={}", page["next"].as_str().unwrap());
    assert_eq!(call(&s, Method::GET, &next, Some(&sam), None).await.1["items"].as_array().unwrap().len(), 3);
    assert_eq!(send(&s, Method::POST, test, Some(&sam), None).await.status(), StatusCode::NO_CONTENT);
    let limited = send(&s, Method::POST, test, Some(&sam), None).await;
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(limited.headers().contains_key("retry-after"));
    let all = json!({"read":true,"through":page["cutoff"]});
    assert_eq!(send(&s, Method::POST, read, Some(&sam), Some(all)).await.status(), StatusCode::NO_CONTENT);
    let unread = call(&s, Method::GET, "/api/v1/notifications?unread=true", Some(&sam), None).await.1;
    assert_eq!(unread["unread"], 1);
    assert_eq!(unread["items"].as_array().unwrap().len(), 1);
    let one = json!({"read":false,"ids":[page["items"][0]["id"]]});
    assert_eq!(send(&s, Method::POST, read, Some(&sam), Some(one)).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(call(&s, Method::GET, history, Some(&sam), None).await.1["unread"], 2);
    assert_eq!(call(&s, Method::GET, history, Some(&alex), None).await.1["unread"], 0);
    s.clock.advance(Duration::from_secs(86400));
    s.api.notify().await.unwrap();
    assert_eq!(call(&s, Method::GET, history, Some(&sam), None).await.1["items"][0]["kind"], "summary");
}

#[tokio::test]
async fn email_is_private_and_always_asks_again_even_without_mail() {
    let s = server().await;
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    let setup = |email: &str| json!({"code":code,"name":"Alex","password":PASSWORD,"email":email});
    let path = "/api/v1/account/email";
    assert_eq!(
        send(&s, Method::POST, "/api/v1/auth/setup", None, Some(setup("a@example.com, b@example.com"))).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let response = send(&s, Method::POST, "/api/v1/auth/setup", None, Some(setup(" alex@example.com "))).await;
    let alex = cookie(&response);
    assert!(!json(response).await.to_string().contains("example.com"));
    let (_, email) = call(&s, Method::GET, path, Some(&alex), None).await;
    assert_eq!(email["pending"], "alex@example.com");
    assert_eq!(email["configured"], false);
    assert_eq!(email["sent"], false);
    assert!(email["verified"].is_null());
    for action in ["set", "remove", "discard"] {
        let body = json!({"action":action,"email":"new@example.com","password":"incorrect"});
        assert!(!send(&s, Method::POST, path, Some(&alex), Some(body)).await.status().is_success());
    }
    let body = json!({"name":"Jo","password":PASSWORD,"email":"alex@example.com"});
    let (status, created) = call(&s, Method::POST, "/api/v1/accounts", Some(&alex), Some(body)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(!created.to_string().contains("example.com"));
    for uri in ["/api/v1/accounts", "/api/v1/account", "/api/v1/me"] {
        assert!(!call(&s, Method::GET, uri, Some(&alex), None).await.1.to_string().contains("example.com"));
    }
    let (_, kid) = call(&s, Method::POST, "/api/v1/account/profiles", Some(&alex), Some(json!({"name":"Kid"}))).await;
    assert_eq!(
        send(&s, Method::POST, "/api/v1/auth/switch", Some(&alex), Some(json!({"profile":id(&kid)}))).await.status(),
        StatusCode::OK
    );
    assert_eq!(send(&s, Method::GET, path, Some(&alex), None).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        send(&s, Method::POST, path, Some(&alex), Some(json!({"action":"resend"}))).await.status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn verification_is_single_use_and_only_the_newest_link_replaces_email() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (other, _) = join(&s, &sam, "Jo", "member").await;
    let viewer = s.accounts.session(sam.split_once('=').unwrap().1).await.unwrap().unwrap();
    let path = "/api/v1/account/email";
    let verify = "/api/v1/account/email/verify";
    let change = |action: &str, email: &str| Some(json!({"action":action,"email":email,"password":PASSWORD}));
    let check = |token: &str, confirm: bool| Some(json!({"token":token,"confirm":confirm}));
    let first = "sam@example.com";
    let next = "second@example.com";
    let (status, _) = call(&s, Method::POST, path, Some(&sam), change("set", first)).await;
    assert_eq!(status, StatusCode::OK);
    let old = s.accounts.verification(viewer.account, first).await.unwrap().unwrap();
    let token = s.accounts.verification(viewer.account, first).await.unwrap().unwrap();
    let (token, old_token) = (token.token, old.token.clone());
    s.accounts.delivery_failed(viewer.account, old, false).await.unwrap();
    // The one in the inbox outlives a resend that didn't go out.
    let limited = s.accounts.verification(viewer.account, first).await.unwrap().unwrap();
    s.accounts.delivery_failed(viewer.account, limited, false).await.unwrap();
    assert!(s.accounts.email(&viewer).await.unwrap().failed);
    for (cookie, key) in [(&sam, &old_token), (&other, &token)] {
        assert_eq!(call(&s, Method::POST, verify, Some(cookie), check(key, true)).await.1, json!({"address":null}));
    }
    assert_eq!(send(&s, Method::POST, verify, None, check(&token, true)).await.status(), StatusCode::UNAUTHORIZED);
    for confirm in [false, false, true] {
        assert_eq!(call(&s, Method::POST, verify, Some(&sam), check(&token, confirm)).await.1["address"], first);
    }
    assert_eq!(call(&s, Method::POST, verify, Some(&sam), check(&token, true)).await.1, json!({"address":null}));
    for action in ["discard", "remove"] {
        let (_, changing) = call(&s, Method::POST, path, Some(&sam), change("set", next)).await;
        assert_eq!(changing["verified"], first);
        assert_eq!(changing["pending"], next);
        let expired = s.accounts.verification(viewer.account, next).await.unwrap().unwrap();
        s.clock.advance(Duration::from_secs(86400));
        assert!(s.accounts.verify_email(&viewer, &expired.token, true).await.unwrap().is_none());
        assert!(s.accounts.email(&viewer).await.unwrap().expired);
        let failed = s.accounts.verification(viewer.account, next).await.unwrap().unwrap();
        let token = failed.token.clone();
        s.accounts.delivery_failed(viewer.account, failed, false).await.unwrap();
        assert!(s.accounts.email(&viewer).await.unwrap().failed);
        // Nothing before it still worked, so it does, should it have gone out.
        assert_eq!(s.accounts.verify_email(&viewer, &token, false).await.unwrap().as_deref(), Some(next));
        assert!(s.accounts.verify_email(&viewer, &expired.token, false).await.unwrap().is_none());
        // One that may have gone out after all works if it did.
        let unsure = s.accounts.verification(viewer.account, next).await.unwrap().unwrap();
        let token = unsure.token.clone();
        s.accounts.delivery_failed(viewer.account, unsure, true).await.unwrap();
        assert!(s.accounts.email(&viewer).await.unwrap().failed);
        assert_eq!(s.accounts.verify_email(&viewer, &token, false).await.unwrap().as_deref(), Some(next));
        let link = s.accounts.verification(viewer.account, next).await.unwrap().unwrap();
        let (_, result) = call(&s, Method::POST, path, Some(&sam), change(action, "")).await;
        assert_eq!(result["verified"].as_str(), (action == "discard").then_some(first));
        assert!(result["pending"].is_null());
        assert!(s.accounts.verify_email(&viewer, &link.token, true).await.unwrap().is_none());
    }
}

#[tokio::test]
async fn a_browser_is_recognized_after_sign_out_but_not_after_ninety_days() {
    let s = server().await;
    owner(&s).await;
    let body = json!({"name":"Sam","password":PASSWORD});
    let login = "/api/v1/auth/sign-in";
    let first = send(&s, Method::POST, login, None, Some(body.clone())).await;
    let marker = first
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with("bosh_browser="))
        .unwrap();
    assert!(marker.contains("HttpOnly") && marker.contains("SameSite=Lax"));
    let marker = marker.split(';').next().unwrap();
    let token = cookie(&first);
    assert_ne!(marker, token);
    s.accounts.end_sessions(&[token.split_once('=').unwrap().1.to_owned()], None).await;
    assert_eq!(send(&s, Method::GET, "/api/v1/me", Some(marker), None).await.status(), StatusCode::UNAUTHORIZED);
    for (days, expected) in [(89, 0), (89, 0), (90, 1)] {
        s.clock.advance(Duration::from_secs(days * 86400));
        let next = send(&s, Method::POST, login, Some(marker), Some(body.clone())).await;
        assert_eq!(next.status(), StatusCode::OK);
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM notification_events WHERE kind='security' AND since>(SELECT min(created) FROM accounts)").fetch_one(s.db.read()).await.unwrap();
        assert_eq!(count, expected);
    }
}

#[tokio::test]
async fn invitation_delivery_failure_keeps_the_link_and_restricts_the_recipient() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (admin, _) = join(&s, &sam, "alex", "administrator").await;
    let path = "/api/v1/invitations";
    let bad = json!({"role":"member","email":"not an address"});
    assert_eq!(call(&s, Method::POST, path, Some(&sam), Some(bad)).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let email = "river@example.com";
    let body = json!({"role":"administrator","email":email});
    assert_eq!(call(&s, Method::POST, path, Some(&admin), Some(body.clone())).await.0, StatusCode::FORBIDDEN);
    let (status, made) = call(&s, Method::POST, path, Some(&sam), Some(body)).await;
    assert_eq!(status, StatusCode::CREATED);
    let i = &made["invitation"];
    assert_eq!(i["recipient"], email);
    assert_eq!(i["delivery"], "failed");
    assert_eq!(i["state"], "waiting");
    assert!(!made["path"].as_str().unwrap().contains('#'));
    let code = &made["code"];
    let preview = format!("/api/v1/auth/invitations/{}", code.as_str().unwrap());
    assert!(!call(&s, Method::GET, &preview, None, None).await.1.to_string().contains(email));
    assert!(!call(&s, Method::GET, path, Some(&admin), None).await.1.to_string().contains(email));
    let retry = format!("{path}/{}/retry", id(i));
    let request = json!({"code":code});
    assert_eq!(call(&s, Method::POST, &retry, Some(&admin), Some(request.clone())).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(&s, Method::POST, &retry, Some(&sam), Some(request)).await.1, "failed");
    let accept = json!({"name":"river","password":OTHER,"code":code,"email":""});
    let response = send(&s, Method::POST, "/api/v1/auth/invitations/accept", None, Some(accept)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let (_, saved) = call(&s, Method::GET, "/api/v1/account/email", Some(&cookie(&response)), None).await;
    assert!(saved["pending"].is_null());
    assert!(!call(&s, Method::GET, path, Some(&sam), None).await.1.to_string().contains(email));
}

#[tokio::test]
async fn expired_invitation_addresses_are_hidden_before_cleanup_and_deleted_afterward() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let path = "/api/v1/invitations";
    let body = json!({"role":"member","email":"river@example.com","days":1});
    let (_, made) = call(&s, Method::POST, path, Some(&sam), Some(body)).await;
    let retry = format!("{path}/{}/retry", id(&made["invitation"]));
    s.clock.advance(Duration::from_secs(25 * 3600));
    let request = json!({"code":made["code"]});
    assert_eq!(call(&s, Method::POST, &retry, Some(&sam), Some(request.clone())).await.0, StatusCode::FORBIDDEN);
    call(&s, Method::POST, "/api/v1/auth/confirm", Some(&sam), Some(json!({"password":PASSWORD}))).await;
    let (_, list) = call(&s, Method::GET, path, Some(&sam), None).await;
    assert_eq!(list[0]["state"], "expired");
    assert!(list[0].get("recipient").is_none());
    assert_eq!(call(&s, Method::POST, &retry, Some(&sam), Some(request)).await.0, StatusCode::NOT_FOUND);
    s.accounts.forget_expired_recipients().await.unwrap();
    let left: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM invitations WHERE recipient IS NOT NULL OR prefill_hash IS NOT NULL")
            .fetch_one(s.db.read())
            .await
            .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn notifier_access_and_origin_changes_cancel_old_deliveries() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (alex, _) = join(&s, &sam, "Alex", "member").await;
    let policy = "/api/v1/server/notifications";
    let personal = "/api/v1/notifications/destinations";
    let mut settings = json!({"service":"ntfy","audience":"everyone","origin":"https://127.0.0.1:19443"});
    assert_eq!(
        send(&s, Method::PUT, policy, Some(&alex), Some(settings.clone())).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&s, Method::PUT, policy, Some(&sam), Some(settings.clone())).await.status(),
        StatusCode::NO_CONTENT
    );
    let views = call(&s, Method::GET, personal, Some(&alex), None).await.1;
    assert_eq!(views[0]["origin"], "https://127.0.0.1:19443/");
    let mut target = json!({"service":"ntfy","revision":views[0]["revision"],"action":"save","target":{"destination":"test-topic","token":"never-return"}});
    assert_eq!(
        send(&s, Method::POST, personal, Some(&alex), Some(target.clone())).await.status(),
        StatusCode::NO_CONTENT
    );
    let saved = call(&s, Method::GET, personal, Some(&alex), None).await.1;
    assert_eq!(saved[0]["connected"], true);
    assert!(!saved.to_string().contains("never-return"));
    assert!(!saved.to_string().contains("test-topic"));
    assert_eq!(
        send(&s, Method::POST, "/api/v1/notifications/test", Some(&alex), None).await.status(),
        StatusCode::NO_CONTENT
    );
    let queued = || sqlx::query_scalar::<_, i64>("SELECT count(*) FROM notification_outbox").fetch_one(s.db.read());
    assert_eq!(queued().await.unwrap(), 1);
    settings["revision"] = views[0]["revision"].clone();
    settings["audience"] = json!("admins");
    assert_eq!(
        send(&s, Method::PUT, policy, Some(&sam), Some(settings.clone())).await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(queued().await.unwrap(), 0);
    let paused = call(&s, Method::GET, personal, Some(&alex), None).await.1;
    assert_eq!(paused[0]["paused"], true);
    assert!(paused[0]["origin"].is_null());
    target["revision"] = paused[0]["revision"].clone();
    assert_eq!(
        send(&s, Method::POST, personal, Some(&alex), Some(target.clone())).await.status(),
        StatusCode::BAD_REQUEST
    );
    let mut test = target.clone();
    test["action"] = json!("test");
    assert_eq!(send(&s, Method::POST, personal, Some(&alex), Some(test)).await.status(), StatusCode::BAD_REQUEST);
    settings["revision"] = paused[0]["revision"].clone();
    settings["origin"] = json!("https://127.0.0.1:19444");
    settings["audience"] = json!("everyone");
    assert_eq!(
        send(&s, Method::PUT, policy, Some(&sam), Some(settings.clone())).await.status(),
        StatusCode::BAD_REQUEST
    );
    settings["confirm"] = json!(true);
    assert_eq!(send(&s, Method::PUT, policy, Some(&sam), Some(settings)).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(call(&s, Method::GET, personal, Some(&alex), None).await.1[0]["connected"], false);
    assert_eq!(
        send(&s, Method::POST, personal, Some(&alex), Some(target.clone())).await.status(),
        StatusCode::BAD_REQUEST
    );
    target["action"] = json!("remove");
    target["target"] = json!(null);
    assert_eq!(send(&s, Method::POST, personal, Some(&alex), Some(target)).await.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn security_uses_only_verified_mail_and_never_the_shared_or_personal_topic() {
    use notifications::inbox::{Channels, Incoming};
    let s = server().await;
    let (sam, id) = owner(&s).await;
    let profile = Uuid::parse_str(&id).unwrap();
    let uri = "/api/v1/notifications/destinations";
    let policy = "/api/v1/server/notifications";
    let email = json!({"service":"email","audience":"everyone"});
    assert_eq!(send(&s, Method::PUT, policy, Some(&sam), Some(email)).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(call(&s, Method::GET, uri, Some(&sam), None).await.1, json!([]));
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO account_email(account_id,verified,pending) SELECT account_id,'first@example.org','next@example.org' FROM profiles WHERE id=?1")
        .bind(profile).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO connections(id,integration,name,roles,config,created,updated) VALUES(randomblob(16),'smtp','smtp','[]','{}',1,1),(randomblob(16),'ntfy','ntfy','[]','{\"audience\":\"everyone\"}',1,1)").execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO notification_targets(service,profile,nonce,sealed) VALUES('ntfy',?1,x'00',x'00'),('ntfy',NULL,x'00',x'00')").bind(profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let views = call(&s, Method::GET, uri, Some(&sam), None).await.1;
    assert!(views.to_string().contains("first@example.org"));
    assert!(!views.to_string().contains("next@example.org"));
    let event = Incoming {
        profile,
        kind: "security".into(),
        subject: None,
        detail: "password".into(),
        seq: 0,
        first: 1,
        since: 1,
        amount: 1,
        restored: false,
    };
    event.record(&s.db, 1, Channels::defaults("test")).await.unwrap();
    let due = notifications::delivery::due(&s.db, 1).await.unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].service, "email");
    assert!(!due[0].shared);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM connections WHERE integration='smtp'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert!(notifications::delivery::due(&s.db, 1).await.unwrap().is_empty());
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT verified FROM account_email").fetch_one(s.db.read()).await.unwrap(),
        "first@example.org"
    );
}

#[tokio::test]
async fn emails_go_through_the_mail_server_the_environment_sets_until_it_doesnt() {
    use notifications::{
        delivery,
        inbox::{Channels, Incoming},
        routes,
    };
    let s = server().await;
    let (sam, id) = owner(&s).await;
    let profile = Uuid::parse_str(&id).unwrap();
    let policy = "/api/v1/server/notifications";
    let everyone = json!({"service":"email","audience":"everyone"});
    assert_eq!(send(&s, Method::PUT, policy, Some(&sam), Some(everyone)).await.status(), StatusCode::NO_CONTENT);
    let run = async |sql: &'static str| {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    run("INSERT INTO account_email(account_id,verified) SELECT account_id,'sam@example.org' FROM profiles").await;
    let queue = async || {
        let event = Incoming {
            profile,
            kind: "security".into(),
            subject: None,
            detail: "password".into(),
            seq: 0,
            first: 1,
            since: 1,
            amount: 1,
            restored: false,
        };
        event.record(&s.db, 1, Channels::defaults("test")).await.unwrap();
    };
    let waiting = async || delivery::due(&s.db, i64::MAX).await.unwrap().len();
    let through = async || {
        routes::resolve(&s.db, &s.connections, Some(profile), "email", None).await.unwrap().map(|route| route.id)
    };
    queue().await;
    assert_eq!((through().await, waiting().await), (None, 0), "no mail server");

    routes::mail_server(&s.db, Some(smtp::CONFIGURED)).await.unwrap();
    queue().await;
    assert_eq!((through().await, waiting().await), (Some(smtp::CONFIGURED), 1));
    assert_eq!(call(&s, Method::GET, policy, Some(&sam), None).await.1[0]["configured"], true);
    routes::mail_server(&s.db, Some(smtp::CONFIGURED)).await.unwrap();
    assert_eq!(waiting().await, 1, "still set at the next start");

    run("INSERT INTO connections(id,integration,name,roles,config,created,updated) VALUES(x'00000000000000000000000000000009','smtp','smtp','[]','{}',1,1)").await;
    assert_eq!(through().await, Some(smtp::CONFIGURED), "before the one saved");
    run("INSERT INTO notification_failures(kind,subject,since,told) SELECT 'connection_unhealthy',configured,1,1 FROM notification_mail").await;
    routes::mail_server(&s.db, None).await.unwrap();
    assert_eq!((through().await, waiting().await), (Some(Uuid::from_u128(9)), 1), "then through the one saved");
    let told = notifications::alerts::told(&s.db, "connection_unhealthy", smtp::CONFIGURED).await.unwrap();
    assert_eq!(told, None, "its outage is over with it");

    run("INSERT INTO notification_failures(kind,subject,since,told) SELECT 'connection_unhealthy',id,1,1 FROM connections").await;
    routes::mail_server(&s.db, Some(smtp::CONFIGURED)).await.unwrap();
    let told = notifications::alerts::told(&s.db, "connection_unhealthy", Uuid::from_u128(9)).await.unwrap();
    assert_eq!(told, None, "nor does the saved one's go on once it's stood in for");
    run("DELETE FROM connections").await;
    run("DELETE FROM notification_outbox").await;
    queue().await;
    assert_eq!(waiting().await, 1);
    routes::mail_server(&s.db, None).await.unwrap();
    assert_eq!((through().await, waiting().await), (None, 0), "as when one saved is disconnected");
}

#[tokio::test]
async fn notifier_retries_finish_on_the_original_channel_and_mark_the_story() {
    use notifications::{
        delivery::{self, Outcome},
        inbox::{Channels, Incoming},
        routes,
    };
    let s = server().await;
    let (sam, id) = owner(&s).await;
    let profile = Uuid::parse_str(&id).unwrap();
    let policy = "/api/v1/server/notifications";
    let personal = "/api/v1/notifications/destinations";
    let settings = json!({"service":"discord","audience":"admins"});
    assert_eq!(send(&s, Method::PUT, policy, Some(&sam), Some(settings)).await.status(), StatusCode::NO_CONTENT);
    let view = call(&s, Method::GET, personal, Some(&sam), None).await.1;
    let target = json!({"service":"discord","revision":view[0]["revision"],"action":"save","target":{"destination":"https://discord.com/api/webhooks/1/example"}});
    assert_eq!(send(&s, Method::POST, personal, Some(&sam), Some(target)).await.status(), StatusCode::NO_CONTENT);
    let event = Incoming {
        profile,
        kind: "test".into(),
        subject: None,
        detail: String::new(),
        seq: 0,
        first: 1,
        since: 1,
        amount: 1,
        restored: false,
    };
    event.record(&s.db, 1, Channels::defaults("test")).await.unwrap();
    for attempt in 0..3 {
        let now = 1 + attempt * 1200000;
        let pending = delivery::due(&s.db, now).await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].service, "discord");
        assert_eq!(pending[0].tries, attempt);
        assert_eq!(pending[0].finish(&s.db, now, Outcome::Failed).await.unwrap(), attempt == 2);
        assert!(delivery::due(&s.db, now + 1199999).await.unwrap().is_empty());
    }
    assert!(delivery::due(&s.db, 3600001).await.unwrap().is_empty());
    let history = notifications::inbox::history(&s.db, profile, 3600001).await.unwrap();
    assert_eq!(history[0].failed, 8);
    let marked = async || call(&s, Method::GET, personal, Some(&sam), None).await.1[0]["failed"].clone();
    assert_eq!(marked().await, true);
    routes::works(&s.db, "discord", Some(profile)).await.unwrap();
    assert_eq!(marked().await, false, "a test reached it since");
}

#[tokio::test]
async fn what_waited_for_a_summary_before_a_restore_shows_only_in_bosh() {
    use notifications::{
        delivery,
        inbox::{self, Channels},
    };
    let s = server().await;
    let (sam, id) = owner(&s).await;
    let profile = Uuid::parse_str(&id).unwrap();
    let settings = json!({"service":"discord","audience":"admins"});
    let policy = "/api/v1/server/notifications";
    assert_eq!(send(&s, Method::PUT, policy, Some(&sam), Some(settings)).await.status(), StatusCode::NO_CONTENT);
    let personal = "/api/v1/notifications/destinations";
    let revision = call(&s, Method::GET, personal, Some(&sam), None).await.1[0]["revision"].clone();
    let target = json!({"service":"discord","revision":revision,"action":"save","target":{"destination":"https://discord.com/api/webhooks/1/key"}});
    assert_eq!(send(&s, Method::POST, personal, Some(&sam), Some(target)).await.status(), StatusCode::NO_CONTENT);

    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM notification_events").execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO restored_backups (made, kind) VALUES (100, 'daily')").execute(&mut *tx).await.unwrap();
    for (kind, since) in [("invitation_used", 50), ("invitation_used", 100), ("move_finished", 50)] {
        sqlx::query("INSERT INTO notification_events (profile, kind, since) VALUES (?1, ?2, ?3)")
            .bind(profile)
            .bind(kind)
            .bind(since)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let channels = Channels { discord: true, ..Channels::defaults("invitation_used") };
    let told = async || {
        for event in inbox::pending(&s.db, 200).await.unwrap() {
            event.record(&s.db, 200, channels).await.unwrap();
        }
        let mut kinds: Vec<_> =
            delivery::due(&s.db, 200).await.unwrap().into_iter().map(|d| (d.story.kind, d.story.amount)).collect();
        kinds.sort();
        kinds
    };
    assert_eq!(told().await, [("move_finished".to_owned(), 1)], "only what no summary holds goes out");
    let summary = async || {
        let history = inbox::history(&s.db, profile, 200).await.unwrap();
        history.into_iter().find(|story| story.kind == "summary").unwrap().amount
    };
    assert_eq!(summary().await, 2);

    // Used again since the restore, beside what it brought back.
    let mut tx = s.db.write().await.unwrap();
    for since in [60, 101] {
        sqlx::query("INSERT INTO notification_events (profile, kind, since) VALUES (?1, 'invitation_used', ?2)")
            .bind(profile)
            .bind(since)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    assert_eq!(told().await, [("move_finished".to_owned(), 1), ("summary".to_owned(), 1)]);
    assert_eq!(summary().await, 4, "Bosh's own list has them all");
}

#[tokio::test]
async fn a_delivery_kept_back_by_a_limit_or_a_new_destination_still_goes() {
    use notifications::{
        delivery::{self, Outcome},
        inbox::{Channels, Incoming},
    };
    let s = server().await;
    let (sam, id) = owner(&s).await;
    let profile = Uuid::parse_str(&id).unwrap();
    let personal = "/api/v1/notifications/destinations";
    let settings = json!({"service":"discord","audience":"admins"});
    let policy = "/api/v1/server/notifications";
    assert_eq!(send(&s, Method::PUT, policy, Some(&sam), Some(settings)).await.status(), StatusCode::NO_CONTENT);
    let revision = call(&s, Method::GET, personal, Some(&sam), None).await.1[0]["revision"].clone();
    let save = async |key: &str| {
        let target = json!({"service":"discord","revision":revision,"action":"save","target":{"destination":format!("https://discord.com/api/webhooks/1/{key}")}});
        assert_eq!(send(&s, Method::POST, personal, Some(&sam), Some(target)).await.status(), StatusCode::NO_CONTENT);
    };
    save("first").await;
    // A day's summary: a story of its own for each channel.
    let channels = Channels { discord: true, email: false, push: false, ..Channels::defaults("scan_problems") };
    let event = |kind: &str| Incoming {
        profile,
        kind: kind.into(),
        subject: None,
        detail: String::new(),
        seq: 0,
        first: 1,
        since: 1,
        amount: 1,
        restored: false,
    };
    event("scan_problems").record(&s.db, 1, channels).await.unwrap();
    let mut now = 1;
    for _ in 0..5 {
        let due = delivery::due(&s.db, now).await.unwrap();
        assert_eq!((due.len(), due[0].tries), (1, 0), "a limit spends no try");
        assert!(!due[0].finish(&s.db, now, Outcome::Later(Duration::from_secs(60))).await.unwrap());
        assert!(delivery::due(&s.db, now + 59_999).await.unwrap().is_empty());
        now += 60_000;
    }
    for _ in 0..2 {
        let due = delivery::due(&s.db, i64::MAX).await.unwrap();
        assert!(!due[0].finish(&s.db, now, Outcome::Failed).await.unwrap());
    }
    let stale = delivery::due(&s.db, i64::MAX).await.unwrap().remove(0);
    assert_eq!(stale.tries, 2);
    save("second").await;
    let due = delivery::due(&s.db, now).await.unwrap();
    assert_eq!((due.len(), due[0].tries), (1, 0), "a new webhook gets what waited for the old one");
    assert!(!stale.finish(&s.db, now, Outcome::Failed).await.unwrap(), "its first try, not the old one's third");
    assert!(due[0].held, "those kept back go together");
    assert!(due[0].finish(&s.db, now, Outcome::GivenUp).await.unwrap());
    assert!(delivery::due(&s.db, i64::MAX).await.unwrap().is_empty());
    let history = notifications::inbox::history(&s.db, profile, now).await.unwrap();
    assert_eq!((history.len(), history[0].failed), (1, 8), "marked on the summary people see");
}

#[tokio::test]
async fn an_email_past_the_days_limit_waits_without_using_up_other_sends() {
    use integrations::Integration as _;
    use notifications::{
        delivery,
        inbox::{Channels, Incoming},
        routes,
    };
    let s = server().await;
    let (sam, id) = owner(&s).await;
    let profile = Uuid::parse_str(&id).unwrap();
    // Nothing listens there: a send that got that far would fail.
    let settings = json!({"host":"127.0.0.1","port":1,"encryption":"TLS","from":"library@example.com","username":"user","password":"pass"});
    let mail = s.connections.store().create(&smtp::Smtp, "smtp", smtp::Smtp.roles(), settings).await.unwrap();
    s.connections.open(mail.id).await.unwrap();
    let everyone = json!({"service":"email","audience":"everyone"});
    let policy = "/api/v1/server/notifications";
    assert_eq!(send(&s, Method::PUT, policy, Some(&sam), Some(everyone)).await.status(), StatusCode::NO_CONTENT);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO account_email(account_id,verified) SELECT account_id,'sam@example.org' FROM profiles WHERE id=?1",
    )
    .bind(profile)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let now = 1_795_000_000_000;
    for _ in 0..50 {
        assert!(routes::reserve_email(&s.db, "sam@example.org", now, false).await.unwrap());
    }
    let event = Incoming {
        profile,
        kind: "security".into(),
        subject: None,
        detail: "password_changed".into(),
        seq: 0,
        first: now,
        since: now,
        amount: 1,
        restored: false,
    };
    event.record(&s.db, now, Channels::defaults("security")).await.unwrap();
    let sends = || sqlx::query_scalar::<_, i64>("SELECT count(*) FROM notification_sends").fetch_one(s.db.read());
    s.api.notify().await.unwrap();
    let waiting = delivery::due(&s.db, i64::MAX).await.unwrap();
    assert!(!waiting.is_empty() && waiting.iter().all(|d| d.tries == 0 && d.held));
    assert!(delivery::due(&s.db, now + 60_000).await.unwrap().is_empty());
    assert_eq!(sends().await.unwrap(), 0, "it never went, so other channels keep their sends");
    s.clock.advance(Duration::from_secs(86_400));
    s.api.notify().await.unwrap();
    let waiting = delivery::due(&s.db, i64::MAX).await.unwrap();
    assert!(waiting.iter().all(|d| d.tries == 1), "tried once there's room");
    assert_eq!(sends().await.unwrap(), i64::try_from(waiting.len()).unwrap());
}

#[tokio::test]
async fn test_emails_dont_use_up_an_addresss_alerts() {
    use notifications::routes::reserve_email;
    let s = server().await;
    let reserve = async |test| reserve_email(&s.db, "sam@example.org", 1, test).await.unwrap();
    for _ in 0..50 {
        assert!(reserve(true).await);
    }
    assert!(!reserve(true).await);
    for _ in 0..50 {
        assert!(reserve(false).await);
    }
    assert!(!reserve(false).await);
}
