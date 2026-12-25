//! A new sign-in in a browser ends the one it replaces, as signing out
//! does (accounts.md#sessions): every way of signing a browser in, what
//! ends nothing, and signing out.

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use axum::http::{Method, StatusCode, header};
use axum::response::Response;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::soft_passkey::SoftPasskey;
use crate::sso::{ADDRESS, NOW, PASSWORD, Setup, location, send, setup, web_request};
use crate::two_step::{JOS, accept, invitation, named, sign_in, turn_on};
use crate::{passkeys, sso};

const SESSION: &str = "__Host-bosh_session";

fn token(cookie: &str) -> &str {
    cookie.split_once('=').unwrap().1
}

/// Whether the session in `cookie` is still good.
async fn holds(s: &Setup, cookie: &str) -> bool {
    s.accounts.session_untouched(token(cookie)).await.unwrap().is_some()
}

async fn post(s: &Setup, uri: &str, cookies: &[&str], body: Value) -> Response {
    send(&s.api, Method::POST, uri, cookies, Some(body)).await
}

/// The owner's sign-in from a page over plain HTTP, in the browser that
/// holds `cookies`: its cookie, the plain one.
async fn over_http(s: &Setup, cookies: &str) -> String {
    let body = json!({ "name": "Sam", "password": PASSWORD });
    let mut request = web_request(Method::POST, "/api/v1/auth/sign-in", &[cookies], Some(body));
    request.headers_mut().insert(header::ORIGIN, "http://bosh.example".parse().unwrap());
    named(&s.api.router().oneshot(request).await.unwrap(), "bosh_session").unwrap()
}

/// Signs out from a page over HTTPS in the browser that holds `cookies`:
/// signed out, both its cookies cleared.
async fn signs_out(s: &Setup, cookies: &[&str]) {
    let answer = send(&s.api, Method::POST, "/api/v1/auth/sign-out", cookies, None).await;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    let cleared: Vec<_> = answer.headers().get_all(header::SET_COOKIE).iter().map(|v| v.to_str().unwrap()).collect();
    for name in [SESSION, "bosh_session"] {
        let gone = format!("{name}=; ");
        assert!(cleared.iter().any(|c| c.starts_with(&gone) && c.contains("Max-Age=0")), "{name}: {cleared:?}");
    }
}

/// Makes the session in `cookie` one the database won't let go.
async fn cant_end(s: &Setup, cookie: &str) {
    let id = s.accounts.session_untouched(token(cookie)).await.unwrap().unwrap().session.simple().to_string();
    let mut tx = s.db.write().await.unwrap();
    let kept = format!(
        "CREATE TRIGGER kept BEFORE DELETE ON sessions WHEN lower(hex(OLD.id)) = '{id}'
         BEGIN SELECT RAISE(ABORT, 'kept'); END"
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(kept)).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

/// The provider people sign in through, as [`Setup::through_provider`] takes it.
async fn provider(s: &Setup) -> Value {
    let ways = send(&s.api, Method::GET, "/api/v1/auth/sso", &[], None).await;
    json!({ "id": sso::json(ways).await["ways"][0]["provider"] })
}

/// The cookie of the sign-in `due` leaves waiting for its second step.
fn ticket(due: &Response) -> String {
    named(due, "__Host-bosh_two_step").unwrap()
}

/// The owner's session, with passkeys set up; and Jo's, a member's.
async fn owner_and_jo(s: &Setup) -> (String, String) {
    let owner = passkeys::owner(s).await;
    let joined = accept(s, &owner, &[], "jo").await;
    assert_eq!(joined.status(), StatusCode::OK);
    (owner, named(&joined, SESSION).unwrap())
}

/// How someone signs in in a browser.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Password,
    RecoveryCode,
    PasskeyAsSecondStep,
    Passkey,
    Provider,
    ProviderThenCode,
    Invitation,
    ProvidersInvitation,
}

