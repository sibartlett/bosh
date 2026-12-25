//! Two-step sign-in and password sign-in through the API, as the web
//! client uses them: the sign-in that waits for its second step in a
//! cookie of its own, requiring it of everyone (the sign-out, and setting
//! it up before anything else), a provider's sign-in without its own
//! second step, and password sign-in turned off but for the owner at home.

#![allow(clippy::unwrap_used)]

use accounts::invitations::NewInvitation;
use accounts::two_step::{base32_decode, code_at};
use accounts::{InvitationLimits, Role};
use axum::http::{Method, StatusCode, header};
use axum::response::Response;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::sso::{NOW, PASSWORD, Setup, cookies, json, location, send, setup, web_request};

/// The password of whoever joins with [`accept`].
pub(crate) const JOS: &str = "jo's own long password";

/// A request as the web client sends it, from `peer`.
async fn send_from(
    s: &Setup,
    method: Method,
    uri: &str,
    cookies: &[&str],
    body: Option<Value>,
    peer: &str,
) -> Response {
    let mut request = web_request(method, uri, cookies, body);
    let peer: std::net::SocketAddr = format!("{peer}:50000").parse().unwrap();
    request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
    s.api.router().oneshot(request).await.unwrap()
}

/// `s` with the server's home network known: 192.168.1.0/24.
async fn with_home(mut s: Setup) -> Setup {
    let db = db::Db::open(&s.dir.path().join("bosh.db")).await.unwrap();
    let context = context::Context::new(
        std::sync::Arc::new(context::ManualClock::at_unix_secs(NOW)),
        std::sync::Arc::new(context::SeededRandom::new(5)),
    );
    // Nowhere to download from: places stay off, which home doesn't need.
    let http = integrations::OutsideClient::new(
        context.clone(),
        integrations::Reach::Public,
        integrations::Budget::new(context.clone(), integrations::Limits::default()),
        integrations::Redactor::default(),
    )
    .unwrap();
    let home = places::Home {
        subnets: vec![places::Subnet { address: "192.168.1.10".parse().unwrap(), prefix: 24 }],
        own: vec!["192.168.1.10".parse().unwrap()],
        ..places::Home::default()
    };
    let options = places::Options { home: Some(home), ..places::Options::new(s.dir.path().join("places")) };
    let places = places::Places::new(context, db, http, options);
    places.load().await.unwrap();
    s.api = s.api.with(|api| api.with_places(places));
    s
}

/// `s` reached from the internet, through a reverse proxy.
async fn on_the_internet(mut s: Setup) -> Setup {
    let db = db::Db::open(&s.dir.path().join("bosh.db")).await.unwrap();
    let context = context::Context::new(
        std::sync::Arc::new(context::ManualClock::at_unix_secs(NOW)),
        std::sync::Arc::new(context::SeededRandom::new(6)),
    );
    let signer = away::Signer::from_seed(&[9; 32]).unwrap();
    let address = away::Address { way: away::Way::Proxy, name: Some("bosh.example.com".to_owned()) };
    let away = away::Away::with_configured(db, context, signer, Some(address)).await.unwrap().0;
    s.api = s.api.with(|api| api.with_away(Some(away)));
    s
}

/// The cookie named `name` a response sets, as sent back.
pub(crate) fn named(response: &Response, name: &str) -> Option<String> {
    cookies(response).into_iter().find(|c| c.starts_with(&format!("{name}=")))
}