/// Signs in that way in the browser that holds `before`; before each step
/// that can still fail, its session holds.
async fn signs_in(s: &Setup, way: Way, owner: &str, before: &str) -> Response {
    let still = async || assert!(holds(s, before).await, "{way:?}: a sign-in under way ends nothing");
    match way {
        Way::Password => sign_in(s, &[before], "Sam", PASSWORD).await,
        Way::RecoveryCode => {
            let codes = turn_on(s, owner).await;
            let due = sign_in(s, &[before], "Sam", PASSWORD).await;
            let ticket = ticket(&due);
            still().await;
            let wrong = post(s, "/api/v1/auth/two-step", &[before, &ticket], json!({ "code": "000000" })).await;
            assert_eq!(wrong.status(), StatusCode::UNPROCESSABLE_ENTITY);
            still().await;
            post(s, "/api/v1/auth/two-step", &[before, &ticket], json!({ "code": codes[0] })).await
        }
        Way::PasskeyAsSecondStep => {
            let mut phone = SoftPasskey::at(ADDRESS);
            passkeys::add(s, owner, &mut phone, json!({ "password": PASSWORD })).await;
            turn_on(s, owner).await;
            let due = sign_in(s, &[before], "Sam", PASSWORD).await;
            let ticket = ticket(&due);
            let options = post(s, "/api/v1/auth/two-step/passkey", &[before, &ticket], json!({})).await;
            let answer = phone.get(&sso::json(options).await);
            still().await;
            post(s, "/api/v1/auth/two-step", &[before, &ticket], json!({ "passkey": answer })).await
        }
        Way::Passkey => {
            let mut phone = SoftPasskey::at(ADDRESS);
            passkeys::add(s, owner, &mut phone, json!({ "password": PASSWORD })).await;
            let challenge = sso::json(post(s, "/api/v1/auth/passkey/challenge", &[before], json!({})).await).await;
            let answer = phone.get(&challenge["options"]);
            still().await;
            post(s, "/api/v1/auth/passkey", &[before], json!({ "id": challenge["id"], "credential": answer })).await
        }
        Way::Provider | Way::ProviderThenCode => {
            let provider = provider(s).await;
            s.signs_in("subject-sam", "sam", &[]);
            let linked = s.through_provider(&provider, "link", Some(owner)).await;
            assert_eq!(location(&linked), "/account/sign-in?sso=linked");
            if way == Way::Provider {
                return s.through_provider(&provider, "sign_in", Some(before)).await;
            }
            let codes = turn_on(s, owner).await;
            let due = s.through_provider(&provider, "sign_in", Some(before)).await;
            assert_eq!(location(&due), "/sign-in?sso=two_step");
            let ticket = ticket(&due);
            still().await;
            post(s, "/api/v1/auth/two-step", &[before, &ticket], json!({ "code": codes[0] })).await
        }
        Way::Invitation => accept(s, owner, &[before], "robin").await,
        Way::ProvidersInvitation => {
            s.signs_in("subject-robin", "robin", &[]);
            let code = invitation(s, owner).await;
            let body = json!({ "provider": provider(s).await["id"], "purpose": "invitation", "invitation": code });
            let back = s.through_provider_with(body, Some(before)).await;
            let flow = named(&back, "__Host-bosh_sso").unwrap();
            let refused = post(s, "/api/v1/auth/sso/join", &[before, &flow], json!({ "name": "jo" })).await;
            assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY, "the name is taken");
            still().await;
            post(s, "/api/v1/auth/sso/join", &[before, &flow], json!({ "name": "robin" })).await
        }
    }
}

#[tokio::test]
async fn a_new_sign_in_in_a_browser_ends_the_one_it_replaces() {
    use Way::*;
    for way in [
        Password,
        RecoveryCode,
        PasskeyAsSecondStep,
        Passkey,
        Provider,
        ProviderThenCode,
        Invitation,
        ProvidersInvitation,
    ] {
        let s = setup().await;
        let (owner, before) = owner_and_jo(&s).await;
        let elsewhere = named(&sign_in(&s, &[], "jo", JOS).await, SESSION).unwrap();
        let answer = signs_in(&s, way, &owner, &before).await;
        let now = named(&answer, SESSION).unwrap_or_else(|| panic!("{way:?}: {}", answer.status()));
        assert!(!holds(&s, &before).await, "{way:?}: the one before ended");
        assert!(holds(&s, &now).await, "{way:?}: the new one is good");
        assert!(holds(&s, &elsewhere).await && holds(&s, &owner).await, "{way:?}: other browsers stay signed in");
    }
}

#[tokio::test]
async fn what_isnt_a_new_sign_in_ends_nothing() {
    let s = setup().await;
    let (owner, jo) = owner_and_jo(&s).await;
    let wrong = sign_in(&s, &[&jo], "Sam", "not the password").await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    assert!(holds(&s, &jo).await, "a wrong password");

    let provider = provider(&s).await;
    s.signs_in("subject-nobody", "nobody", &[]);
    let refused = s.through_provider(&provider, "sign_in", Some(&jo)).await;
    assert_eq!(location(&refused), "/sign-in?sso=not_linked");
    assert!(holds(&s, &jo).await, "a provider's sign-in refused");

    // In its own session: linking, a try and confirming through the
    // provider, confirming with the password and with a passkey, and
    // another profile chosen.
    s.signs_in("subject-sam", "sam", &[]);
    for (purpose, went) in [("link", "linked"), ("try", "tried"), ("confirm", "confirmed")] {
        let back = s.through_provider(&provider, purpose, Some(&owner)).await;
        assert!(location(&back).ends_with(&format!("sso={went}")), "{}", location(&back));
        assert!(named(&back, SESSION).is_none());
    }
    let confirmed = post(&s, "/api/v1/auth/confirm", &[&owner], json!({ "password": PASSWORD })).await;
    assert_eq!(confirmed.status(), StatusCode::NO_CONTENT);
    let mut phone = SoftPasskey::at(ADDRESS);
    passkeys::add(&s, &owner, &mut phone, json!({ "password": PASSWORD })).await;
    let answer = passkeys::own_answer(&s, &owner, &mut phone).await;
    let confirmed = post(&s, "/api/v1/auth/confirm", &[&owner], json!({ "passkey": answer })).await;
    assert_eq!(confirmed.status(), StatusCode::NO_CONTENT);
    let viewer = s.accounts.session(token(&owner)).await.unwrap().unwrap();
    let kid = s.accounts.add_profile(&viewer, viewer.account, "Kid").await.unwrap().id;
    let switched = post(&s, "/api/v1/auth/switch", &[&owner], json!({ "profile": kid })).await;
    assert_eq!(switched.status(), StatusCode::OK);
    assert_eq!(s.accounts.session(token(&owner)).await.unwrap().unwrap().profile, kid);
}

/// Only the browser's own cookie says which: not one no request of the web
/// client's is taken by, and not a sign-in another site sends.
#[tokio::test]
async fn only_the_browsers_own_cookie_names_the_one_replaced() {
    let s = setup().await;
    let (_, jo) = owner_and_jo(&s).await;
    let body = json!({ "name": "Sam", "password": PASSWORD });
    let request = |cookie: &str| web_request(Method::POST, "/api/v1/auth/sign-in", &[cookie], Some(body.clone()));

    let mut elsewhere = request(&jo);
    elsewhere.headers_mut().remove("x-requested-with");
    let refused = s.api.router().oneshot(elsewhere).await.unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert!(holds(&s, &jo).await, "another site's page");

    let mut signed = request(&jo);
    signed.headers_mut().insert(header::AUTHORIZATION, "Bearer anything".parse().unwrap());
    assert_eq!(s.api.router().oneshot(signed).await.unwrap().status(), StatusCode::OK);
    assert!(holds(&s, &jo).await, "a request that isn't taken by its cookie");

    let mut named_so = request("theme=dark");
    *named_so.uri_mut() = format!("/api/v1/auth/sign-in?bosh_session={}", token(&jo)).parse().unwrap();
    assert_eq!(s.api.router().oneshot(named_so).await.unwrap().status(), StatusCode::OK);
    assert!(holds(&s, &jo).await, "a token named in the address");

    // From a page over plain HTTP only the plain cookie is written over.
    let sams = over_http(&s, &jo).await;
    assert!(holds(&s, &jo).await, "a cookie that stays as it was");
    // From one over HTTPS both are, each one's session with it.
    let both = format!("{jo}; {sams}");
    assert_eq!(s.api.router().oneshot(request(&both)).await.unwrap().status(), StatusCode::OK);
    assert!(!holds(&s, &jo).await && !holds(&s, &sams).await);
}

#[tokio::test]
async fn a_new_sign_in_stands_when_the_one_before_cant_be_ended() {
    let s = setup().await;
    let (_, jo) = owner_and_jo(&s).await;
    cant_end(&s, &jo).await;
    let answer = sign_in(&s, &[&jo], "Sam", PASSWORD).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert!(holds(&s, &named(&answer, SESSION).unwrap()).await);
    assert!(holds(&s, &jo).await, "it's in Jo's Sessions still, to end from there");
}

/// On a page over HTTPS signing out clears both cookies, and the session
/// in each ends, whichever of them can't.
#[tokio::test]
async fn signing_out_ends_the_session_in_each_cookie() {
    let s = setup().await;
    let (owner, jo) = owner_and_jo(&s).await;
    let sams = over_http(&s, "theme=dark").await;
    signs_out(&s, &[&jo, &sams]).await;
    assert!(!holds(&s, &jo).await && !holds(&s, &sams).await);
    assert!(holds(&s, &owner).await, "other browsers stay signed in");

    // One gone already.
    let sams = over_http(&s, "theme=dark").await;
    signs_out(&s, &[&jo, &sams]).await;
    assert!(!holds(&s, &sams).await);

    // One that can't be ended, the first or the second of them.
    for first in [true, false] {
        let jo = named(&sign_in(&s, &[], "jo", JOS).await, SESSION).unwrap();
        let sams = over_http(&s, "theme=dark").await;
        let (kept, ended) = if first { (&jo, &sams) } else { (&sams, &jo) };
        cant_end(&s, kept).await;
        signs_out(&s, &[&jo, &sams]).await;
        assert!(!holds(&s, ended).await);
        assert!(holds(&s, kept).await, "in its account's Sessions still, to end from there");
        let mut tx = s.db.write().await.unwrap();
        sqlx::raw_sql("DROP TRIGGER kept").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }
}