/// Turns two-step on for the session `cookie` opens, which signed in just
/// now: the recovery codes.
pub(crate) async fn turn_on(s: &Setup, cookie: &str) -> Vec<String> {
    let begun = send(&s.api, Method::POST, "/api/v1/account/two-step/app", &[cookie], Some(json!({}))).await;
    assert_eq!(begun.status(), StatusCode::OK);
    let begun = json(begun).await;
    let secret = base32_decode(begun["secret"].as_str().unwrap()).unwrap();
    assert!(begun["uri"].as_str().unwrap().starts_with("otpauth://totp/"));
    let code = code_at(&secret, i64::try_from(NOW).unwrap());
    let body = json!({ "code": code });
    let finished = send(&s.api, Method::PUT, "/api/v1/account/two-step/app", &[cookie], Some(body)).await;
    assert_eq!(finished.status(), StatusCode::OK);
    let codes = json(finished).await["recovery_codes"].as_array().unwrap().clone();
    codes.into_iter().map(|c| c.as_str().unwrap().to_owned()).collect()
}

/// Signs in with a password in the browser that holds `cookies`.
pub(crate) async fn sign_in(s: &Setup, cookies: &[&str], name: &str, password: &str) -> Response {
    let body = json!({ "name": name, "password": password });
    send(&s.api, Method::POST, "/api/v1/auth/sign-in", cookies, Some(body)).await
}

/// An invitation's code, made by the owner, whose session `owner` is.
pub(crate) async fn invitation(s: &Setup, owner: &str) -> String {
    let viewer = s.accounts.session(owner.split_once('=').unwrap().1).await.unwrap().unwrap();
    let limits = InvitationLimits::default();
    let new = NewInvitation { note: String::new(), role: Role::Member, home: false, limits, days: 7 };
    s.accounts.make_invitation(&viewer, new).await.unwrap().1.expose().to_owned()
}

/// Accepts an invitation as `name`, in the browser that holds `cookies`.
pub(crate) async fn accept(s: &Setup, owner: &str, cookies: &[&str], name: &str) -> Response {
    let body = json!({ "code": invitation(s, owner).await, "name": name, "password": JOS });
    send(&s.api, Method::POST, "/api/v1/auth/invitations/accept", cookies, Some(body)).await
}

/// Two-step sign-in is offered to an administrator reached from the
/// internet who can set it up: not one whose account has no password, who
/// signs in through a provider.
#[tokio::test]
async fn two_step_is_offered_to_an_administrator_with_a_password() {
    let s = on_the_internet(setup().await).await;
    let (owner, _) = s.owner_with_provider().await;
    let offered = async || {
        json(send(&s.api, Method::GET, "/api/v1/me", &[&owner], None).await).await["account"]["two_step_offer"].clone()
    };
    assert_eq!(offered().await, true);
    let db = db::Db::open(&s.dir.path().join("bosh.db")).await.unwrap();
    let password = async |set: &'static str| {
        let mut tx = db.write().await.unwrap();
        sqlx::query(set).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    password("UPDATE accounts SET password_hash = NULL").await;
    assert_eq!(offered().await, false, "nothing to set it up with");
    let begun = send(&s.api, Method::POST, "/api/v1/account/two-step/app", &[&owner], Some(json!({}))).await;
    assert_eq!(begun.status(), StatusCode::CONFLICT, "as setting it up says");
}

#[tokio::test]
async fn a_password_sign_in_waits_for_its_second_step_in_a_cookie_of_its_own() {
    let s = setup().await;
    let (owner, _) = s.owner_with_provider().await;
    let codes = turn_on(&s, &owner).await;
    assert_eq!(codes.len(), 10);
    let me = json(send(&s.api, Method::GET, "/api/v1/me", &[&owner], None).await).await;
    assert_eq!(me["account"]["second_step"], true);
    assert_eq!(me["account"]["two_step_offer"], false, "no away address yet");

    let due = sign_in(&s, &[], "Sam", PASSWORD).await;
    assert_eq!(due.status(), StatusCode::UNAUTHORIZED);
    let set: Vec<String> =
        due.headers().get_all(header::SET_COOKIE).iter().map(|v| v.to_str().unwrap().into()).collect();
    assert!(set.iter().all(|c| !c.starts_with("__Host-bosh_session=")), "no session yet: {set:?}");
    assert!(set.iter().any(|c| c.starts_with("__Host-bosh_two_step=") && c.contains("HttpOnly")), "{set:?}");
    let ticket = named(&due, "__Host-bosh_two_step").unwrap();
    let due = json(due).await;
    assert_eq!(due["code"], "two_step");
    assert_eq!(due["details"]["ways"], json!(["totp", "recovery"]));

    let asked = json(send(&s.api, Method::GET, "/api/v1/auth/two-step", &[&ticket], None).await).await;
    assert_eq!(asked["ways"], json!(["totp", "recovery"]));
    let wrong =
        send(&s.api, Method::POST, "/api/v1/auth/two-step", &[&ticket], Some(json!({ "code": "000000" }))).await;
    assert_eq!(wrong.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let wrong = json(wrong).await;
    assert_eq!((wrong["code"].as_str(), wrong["details"]["reason"].as_str()), (Some("wrong_code"), Some("wrong")));

    let body = json!({ "code": codes[0] });
    let taken = send(&s.api, Method::POST, "/api/v1/auth/two-step", &[&ticket], Some(body)).await;
    assert_eq!(taken.status(), StatusCode::OK);
    let session = named(&taken, "__Host-bosh_session").unwrap();
    assert_eq!(
        named(&taken, "__Host-bosh_two_step").as_deref(),
        Some("__Host-bosh_two_step="),
        "the ticket's cookie is cleared"
    );
    let taken = json(taken).await;
    assert_eq!(taken["account"]["name"], "Sam");
    assert_eq!(taken["recovery_codes_left"], 9);
    assert_eq!(
        json(send(&s.api, Method::GET, "/api/v1/me", &[&session], None).await).await["profile"]["role"],
        "owner"
    );
    let again =
        send(&s.api, Method::POST, "/api/v1/auth/two-step", &[&ticket], Some(json!({ "code": codes[1] }))).await;
    assert_eq!(again.status(), StatusCode::UNAUTHORIZED, "the ticket worked once");
    assert_eq!(json(again).await["details"]["reason"], "two_step_expired");

    // Confirming asks for the second step too.
    let confirm = json!({ "password": PASSWORD });
    let needed = send(&s.api, Method::POST, "/api/v1/auth/confirm", &[&session], Some(confirm)).await;
    assert_eq!(needed.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(needed).await["details"]["reason"], "needed");
    let confirm = json!({ "password": PASSWORD, "code": codes[2] });
    let confirmed = send(&s.api, Method::POST, "/api/v1/auth/confirm", &[&session], Some(confirm)).await;
    assert_eq!(confirmed.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_provider_sign_in_without_its_own_second_step_waits_for_bosh_s() {
    let s = setup().await;
    let (owner, provider) = s.owner_with_provider().await;
    s.signs_in("subject-sam", "sam", &[]);
    let linked = s.through_provider(&provider, "link", Some(&owner)).await;
    assert_eq!(location(&linked), "/account/sign-in?sso=linked");
    let codes = turn_on(&s, &owner).await;

    let back = s.through_provider(&provider, "sign_in", None).await;
    assert_eq!(location(&back), "/sign-in?sso=two_step");
    assert!(named(&back, "__Host-bosh_session").is_none(), "no session on the provider alone");
    let ticket = named(&back, "__Host-bosh_two_step").unwrap();
    let body = json!({ "code": codes[0] });
    let taken = send(&s.api, Method::POST, "/api/v1/auth/two-step", &[&ticket], Some(body)).await;
    assert_eq!(taken.status(), StatusCode::OK);
}

#[tokio::test]
async fn requiring_two_step_signs_people_out_and_they_set_it_up_before_anything_else() {
    let s = setup().await;
    let (owner, _) = s.owner_with_provider().await;
    let joined = accept(&s, &owner, &[], "jo").await;
    assert_eq!(joined.status(), StatusCode::OK);
    let jo = named(&joined, "__Host-bosh_session").unwrap();

    let require = json!({ "two_step_required": true });
    let refused = send(&s.api, Method::PATCH, "/api/v1/sign-in/settings", &[&owner], Some(require.clone())).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(json(refused).await["details"]["reason"], "no_second_step");
    turn_on(&s, &owner).await;
    let settings = send(&s.api, Method::PATCH, "/api/v1/sign-in/settings", &[&owner], Some(require)).await;
    assert_eq!(settings.status(), StatusCode::OK);
    let settings = json(settings).await;
    assert_eq!(settings["two_step_required"], true);
    assert_eq!(settings["with_second_step"], 1);

    let out = send(&s.api, Method::GET, "/api/v1/me", &[&jo], None).await;
    assert_eq!(out.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(json(out).await["details"]["reason"], "two_step_required", "the sign-in page says why");
    let accounts = json(send(&s.api, Method::GET, "/api/v1/accounts", &[&owner], None).await).await;
    let has = |name: &str| accounts.as_array().unwrap().iter().find(|a| a["name"] == name).unwrap()["two_step"].clone();
    assert_eq!((has("Sam"), has("jo")), (json!(true), json!(false)));

    let signed_in = sign_in(&s, &[], "jo", JOS).await;
    assert_eq!(signed_in.status(), StatusCode::OK);
    let jo = named(&signed_in, "__Host-bosh_session").unwrap();
    assert_eq!(json(signed_in).await["account"]["two_step_setup_needed"], true);
    let held = send(&s.api, Method::GET, "/api/v1/account/sessions", &[&jo], None).await;
    assert_eq!(held.status(), StatusCode::FORBIDDEN);
    assert_eq!(json(held).await["details"]["reason"], "two_step_setup_needed");
    let art = send(&s.api, Method::GET, "/api/v1/server/sign-in-art", &[&jo], None).await;
    assert_eq!(art.status(), StatusCode::NO_CONTENT, "the page's backdrop is anyone's to read; none is on here");
    let own = json(send(&s.api, Method::GET, "/api/v1/account/two-step", &[&jo], None).await).await;
    assert_eq!((own["on"].as_bool(), own["required"].as_bool()), (Some(false), Some(true)));
    turn_on(&s, &jo).await;
    let open = send(&s.api, Method::GET, "/api/v1/account/sessions", &[&jo], None).await;
    assert_eq!(open.status(), StatusCode::OK);
}

#[tokio::test]
async fn with_password_sign_in_off_only_the_owners_password_signs_in_and_only_at_home() {
    let (s, _) = passwords_off().await;
    let options = |peer: &'static str| {
        let s = &s;
        async move { json(send_from(s, Method::GET, "/api/v1/auth/sign-in-options", &[], None, peer).await).await }
    };
    let away = options("203.0.113.9").await;
    assert_eq!((away["password"].as_bool(), away["owner_password"].as_bool()), (Some(false), Some(false)));
    assert_eq!(owner_home(&s, "192.168.1.5", LOCAL).await, HOME);

    let body = json!({ "name": "Sam", "password": PASSWORD });
    let away = send_from(&s, Method::POST, "/api/v1/auth/sign-in", &[], Some(body.clone()), "203.0.113.9").await;
    assert_eq!(away.status(), StatusCode::FORBIDDEN);
    assert_eq!(json(away).await["details"]["reason"], "password_sign_in_off");
    let unknown = send(&s.api, Method::POST, "/api/v1/auth/sign-in", &[], Some(body)).await;
    assert_eq!(unknown.status(), StatusCode::FORBIDDEN, "an address that isn't known isn't home");
    // Through a proxy nobody named, on the home network: everyone looks
    // home.
    assert_eq!(owner_home(&s, "192.168.1.5", &[("x-real-ip", "203.0.113.9")]).await, NOT_HOME);
    // Nor this computer: a proxy or tunnel on it brings everyone from it.
    for own in ["127.0.0.1", "192.168.1.10"] {
        assert_eq!(owner_home(&s, own, LOCAL).await, NOT_HOME, "{own}");
    }
}

/// Password sign-in is off, and `peer` asks with `headers`: whether the
/// sign-in page offers the owner's password there, and whether it signs in.
async fn owner_home(s: &Setup, peer: &str, headers: &[(&'static str, &str)]) -> (bool, StatusCode) {
    let ask = async |method, uri, body: Option<Value>| {
        let mut request = web_request(method, uri, &[], body);
        request.headers_mut().remove(header::ORIGIN);
        for (name, value) in headers {
            request.headers_mut().insert(*name, value.parse().unwrap());
        }
        let peer: std::net::SocketAddr = (peer.parse::<std::net::IpAddr>().unwrap(), 50000).into();
        request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
        s.api.router().oneshot(request).await.unwrap()
    };
    let options = json(ask(Method::GET, "/api/v1/auth/sign-in-options", None).await).await;
    let body = json!({ "name": "Sam", "password": PASSWORD });
    let signed_in = ask(Method::POST, "/api/v1/auth/sign-in", Some(body)).await;
    assert_eq!(options["home"], options["owner_password"], "the page is told the same of both");
    (options["owner_password"].as_bool().unwrap(), signed_in.status())
}

/// Bosh at its own address on the home network, as a browser there asks.
const LOCAL: &[(&str, &str)] = &[("host", "192.168.1.10:2674"), ("origin", "http://192.168.1.10:2674")];
const HOME: (bool, StatusCode) = (true, StatusCode::OK);
const NOT_HOME: (bool, StatusCode) = (false, StatusCode::FORBIDDEN);

/// A server with its home network, password sign-in off, and the proxies
/// it trusts.
async fn passwords_off() -> (Setup, proxies::Proxies) {
    let mut s = with_home(setup().await).await;
    let db = db::Db::open(&s.dir.path().join("bosh.db")).await.unwrap();
    let proxies = proxies::Proxies::kept(context::Context::system(), db).await.unwrap();
    s.api = s.api.with(|api| api.with_proxies(proxies.clone()));
    let (owner, _) = s.owner_with_provider().await;
    let off = json!({ "password_sign_in": false });
    let changed = send(&s.api, Method::PATCH, "/api/v1/sign-in/settings", &[&owner], Some(off)).await;
    assert_eq!(changed.status(), StatusCode::OK);
    assert_eq!(json(changed).await["password_sign_in"], false);
    (s, proxies)
}

#[tokio::test]
async fn the_owners_password_isnt_offered_where_https_pages_come_from() {
    let (s, _) = passwords_off().await;
    // An HTTPS page, as browsers say it: Bosh itself speaks HTTP.
    let same = ("sec-fetch-site", "same-origin");
    let pages = [
        ("192.168.1.2", [("host", "bosh.example"), ("origin", "https://bosh.example"), same]),
        ("fe80::5", [("host", "192.168.1.10"), ("referer", "https://bosh.example/sign-in"), same]),
    ];
    for (peer, page) in pages {
        assert_eq!(owner_home(&s, peer, LOCAL).await, HOME, "{peer}: nothing came from it yet");
        assert_eq!(owner_home(&s, peer, &page).await, NOT_HOME, "{peer}");
        assert_eq!(owner_home(&s, peer, LOCAL).await, NOT_HOME, "{peer}: whatever is asked from it next");
    }
    // Every other device at home still can, one that a page elsewhere sent
    // here too.
    let elsewhere = [("host", "192.168.1.10:2674"), ("origin", "https://auth.example")];
    assert_eq!(owner_home(&s, "192.168.1.5", &elsewhere).await, HOME);
}

#[tokio::test]
async fn through_a_trusted_proxy_the_owners_password_goes_by_the_whole_chain() {
    let (s, proxies) = passwords_off().await;
    proxies.add("192.168.1.2, 192.168.1.3", &[], None, 0).await.unwrap();
    // What names another client is `proxies`' to tell.
    for (chain, home) in [
        ("192.168.1.5", HOME),
        ("192.168.1.5, 192.168.1.3", HOME),
        ("203.0.113.9, 192.168.1.5", NOT_HOME),
        ("203.0.113.9", NOT_HOME),
    ] {
        let page = [
            ("host", "bosh.example"),
            ("origin", "https://bosh.example"),
            ("sec-fetch-site", "same-origin"),
            ("x-forwarded-for", chain),
        ];
        assert_eq!(owner_home(&s, "192.168.1.2", &page).await, home, "{chain}");
    }
    assert_eq!(owner_home(&s, "192.168.1.5", LOCAL).await, HOME, "that device straight");
}

#[tokio::test]
async fn a_trusted_proxy_that_gave_no_address_isnt_home_for_the_owners_password_once_removed() {
    let (s, proxies) = passwords_off().await;
    proxies.add("192.168.1.2", &[], None, 0).await.unwrap();
    // One that names its clients isn't one that gives none, whatever a
    // client says beside it.
    let own_header = [("host", "bosh.example"), ("x-forwarded-for", "192.168.1.5")];
    let named = [
        ("host", "bosh.example"),
        ("origin", "https://bosh.example"),
        ("sec-fetch-site", "same-origin"),
        ("forwarded", "for=192.168.1.5"),
        ("x-forwarded-for", "unknown"),
    ];
    assert_eq!(owner_home(&s, "192.168.1.2", &named).await, NOT_HOME);
    assert_eq!(owner_home(&s, "192.168.1.2", &own_header).await, HOME);
    // It may say what was asked for, and nothing of who asked.
    let page = [
        ("host", "bosh.example"),
        ("origin", "https://bosh.example"),
        ("sec-fetch-site", "same-origin"),
        ("x-forwarded-proto", "https"),
    ];
    assert_eq!(owner_home(&s, "192.168.1.2", &page).await, NOT_HOME, "it gives no address");
    // So a header there is the client's own, on this computer too.
    assert_eq!(owner_home(&s, "192.168.1.2", &own_header).await, NOT_HOME);
    proxies.add("127.0.0.1", &[], None, 0).await.unwrap();
    assert_eq!(owner_home(&s, "127.0.0.1", &own_header).await, HOME, "nothing says it adds none");
    assert_eq!(owner_home(&s, "127.0.0.1", &page).await, NOT_HOME);
    assert_eq!(owner_home(&s, "127.0.0.1", &own_header).await, NOT_HOME);
    proxies.remove("192.168.1.2").await.unwrap();
    assert_eq!(owner_home(&s, "192.168.1.2", LOCAL).await, NOT_HOME);
}

#[tokio::test]
async fn where_https_pages_come_from_is_known_after_a_restart() {
    let (mut s, proxies) = passwords_off().await;
    let db = db::Db::open(&s.dir.path().join("bosh.db")).await.unwrap();
    proxies.remember_https(db.clone()).await.unwrap();
    let page = [("host", "bosh.example"), ("origin", "https://bosh.example"), ("sec-fetch-site", "same-origin")];
    assert_eq!(owner_home(&s, "192.168.1.2", &page).await, NOT_HOME);
    // Waits for the writing that began.
    proxies.keep_https().await;

    let proxies = proxies::Proxies::kept(context::Context::system(), db.clone()).await.unwrap();
    proxies.remember_https(db).await.unwrap();
    s.api = s.api.with(|api| api.with_proxies(proxies));
    assert_eq!(owner_home(&s, "192.168.1.2", LOCAL).await, NOT_HOME);
    assert_eq!(owner_home(&s, "192.168.1.5", LOCAL).await, HOME);
}