/// Another change has the database from the moment the new sign-in is made.
#[tokio::test]
async fn a_new_sign_in_is_answered_while_the_one_before_waits_to_end() {
    let s = setup().await;
    let (_, jo) = owner_and_jo(&s).await;
    let waiting = async |many: usize| {
        while s.db.waiting_to_write() < many {
            tokio::task::yield_now().await;
        }
    };
    let held = s.db.write().await.unwrap();
    let browser = [jo.as_str()];
    let (answer, held) = tokio::join!(sign_in(&s, &browser, "Sam", PASSWORD), async {
        waiting(1).await;
        // Behind the sign-in, and ahead of ending the one before.
        let (next, ()) = tokio::join!(s.db.write(), async {
            waiting(2).await;
            drop(held);
        });
        next.unwrap()
    });
    assert_eq!(answer.status(), StatusCode::OK);
    assert!(holds(&s, &named(&answer, SESSION).unwrap()).await);
    assert!(holds(&s, &jo).await, "it can't have ended yet");
    let mut ended = s.accounts.sign_ins_ended();
    drop(held);
    tokio::time::timeout(Duration::from_secs(10), ended.changed()).await.expect("it ends after").unwrap();
    assert!(!holds(&s, &jo).await);
}

/// The browser's other tabs: the event stream one holds open ends with the
/// session it was opened by, and opened again it's the new session's.
#[tokio::test]
async fn another_tabs_events_end_and_go_on_with_the_new_sign_in() {
    let s = setup().await;
    let (_, jo) = owner_and_jo(&s).await;
    let events = send(&s.api, Method::GET, "/api/v1/events", &[&jo], None).await;
    assert_eq!(events.status(), StatusCode::OK);
    let mut events = events.into_body();
    let told = s.accounts.sign_ins_ended();
    let now = named(&sign_in(&s, &[&jo], "Sam", PASSWORD).await, SESSION).unwrap();
    assert!(!told.has_changed().unwrap(), "told once the answer has brought the new cookie, for the tab to ask with");
    // Sooner than its next timed check, in 30 seconds.
    let ended = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(frame) = events.frame().await {
            frame.unwrap();
        }
    });
    ended.await.expect("the stream ends as the session does");
    let sam = s.accounts.session(token(&now)).await.unwrap().unwrap().profile;
    let uri = format!("/api/v1/events?for_profile={sam}");
    assert_eq!(send(&s.api, Method::GET, &uri, &[&now], None).await.status(), StatusCode::OK);
}

/// Push subscriptions end with the session they're of; the same account's,
/// its other profiles' among them, go on with the new one, and end with it.
#[tokio::test]
async fn push_goes_with_the_one_before_or_on_with_the_same_account() {
    let s = setup().await;
    let (_, before) = owner_and_jo(&s).await;
    let context = context::Context::new(
        std::sync::Arc::new(context::ManualClock::at_unix_secs(NOW)),
        std::sync::Arc::new(context::SeededRandom::new(5)),
    );
    let (fake, push) = crate::push::fake(&s.db, context);
    let device = Uuid::from_u128(0xa);
    let subscribe = async |cookie: &str| {
        let viewer = s.accounts.session(token(cookie)).await.unwrap().unwrap();
        let keys = fake.keys("https://push.test/browser", 1);
        push.subscribe(viewer.profile, device, Some(viewer.session), &[device], &keys).await.unwrap();
        viewer
    };
    let jo = subscribe(&before).await;
    let kid = s.accounts.add_profile(&jo, jo.account, "Kid").await.unwrap().id;
    s.accounts.switch_profile(&jo, kid, None).await.unwrap();
    subscribe(&before).await;
    let told =
        async || (push.subscribed(jo.profile, device).await.unwrap(), push.subscribed(kid, device).await.unwrap());
    assert_eq!(told().await, (true, true));

    let again = named(&sign_in(&s, &[&before], "jo", JOS).await, SESSION).unwrap();
    assert!(!holds(&s, &before).await);
    assert_eq!(told().await, (true, true), "Jo signed in again");
    let sams = named(&sign_in(&s, &[&again], "Sam", PASSWORD).await, SESSION).unwrap();
    assert!(!holds(&s, &again).await && holds(&s, &sams).await);
    assert_eq!(told().await, (false, false), "Sam signed in in Jo's place");
}
