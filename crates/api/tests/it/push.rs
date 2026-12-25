//! Web push for downloads (notifications.md#downloads-by-web-push),
//! against the downloads server of `downloads` and a fake push service
//! that reads each message as the browser would: a device is told once
//! when what it's waiting for is ready, grouped; nudged a quarter of an
//! hour later, then not for hours; told nothing once it checks in; a
//! download for one device tells whoever is subscribed on that device
//! alone, until any profile checks in there; a stalled collection is nudged; a
//! subscription the push service refuses is dropped; and no message
//! names a title.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::{Method, StatusCode};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::signature::Verifier as _;
use p256::elliptic_curve::sec1::ToSec1Point as _;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

use crate::downloads::{ALEXS_TABLET, SAMS_PHONE, Server, json, server};

const SAMS_LAPTOP: Uuid = Uuid::from_u128(0xc);
const MINUTE: Duration = Duration::from_secs(60);

/// What the fake push service was sent: where, the headers, and the
/// message as the browser reads it.
#[derive(Debug, Clone)]
struct Pushed {
    endpoint: String,
    headers: HashMap<&'static str, String>,
    message: Value,
}

/// A browser's private key and authentication secret.
type Browser = (p256::SecretKey, [u8; 16]);

/// A push service that keeps each browser's keys, reads what's sent to
/// it, and answers each endpoint as told (201 unless).
#[derive(Clone, Default)]
pub(crate) struct FakePushService {
    browsers: Arc<Mutex<HashMap<String, Browser>>>,
    pushed: Arc<Mutex<Vec<Pushed>>>,
    answers: Arc<Mutex<HashMap<String, u16>>>,
}

impl FakePushService {
    /// A browser's subscription at `endpoint`, its keys made from `seed`.
    fn subscription(&self, endpoint: &str, seed: u8) -> Value {
        let secret = p256::SecretKey::from_slice(&[seed; 32]).unwrap();
        let auth = [seed; 16];
        let public = secret.public_key().as_affine().to_sec1_point(false).as_bytes().to_vec();
        self.browsers.lock().unwrap().insert(endpoint.to_owned(), (secret, auth));
        json!({
            "endpoint": endpoint,
            "expirationTime": null,
            "keys": { "p256dh": URL_SAFE_NO_PAD.encode(public), "auth": URL_SAFE_NO_PAD.encode(auth) },
        })
    }

    /// The same, as [`notifications::Push::subscribe`] takes it.
    pub(crate) fn keys(&self, endpoint: &str, seed: u8) -> notifications::Subscription {
        let json = self.subscription(endpoint, seed);
        notifications::Subscription {
            endpoint: endpoint.to_owned(),
            p256dh: json["keys"]["p256dh"].as_str().unwrap().to_owned(),
            auth: json["keys"]["auth"].as_str().unwrap().to_owned(),
        }
    }

    /// The messages pushed since last asked.
    pub(crate) fn messages(&self) -> Vec<Value> {
        self.take().into_iter().map(|pushed| pushed.message).collect()
    }

    fn answer(&self, endpoint: &str, status: u16) {
        self.answers.lock().unwrap().insert(endpoint.to_owned(), status);
    }

    /// What was pushed since last asked.
    fn take(&self) -> Vec<Pushed> {
        std::mem::take(&mut *self.pushed.lock().unwrap())
    }
}

impl notifications::Transport for FakePushService {
    fn post<'a>(
        &'a self,
        url: &'a Url,
        headers: Vec<(&'static str, String)>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<u16, String>> + Send + 'a>> {
        Box::pin(async move {
            let endpoint = url.to_string();
            let (secret, auth) = self.browsers.lock().unwrap().get(&endpoint).cloned().unwrap();
            let plain = web_push_native::decrypt(body, &secret, &auth).unwrap();
            let message: Value = serde_json::from_slice(&plain).unwrap();
            let status = self.answers.lock().unwrap().get(&endpoint).copied().unwrap_or(201);
            self.pushed.lock().unwrap().push(Pushed { endpoint, headers: headers.into_iter().collect(), message });
            Ok(status)
        })
    }
}

/// Web push to a fake service.
pub(crate) fn fake(db: &db::Db, context: context::Context) -> (FakePushService, notifications::Push) {
    let fake = FakePushService::default();
    let hosts = notifications::Hosts::only(["push.test"]);
    let push = notifications::Push::new(context, db.clone(), &[9; 32], Arc::new(fake.clone()), hosts);
    (fake, push)
}

const PHONE: &str = "https://push.test/sam-phone";
const LAPTOP: &str = "https://push.test/sam-laptop";
const TABLET: &str = "https://push.test/alex-tablet";
/// Robin's subscription, on a device of Sam's account.
const ROBINS: &str = "https://push.test/robin";

/// The downloads server with web push to the fake service, and Sam's
/// phone and laptop and Alex's tablet each subscribed.
async fn pushing() -> (Server, FakePushService) {
    let s = server().await;
    let (fake, push) = fake(&s.db, s.context.clone());
    let _ = s.api.clone().with_push(push);
    s.device("sam", SAMS_PHONE, "iPhone").await;
    s.device("sam", SAMS_LAPTOP, "MacBook").await;
    s.device("alex", ALEXS_TABLET, "iPad").await;
    for (who, device, endpoint, seed) in
        [("sam", SAMS_PHONE, PHONE, 1), ("sam", SAMS_LAPTOP, LAPTOP, 2), ("alex", ALEXS_TABLET, TABLET, 3)]
    {
        let body = json!({ "device": device, "subscription": fake.subscription(endpoint, seed) });
        let answer = s.send(who, Method::POST, "/api/v1/notifications/push", Some(body), None).await;
        assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    }
    // What's asked is made after the devices were last seen.
    s.clock.advance(MINUTE);
    (s, fake)
}

/// Asks for the film at `size` for `device`, as Sam.
async fn ask(s: &Server, size: &str, device: Value) {
    let body = json!({ "works": [s.work], "size": size, "device": device });
    let answer = s.send("sam", Method::POST, "/api/v1/conversions", Some(body), None).await;
    assert_eq!(answer.status(), StatusCode::CREATED);
}

async fn subscribed(s: &Server, who: &str, device: Uuid) -> Value {
    let uri = format!("/api/v1/notifications/push?device={device}");
    let answer = s.send(who, Method::GET, &uri, None, None).await;
    assert_eq!(answer.status(), StatusCode::OK);
    json(answer).await
}

/// Checks the VAPID header names the push service and the project, and
/// is signed with the server's key.
fn check_vapid(pushed: &Pushed, public_key: &str) {
    let header = &pushed.headers["authorization"];
    let rest = header.strip_prefix("vapid t=").unwrap();
    let (token, key) = rest.split_once(", k=").unwrap();
    assert_eq!(key, public_key);
    let (signed, signature) = token.rsplit_once('.').unwrap();
    let claims: Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(signed.split_once('.').unwrap().1).unwrap()).unwrap();
    assert_eq!(claims["aud"], "https://push.test");
    assert_eq!(claims["sub"], "https://bosh.media");
    let verifying = p256::ecdsa::VerifyingKey::from_sec1_bytes(&URL_SAFE_NO_PAD.decode(key).unwrap()).unwrap();
    let signature = p256::ecdsa::Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).unwrap()).unwrap();
    verifying.verify(signed.as_bytes(), &signature).unwrap();
    assert_eq!(pushed.headers["content-encoding"], "aes128gcm");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_is_told_once_its_downloads_are_ready_nudged_once_and_stopped_by_its_check_in() {
    let (s, fake) = pushing().await;
    ask(&s, "1080p", json!(SAMS_PHONE)).await;
    ask(&s, "720p", json!(SAMS_PHONE)).await;
    s.ready("sam").await;
    assert_eq!(s.api.nudge().await, 0, "not in the minute an open app collects in");

    s.clock.advance(2 * MINUTE);
    assert_eq!(s.api.nudge().await, 1);
    let pushed = fake.take();
    assert_eq!(pushed.len(), 1, "grouped: one for both");
    let told = &pushed[0];
    assert_eq!(told.endpoint, PHONE, "the device they're for alone");
    assert_eq!(told.message["kind"], "download_ready");
    assert_eq!(told.message["reason"], "ready");
    assert_eq!(told.message["body"], "2 downloads are ready for iPhone. Open Bosh to download them.");
    assert_eq!(told.message["link"], "/downloads");
    assert_eq!(told.message["device"], SAMS_PHONE.to_string());
    assert_eq!(told.message["count"], 2);
    assert!(told.message["bytes"].as_u64().unwrap() > 0);
    let text = told.message.to_string();
    assert!(!text.contains("Heat"), "no title in the message: {text}");
    assert!(!text.contains("/api/v1/downloads/"), "no keyed address in it");
    let public_key = subscribed(&s, "sam", SAMS_PHONE).await["public_key"].as_str().unwrap().to_owned();
    check_vapid(told, &public_key);
    let topic = &told.headers["topic"];
    assert!(topic.len() <= 32 && !topic.contains(&crate::downloads::SAM.profile.simple().to_string()), "{topic}");

    assert_eq!(s.api.nudge().await, 0, "told once");
    // Still not collected a quarter of an hour later: one nudge.
    s.clock.advance(16 * MINUTE);
    assert_eq!(s.api.nudge().await, 1);
    let nudged = fake.take();
    assert_eq!(nudged[0].message["kind"], "download_nudge");
    assert_eq!(nudged[0].endpoint, PHONE);
    assert_eq!(&nudged[0].headers["topic"], topic, "a nudge replaces what it repeats");
    // Then nothing for hours, about the same downloads.
    s.clock.advance(60 * MINUTE);
    assert_eq!(s.api.nudge().await, 0);
    s.clock.advance(4 * 60 * MINUTE);
    assert_eq!(s.api.nudge().await, 0, "nothing new since the nudge");

    // Another, made after; the device checks in before it's told.
    ask(&s, "540p", json!(SAMS_PHONE)).await;
    s.ready("sam").await;
    s.clock.advance(MINUTE / 2);
    s.check_in("sam", SAMS_PHONE).await;
    s.clock.advance(5 * 60 * MINUTE);
    assert_eq!(s.api.nudge().await, 0, "a check-in stops what came before it");
    assert!(fake.take().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_is_subscribed_on_a_device_is_told_of_its_downloads_and_any_profiles_check_in_stops_them() {
    let (s, fake) = pushing().await;
    // Robin, another of Sam's profiles, subscribed on the laptop too.
    s.add_kid().await;
    let body = json!({ "device": SAMS_LAPTOP, "subscription": fake.subscription(ROBINS, 4) });
    let answer = s.send("kid", Method::POST, "/api/v1/notifications/push", Some(body), None).await;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    s.clock.advance(MINUTE);
    ask(&s, "720p", json!(SAMS_LAPTOP)).await;
    s.ready("sam").await;
    s.clock.advance(2 * MINUTE);
    assert_eq!(s.api.nudge().await, 2);
    let mut pushed: Vec<(String, String)> =
        fake.take().into_iter().map(|p| (p.endpoint, p.message["body"].as_str().unwrap().to_owned())).collect();
    pushed.sort();
    let said = "1 download is ready for MacBook. Open Bosh to download it.".to_owned();
    assert_eq!(
        pushed,
        [(ROBINS.to_owned(), said.clone()), (LAPTOP.to_owned(), said)],
        "Sam's download, to both on the laptop, and to no other device"
    );
    // Robin opens Bosh on the laptop, which collects Sam's too: no more.
    s.check_in("kid", SAMS_LAPTOP).await;
    s.clock.advance(5 * 60 * MINUTE);
    assert_eq!(s.api.nudge().await, 0);
    assert!(fake.take().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stalled_collection_is_nudged_and_a_check_in_stops_it() {
    let (s, fake) = pushing().await;
    ask(&s, "720p", json!(SAMS_PHONE)).await;
    s.ready("sam").await;
    let checked_in = s.check_in("sam", SAMS_PHONE).await;
    let url = checked_in["downloads"][0]["file"]["url"].as_str().unwrap().to_owned();
    s.clock.advance(Duration::from_secs(5));
    let first = s.send("sam", Method::GET, &url, None, Some("bytes=0-1023")).await;
    assert_eq!(first.status(), StatusCode::PARTIAL_CONTENT);
    s.clock.advance(10 * MINUTE);
    assert_eq!(s.api.nudge().await, 0, "fetching a moment ago");
    s.clock.advance(6 * MINUTE);
    assert_eq!(s.api.nudge().await, 1);
    let pushed = fake.take();
    assert_eq!(pushed[0].endpoint, PHONE);
    assert_eq!(pushed[0].message["reason"], "stalled");
    assert_eq!(pushed[0].message["body"], "Downloads paused on iPhone. Open Bosh to finish.");
    s.clock.advance(60 * MINUTE);
    assert_eq!(s.api.nudge().await, 0, "at most one nudge in a few hours");
    s.check_in("sam", SAMS_PHONE).await;
    s.clock.advance(5 * 60 * MINUTE);
    assert_eq!(s.api.nudge().await, 0, "it checked in");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subscription_the_push_service_refuses_is_dropped() {
    let (s, fake) = pushing().await;
    fake.answer(PHONE, 410);
    fake.answer(LAPTOP, 500);
    ask(&s, "720p", json!(SAMS_PHONE)).await;
    ask(&s, "720p", json!(SAMS_LAPTOP)).await;
    s.ready("sam").await;
    s.clock.advance(2 * MINUTE);
    assert_eq!(s.api.nudge().await, 0);
    assert_eq!(fake.take().len(), 2, "both were tried");
    assert_eq!(subscribed(&s, "sam", SAMS_PHONE).await["subscribed"], false, "gone: dropped");
    assert_eq!(subscribed(&s, "sam", SAMS_LAPTOP).await["subscribed"], true, "a failure is tried again");
    assert_eq!(s.api.nudge().await, 0);
    assert!(fake.take().is_empty(), "not at once");
    // The browser sending the same subscription again (as it does each
    // time Bosh opens) doesn't cut the wait short.
    let body = json!({ "device": SAMS_LAPTOP, "subscription": fake.subscription(LAPTOP, 2) });
    let answer = s.send("sam", Method::POST, "/api/v1/notifications/push", Some(body), None).await;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.api.nudge().await, 0);
    assert!(fake.take().is_empty(), "still waiting");
    for _ in 0..21 {
        assert_eq!(s.api.nudge().await, 0, "waiting does not spend the hourly budget");
    }
    fake.answer(LAPTOP, 201);
    s.clock.advance(21 * MINUTE);
    assert_eq!(s.api.nudge().await, 1);
    assert_eq!(fake.take()[0].endpoint, LAPTOP);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_accounts_own_devices_take_a_subscription_and_only_push_services() {
    let (s, fake) = pushing().await;
    let post = |who: &'static str, body: Value| {
        let s = &s;
        async move { s.send(who, Method::POST, "/api/v1/notifications/push", Some(body), None).await.status() }
    };
    // An app's device is told by no browser.
    let tv = Uuid::from_u128(0xe);
    s.downloads
        .app_device(s.db.write().await.unwrap(), crate::downloads::SAM.account, tv, "Infuse", "Apple TV", "infuse-tv")
        .await
        .unwrap();
    let body = json!({ "device": tv, "subscription": fake.subscription(PHONE, 1) });
    assert_eq!(post("sam", body).await, StatusCode::NOT_FOUND);
    // Alex's tablet isn't Sam's.
    let body = json!({ "device": ALEXS_TABLET, "subscription": fake.subscription(PHONE, 1) });
    assert_eq!(post("sam", body).await, StatusCode::NOT_FOUND);
    assert_eq!(subscribed(&s, "alex", ALEXS_TABLET).await["subscribed"], true, "Alex's own stays");
    assert_eq!(subscribed(&s, "sam", ALEXS_TABLET).await["subscribed"], false);
    // Only https at a push service's host.
    for endpoint in ["http://push.test/x", "https://elsewhere.test/x", "https://push.test:8443/x"] {
        let body = json!({ "device": SAMS_PHONE, "subscription": fake.subscription(endpoint, 4) });
        assert_eq!(post("sam", body).await, StatusCode::UNPROCESSABLE_ENTITY, "{endpoint}");
    }
    let mut bad_keys = fake.subscription(PHONE, 1);
    bad_keys["keys"]["auth"] = json!("AAAA");
    assert_eq!(
        post("sam", json!({ "device": SAMS_PHONE, "subscription": bad_keys })).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // Ten a profile: the laptop and phone, and eight more.
    for n in 0..8u128 {
        let device = Uuid::from_u128(0x100 + n);
        s.device("sam", device, &format!("Browser {n}")).await;
        let endpoint = format!("https://push.test/more-{n}");
        let body = json!({ "device": device, "subscription": fake.subscription(&endpoint, 10 + n as u8) });
        assert_eq!(post("sam", body).await, StatusCode::NO_CONTENT);
    }
    let eleventh = Uuid::from_u128(0x200);
    s.device("sam", eleventh, "One too many").await;
    let body = json!({ "device": eleventh, "subscription": fake.subscription("https://push.test/eleventh", 30) });
    assert_eq!(post("sam", body).await, StatusCode::TOO_MANY_REQUESTS);
    // Again on a device that has one replaces it.
    let body = json!({ "device": SAMS_PHONE, "subscription": fake.subscription("https://push.test/sam-phone-2", 5) });
    assert_eq!(post("sam", body).await, StatusCode::NO_CONTENT);
    // Turned off.
    let answer =
        s.send("sam", Method::DELETE, &format!("/api/v1/notifications/push?device={SAMS_PHONE}"), None, None).await;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    assert_eq!(subscribed(&s, "sam", SAMS_PHONE).await["subscribed"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_sealed_with_another_secret_key_is_made_again_and_browsers_subscribe_again() {
    let (s, fake) = pushing().await;
    let before = subscribed(&s, "sam", SAMS_PHONE).await["public_key"].as_str().unwrap().to_owned();
    // The same database with another secret.key, as a restore without it.
    let other = notifications::Push::new(
        s.context.clone(),
        s.db.clone(),
        &[8; 32],
        Arc::new(fake.clone()),
        notifications::Hosts::only(["push.test"]),
    );
    let after = other.public_key().await.unwrap();
    assert_ne!(after, before);
    assert!(!other.subscribed(crate::downloads::SAM.profile, SAMS_PHONE).await.unwrap(), "to the old key: dropped");
    assert!(other.all().await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_that_no_longer_downloads_is_still_told_of_its_devices_downloads() {
    let (s, fake) = pushing().await;
    s.add_kid().await;
    let body = json!({ "device": SAMS_PHONE, "subscription": fake.subscription(ROBINS, 4) });
    let answer = s.send("kid", Method::POST, "/api/v1/notifications/push", Some(body), None).await;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    s.clock.advance(MINUTE);
    let off = limits::Limits { downloads: false, ..limits::Limits::default() };
    s.api.seer().limits().set(crate::downloads::SAMS_KID.profile, off).await.unwrap();
    // Nor does it subscribe again.
    let body = json!({ "device": SAMS_LAPTOP, "subscription": fake.subscription(ROBINS, 4) });
    let answer = s.send("kid", Method::POST, "/api/v1/notifications/push", Some(body), None).await;
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
    ask(&s, "720p", json!(SAMS_PHONE)).await;
    s.ready("sam").await;
    s.clock.advance(2 * MINUTE);
    assert_eq!(s.api.nudge().await, 2, "opening Bosh there collects Sam's");
    let mut endpoints: Vec<String> = fake.take().into_iter().map(|p| p.endpoint).collect();
    endpoints.sort();
    assert_eq!(endpoints, [ROBINS.to_owned(), PHONE.to_owned()]);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_profiles_check_in_on_the_same_browser_doesnt_stop_this_ones() {
    let (s, fake) = pushing().await;
    // Robin, another profile of Sam's account, on the same phone.
    let robin = Uuid::from_u128(0x5);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'robin', 3, 0, 0)")
        .bind(robin)
        .bind(crate::downloads::SAM.account)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let push = notifications::Push::new(
        s.context.clone(),
        s.db.clone(),
        &[9; 32],
        Arc::new(fake.clone()),
        notifications::Hosts::only(["push.test"]),
    );
    let subscription: notifications::Subscription = {
        let json = fake.subscription(PHONE, 1);
        notifications::Subscription {
            endpoint: PHONE.to_owned(),
            p256dh: json["keys"]["p256dh"].as_str().unwrap().to_owned(),
            auth: json["keys"]["auth"].as_str().unwrap().to_owned(),
        }
    };
    push.subscribe(robin, SAMS_PHONE, None, &[SAMS_PHONE], &subscription).await.unwrap();
    ask(&s, "720p", json!(SAMS_PHONE)).await;
    s.ready("sam").await;
    s.clock.advance(MINUTE / 2);
    push.checked_in(robin, SAMS_PHONE, None).await.unwrap();
    s.clock.advance(2 * MINUTE);
    assert_eq!(s.api.nudge().await, 1, "Robin's check-in leaves Sam's to tell");
    let pushed = fake.take();
    assert_eq!(pushed[0].message["profile"], crate::downloads::SAM.profile.to_string());
    let tag = pushed[0].message["tag"].as_str().unwrap();
    assert!(tag.ends_with(&crate::downloads::SAM.profile.simple().to_string()), "a tag of Sam's own: {tag}");
}

/// A session of Sam's, as the sign-in on the phone, last used `at`.
async fn sams_session(s: &Server, id: Uuid, at: i64) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO sessions (id, token_hash, account_id, profile_id, created, last_used) VALUES (?1, ?2, ?3, ?4, ?5, ?5)
         ON CONFLICT (id) DO UPDATE SET created = ?5, last_used = ?5",
    )
    .bind(id)
    .bind(id.as_bytes().to_vec())
    .bind(crate::downloads::SAM.account)
    .bind(crate::downloads::SAM.profile)
    .bind(at)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

async fn end_session(s: &Server, id: Uuid) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM sessions WHERE id = ?1").bind(id).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subscription_ends_with_the_sign_in_it_was_made_or_last_checked_in_with() {
    let (s, fake) = pushing().await;
    let (first, second) = (Uuid::from_u128(0x51), Uuid::from_u128(0x52));
    let now = s.context.now_ms();
    sams_session(&s, first, now).await;
    sams_session(&s, second, now).await;
    let body = json!({ "device": SAMS_PHONE, "subscription": fake.subscription(PHONE, 1) });
    let answer = s.send_in(first, Method::POST, "/api/v1/notifications/push", Some(body)).await;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    // Signed in again there: its check-ins are the new sign-in's.
    let answer = s.send_in(second, Method::GET, &format!("/api/v1/devices/{SAMS_PHONE}/downloads"), None).await;
    assert_eq!(answer.status(), StatusCode::OK);
    end_session(&s, first).await;
    assert_eq!(subscribed(&s, "sam", SAMS_PHONE).await["subscribed"], true, "the sign-in before isn't the phone's");
    // Signed out from Account → Sessions, or expired.
    end_session(&s, second).await;
    assert_eq!(subscribed(&s, "sam", SAMS_PHONE).await["subscribed"], false);
    assert_eq!(subscribed(&s, "sam", SAMS_LAPTOP).await["subscribed"], true, "one made with no session stays");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_whose_sign_in_expired_is_told_nothing_before_the_session_goes() {
    let (s, fake) = pushing().await;
    let session = Uuid::from_u128(0x53);
    let idle = i64::try_from(accounts::SESSION_IDLE.as_millis()).unwrap();
    sams_session(&s, session, s.context.now_ms() - idle - 60_000).await;
    let body = json!({ "device": SAMS_PHONE, "subscription": fake.subscription(PHONE, 1) });
    let answer = s.send_in(session, Method::POST, "/api/v1/notifications/push", Some(body)).await;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    ask(&s, "720p", json!(SAMS_PHONE)).await;
    s.ready("sam").await;
    s.clock.advance(2 * MINUTE);
    assert_eq!(s.api.nudge().await, 0, "its session idled out, though its row is still there");
    sams_session(&s, session, s.context.now_ms()).await;
    assert_eq!(s.api.nudge().await, 1, "used again, it's told");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subscription_whose_sign_in_ended_holds_no_place() {
    let (s, fake) = pushing().await;
    let push = notifications::Push::new(
        s.context.clone(),
        s.db.clone(),
        &[9; 32],
        Arc::new(fake.clone()),
        notifications::Hosts::only(["push.test"]),
    );
    let ended = Uuid::from_u128(0x54);
    let idle = i64::try_from(accounts::SESSION_IDLE.as_millis()).unwrap();
    sams_session(&s, ended, s.context.now_ms() - idle - 60_000).await;
    let devices: Vec<Uuid> =
        (0..=notifications::push::PER_PROFILE).map(|n| Uuid::from_u128(0x900 + u128::try_from(n).unwrap())).collect();
    let subscription = |n: usize| fake.keys(&format!("https://push.test/{n}"), u8::try_from(n + 10).unwrap());
    let (last, rest) = devices.split_last().unwrap();
    for (n, device) in rest.iter().enumerate() {
        push.subscribe(crate::downloads::SAM.profile, *device, Some(ended), &devices, &subscription(n)).await.unwrap();
    }
    push.subscribe(crate::downloads::SAM.profile, *last, None, &devices, &subscription(rest.len())).await.unwrap();
    assert!(!push.subscribed(crate::downloads::SAM.profile, rest[0]).await.unwrap(), "the ended ones went");
}

#[tokio::test(flavor = "multi_thread")]
async fn notifications_recheck_access_for_history_and_each_browser_retry() {
    let (s, fake) = pushing().await;
    let profile = crate::downloads::SAM.profile;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO notification_events(profile,kind,subject) VALUES(?1,'list_available',?2)")
        .bind(profile)
        .bind(s.work)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    fake.answer(PHONE, 503);
    s.api.notify().await.unwrap();
    let sent = fake.take();
    assert_eq!(sent.len(), 2);
    assert!(sent.iter().all(|p| p.message["kind"] == "list_available" && p.endpoint != TABLET));
    let history = "/api/v1/notifications";
    assert_eq!(json(s.send("sam", Method::GET, history, None, None).await).await["unread"], 1);
    let hidden = limits::Limits { libraries: Some(vec![]), ..Default::default() };
    s.api.seer().limits().set(profile, hidden).await.unwrap();
    assert_eq!(json(s.send("sam", Method::GET, history, None, None).await).await["unread"], 0);
    s.clock.advance(21 * MINUTE);
    s.api.notify().await.unwrap();
    assert!(fake.take().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn notifications_during_quiet_hours_hold_push_except_account_security() {
    let (s, fake) = pushing().await;
    let profile = crate::downloads::SAM.profile;
    let mut prefs = notifications::inbox::recipient(&s.db, profile).await.unwrap().unwrap().preferences;
    prefs.quiet = Some(notifications::inbox::QuietHours { from: 0, until: 1439 });
    notifications::inbox::save(&s.db, profile, &prefs).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE accounts SET password_hash='changed' WHERE id=?1")
        .bind(crate::downloads::SAM.account)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE profiles SET role=2 WHERE id=?1").bind(profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.api.notify().await.unwrap();
    let pushed = fake.take();
    assert_eq!(pushed.len(), 2);
    assert!(pushed.iter().all(|p| p.message["kind"] == "security"));
    let history = "/api/v1/notifications";
    assert_eq!(json(s.send("sam", Method::GET, history, None, None).await).await["unread"], 2);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET role=3 WHERE id=?1").bind(profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    prefs.quiet = None;
    notifications::inbox::save(&s.db, profile, &prefs).await.unwrap();
    s.api.notify().await.unwrap();
    assert!(fake.take().is_empty());
    assert_eq!(json(s.send("sam", Method::GET, history, None, None).await).await["unread"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn notification_incidents_repeat_daily_and_recover_once() {
    let s = server().await;
    let profile = crate::downloads::SAM.profile;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET role=1 WHERE id=?1").bind(profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let board = integrations::HealthBoard::new();
    let id = Uuid::from_u128(25);
    let start = s.context.now_ms();
    board.set(id, integrations::Health::offline(integrations::Reason::new("offline")), start);
    // A shared DNS failure adds no per-connection incidents or daily reminders.
    for other in [26, 27] {
        board.set(Uuid::from_u128(other), integrations::Health::offline(integrations::Reason::new("dns_down")), start);
    }
    for (minute, count) in [(9, 0), (10, 1), (11, 1), (1450, 2), (1451, 2), (1459, 2), (1460, 3), (1461, 3)] {
        let now = start + minute * 60_000;
        if minute == 1451 {
            board.set(id, integrations::Health::Online, now);
        }
        notifications::alerts::check(&s.db, now, &board).await.unwrap();
        s.clock.set(std::time::UNIX_EPOCH + Duration::from_millis(now.unsigned_abs()));
        s.api.notify().await.unwrap();
        let items = notifications::inbox::history(&s.db, profile, now).await.unwrap();
        assert_eq!(items.iter().filter(|i| i.kind == "connection_unhealthy").count(), count);
    }
}

/// The page a connection's notifications open, in the history and pushed:
/// the one where it's looked after, which only an administrator can open.
#[tokio::test(flavor = "multi_thread")]
async fn a_failing_connections_notification_opens_where_its_looked_after() {
    use integrations::{Health, HealthBoard, Reason, Role};
    let (s, fake) = pushing().await;
    let role = async |role: i64| {
        let mut tx = s.db.write().await.unwrap();
        let sam = crate::downloads::SAM.profile;
        sqlx::query("UPDATE profiles SET role=?1 WHERE id=?2").bind(role).bind(sam).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    let links = async |who: &str| -> Vec<String> {
        let page = json(s.send(who, Method::GET, "/api/v1/notifications", None, None).await).await;
        let items = page["items"].as_array().unwrap().iter().filter(|item| item["kind"] == "connection_unhealthy");
        items.map(|item| item["link"].as_str().unwrap().to_owned()).collect()
    };
    role(1).await;
    let mut told = Vec::new();
    for (id, integration, roles, page) in [
        (31, "radarr", json!([Role::Fulfiller]), "/settings/automation"),
        (32, "smtp", json!([Role::Notifier]), "/settings/connections"),
        (33, "sonarr", json!([Role::Fulfiller]), "/settings/automation"),
        // Taken away since: nothing says what it was.
        (34, "", json!([]), "/settings/connections"),
    ] {
        let id = Uuid::from_u128(id);
        if !integration.is_empty() {
            let mut tx = s.db.write().await.unwrap();
            sqlx::query(
                "INSERT INTO connections (id, integration, name, roles, config, created, updated)
                 VALUES (?1, ?2, ?2, ?3, '{}', 0, 0)",
            )
            .bind(id)
            .bind(integration)
            .bind(roles.to_string())
            .execute(&mut *tx)
            .await
            .unwrap();
            tx.commit().await.unwrap();
        }
        let board = HealthBoard::new();
        for health in [Health::offline(Reason::new("offline")), Health::Online] {
            board.set(id, health, s.context.now_ms());
            s.clock.advance(11 * MINUTE);
            notifications::alerts::check(&s.db, s.context.now_ms(), &board).await.unwrap();
            s.api.notify().await.unwrap();
            let mut pushed = fake.take();
            pushed.retain(|p| p.message["kind"] == "connection_unhealthy");
            let to: Vec<_> =
                pushed.iter().map(|p| (p.endpoint.as_str(), p.message["link"].as_str().unwrap())).collect();
            assert_eq!(to.len(), 2, "the administrator's two browsers: {to:?}");
            assert!(to.iter().all(|(endpoint, link)| *endpoint != TABLET && *link == page), "{integration}: {to:?}");
            told.insert(0, page);
        }
    }
    assert_eq!(links("sam").await, told);
    assert_eq!(links("alex").await, Vec::<String>::new());
    // No longer an administrator, they aren't sent to a page they can't open.
    role(3).await;
    assert_eq!(links("sam").await, Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn notification_grouping_retention_and_budgets_are_independent() {
    use notifications::inbox::{self, Channels, DAY, Incoming};
    let s = server().await;
    let profile = crate::downloads::SAM.profile;
    let now = s.context.now_ms();
    let event = Incoming {
        seq: 0,
        profile,
        kind: "download_ready".into(),
        detail: "ready".into(),
        subject: Some(SAMS_PHONE),
        first: now,
        since: now,
        amount: 1,
        restored: false,
    };
    let channels = Channels { bosh: true, ..Default::default() };
    for at in [now, now + 59_000, now + 700_000] {
        event.record(&s.db, at, channels).await.unwrap();
    }
    let items = inbox::history(&s.db, profile, now + 700_000).await.unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[1].amount, 2);
    assert_eq!(inbox::history(&s.db, profile, now + 30 * DAY).await.unwrap().len(), 1);
    for _ in 0..20 {
        assert!(inbox::reserve(&s.db, profile, now, false).await.unwrap())
    }
    assert!(!inbox::reserve(&s.db, profile, now, false).await.unwrap());
    assert!(inbox::reserve(&s.db, profile, now, true).await.unwrap());
    assert!(inbox::reserve(&s.db, profile, now + 3_600_000, false).await.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn notifications_held_for_even_one_poll_are_grouped_per_browser() {
    let (s, fake) = pushing().await;
    let profile = crate::downloads::SAM.profile;
    let mut prefs = notifications::inbox::recipient(&s.db, profile).await.unwrap().unwrap().preferences;
    prefs.quiet = Some(notifications::inbox::QuietHours { from: 0, until: 1439 });
    notifications::inbox::save(&s.db, profile, &prefs).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET role=2 WHERE id=?1").bind(profile).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO notification_events(profile,kind,subject) VALUES(?1,'list_available',?2)")
        .bind(profile)
        .bind(s.work)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    s.api.notify().await.unwrap();
    assert!(fake.take().is_empty());
    prefs.quiet = None;
    notifications::inbox::save(&s.db, profile, &prefs).await.unwrap();
    s.api.notify().await.unwrap();
    let messages = fake.take();
    assert_eq!(messages.len(), 2);
    assert!(messages.iter().all(|p| p.message["link"] == "/notifications"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_session_cannot_replace_a_browser_subscription() {
    let (s, fake) = pushing().await;
    let ended = Uuid::from_u128(0x55);
    sams_session(&s, ended, s.context.now_ms()).await;
    end_session(&s, ended).await;
    let body = json!({ "device": SAMS_PHONE, "subscription": fake.subscription(TABLET, 3), "downloads": false });
    let answer = s.send_in(ended, Method::POST, "/api/v1/notifications/push", Some(body)).await;
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn sign_in_alerts_reach_only_the_account_and_admins_get_no_sign_in_details() {
    use crate::downloads::{ALEX, SAM};
    let (s, fake) = pushing().await;
    let accounts = accounts::Accounts::new(s.context.clone(), s.db.clone());
    let password = "correct horse battery";
    let hash = accounts::Passwords::new().hash(password, [7; 16]).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE accounts SET password_hash=?1 WHERE id=?2")
        .bind(hash)
        .bind(SAM.account)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE profiles SET role=2 WHERE id=?1").bind(ALEX.profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.api.notify().await.unwrap();
    fake.take();
    let mut prefs = notifications::inbox::recipient(&s.db, SAM.profile).await.unwrap().unwrap().preferences;
    prefs.quiet = Some(notifications::inbox::QuietHours { from: 0, until: 1439 });
    prefs.time_zone = Some("Asia/Tokyo".to_owned());
    let tokyo = context::Zone::named("Asia/Tokyo").unwrap();
    notifications::inbox::save(&s.db, SAM.profile, &prefs).await.unwrap();
    let device = accounts::Device {
        user_agent: "Firefox/100 Linux".into(),
        address: Some("192.0.2.1".parse().unwrap()),
        path_home: Some(true),
        ..Default::default()
    };
    let at = tokyo.written(s.context.now_ms());
    let signed = accounts.sign_in("sam", password, &device).await.unwrap();
    s.clock.advance(MINUTE);
    s.api.notify().await.unwrap();
    let sent = fake.take();
    assert_eq!(sent.len(), 2);
    for p in sent {
        assert_ne!(p.endpoint, TABLET);
        assert_eq!(p.message["kind"], "security");
        assert_eq!(p.message["link"], "/account/sessions");
        assert_eq!(p.message["body"], format!("Firefox on Linux · At home · {at}"));
        let text = p.message.to_string();
        assert!(!text.contains("192.0.2.1") && !text.contains(signed.token.browser_marker()));
    }
    for _ in 0..4 {
        assert!(accounts.sign_in("sam", "wrong", &device).await.is_err());
    }
    s.api.notify().await.unwrap();
    assert!(fake.take().is_empty());
    let busy = s.db.write().await.unwrap();
    let fifth = tokio::time::timeout(Duration::from_secs(5), accounts.sign_in("sam", "wrong", &device)).await.unwrap();
    assert!(matches!(fifth, Err(accounts::AccountsError::WrongNameOrPassword)));
    drop(busy);
    assert!(matches!(
        accounts.sign_in("sam", "wrong", &device).await,
        Err(accounts::AccountsError::TooManyAttempts { .. })
    ));
    tokio::time::timeout(Duration::from_secs(5), async {
        while sqlx::query_scalar::<_, i64>("SELECT count(*) FROM notification_events WHERE kind='account_attacked'")
            .fetch_one(s.db.read())
            .await
            .unwrap()
            == 0
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    s.api.notify().await.unwrap();
    let sent = fake.take();
    assert_eq!(sent.len(), 3);
    for p in sent {
        assert_eq!(p.message["kind"], if p.endpoint == TABLET { "account_attacked" } else { "security" });
        assert_eq!(p.message["title"], "Too many sign-in attempts");
        assert_eq!(p.message["body"], "Open Bosh for details.");
    }

    // An app that says nothing of itself, through a named proxy that gave
    // no address for it.
    let unnamed = accounts::Device { address: Some(proxies::UNKNOWN_CLIENT), ..Default::default() };
    let at = tokyo.written(s.context.now_ms());
    accounts.jellyfin_sign_in("sam", password, &Default::default(), &unnamed).await.unwrap();
    s.api.notify().await.unwrap();
    let sent = fake.take();
    assert_eq!(sent.len(), 2);
    for p in sent {
        assert_eq!(p.message["link"], "/account/apps");
        assert_eq!(p.message["body"], format!("An app · Unknown location · {at}"));
    }
}

/// Sam's profile an administrator's, and what `queries` do, in one write.
async fn as_administrator(s: &Server, queries: &[&'static str]) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET role=1 WHERE id=?1")
        .bind(crate::downloads::SAM.profile)
        .execute(&mut *tx)
        .await
        .unwrap();
    for query in queries {
        sqlx::query(*query).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
}

/// An event for Sam, since `since`.
async fn event(s: &Server, kind: &str, subject: Option<Uuid>, detail: &str, since: i64) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO notification_events(profile,kind,subject,detail,since) VALUES(?1,?2,?3,?4,?5)")
        .bind(crate::downloads::SAM.profile)
        .bind(kind)
        .bind(subject)
        .bind(detail)
        .bind(since)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn kinds_told(s: &Server) -> Vec<String> {
    let now = s.context.now_ms();
    let stories = notifications::inbox::history(&s.db, crate::downloads::SAM.profile, now).await.unwrap();
    stories.into_iter().map(|story| story.kind).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_story_waiting_at_the_push_service_isnt_replaced_by_another() {
    let (s, fake) = pushing().await;
    as_administrator(&s, &[]).await;
    let now = s.context.now_ms();
    event(&s, "list_available", Some(s.work), "[]", now).await;
    event(&s, "update_available", None, "9.0.0", now).await;
    s.api.notify().await.unwrap();
    let to_phone: Vec<Pushed> = fake.take().into_iter().filter(|p| p.endpoint == PHONE).collect();
    assert_eq!(to_phone.len(), 2);
    assert_ne!(to_phone[0].headers["topic"], to_phone[1].headers["topic"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn security_is_pushed_past_the_hours_limit() {
    let (s, fake) = pushing().await;
    let now = s.context.now_ms();
    while notifications::inbox::reserve(&s.db, crate::downloads::SAM.profile, now, false).await.unwrap() {}
    event(&s, "list_available", Some(s.work), "[]", now).await;
    event(&s, "security", None, "password_changed", now).await;
    s.api.notify().await.unwrap();
    let sent = fake.take();
    assert_eq!(sent.len(), 2, "the phone and the laptop");
    assert!(sent.iter().all(|p| p.message["kind"] == "security"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_that_comes_and_goes_ends_with_the_right_word() {
    let s = server().await;
    as_administrator(&s, &["UPDATE locations SET offline_since=1"]).await;
    let board = integrations::HealthBoard::new();
    let start = s.context.now_ms();
    let offline = |since: Option<i64>| {
        let db = s.db.clone();
        async move {
            let mut tx = db.write().await.unwrap();
            sqlx::query("UPDATE locations SET offline_since=?1").bind(since).execute(&mut *tx).await.unwrap();
            tx.commit().await.unwrap();
        }
    };
    let details = async || -> Vec<String> {
        sqlx::query_scalar("SELECT detail FROM notification_events WHERE kind='location_offline' ORDER BY seq")
            .fetch_all(s.db.read())
            .await
            .unwrap()
    };
    // Back a minute after the alert, then gone again: still one incident.
    for (minute, since) in [(0, Some(1)), (1, None), (2, Some(1)), (9, None)] {
        offline(since).await;
        notifications::alerts::check(&s.db, start + minute * 60_000, &board).await.unwrap();
        assert_eq!(details().await, [""], "minute {minute}");
    }
    // Gone again a moment before recovery would be told.
    offline(Some(start + 9 * 60_000)).await;
    notifications::alerts::check(&s.db, start + 10 * 60_000, &board).await.unwrap();
    assert_eq!(details().await, [""]);
    offline(None).await;
    notifications::alerts::check(&s.db, start + 11 * 60_000, &board).await.unwrap();
    assert_eq!(details().await, ["", "recovered"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_not_used_now_leaves_no_alert_open() {
    let s = server().await;
    let failing = "INSERT INTO notification_failures(kind,subject,since,told) VALUES
        ('connection_unhealthy',x'00000000000000000000000000000001',1,1),
        ('connection_unhealthy',x'00000000000000000000000000000002',1,1),
        ('location_offline',x'00000000000000000000000000000001',1,1)";
    as_administrator(&s, &[failing]).await;
    let (kept, other) = (Uuid::from_u128(2), Uuid::from_u128(1));
    notifications::alerts::only_connections(&s.db, &[kept]).await.unwrap();
    let told = async |kind, id| notifications::alerts::told(&s.db, kind, id).await.unwrap();
    assert_eq!(told("connection_unhealthy", kept).await, Some(1));
    assert_eq!(told("connection_unhealthy", other).await, None);
    assert_eq!(told("location_offline", other).await, Some(1), "a location's, not a connection's");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_location_taken_away_while_offline_isnt_said_to_have_recovered() {
    let s = server().await;
    let gone = "INSERT INTO notification_failures(kind,subject,since,told) VALUES('location_offline',x'00000000000000000000000000000099',1,1)";
    as_administrator(&s, &[gone]).await;
    let board = integrations::HealthBoard::new();
    notifications::alerts::check(&s.db, s.context.now_ms(), &board).await.unwrap();
    assert!(notifications::alerts::told(&s.db, "location_offline", Uuid::from_u128(0x99)).await.unwrap().is_none());
    let left = "SELECT (SELECT count(*) FROM notification_failures WHERE kind='location_offline')
                     + (SELECT count(*) FROM notification_events WHERE kind='location_offline')";
    assert_eq!(sqlx::query_scalar::<_, i64>(left).fetch_one(s.db.read()).await.unwrap(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_daily_summary_leaves_out_scan_problems_that_went_away() {
    let s = server().await;
    as_administrator(&s, &[]).await;
    s.api.notify().await.unwrap();
    let days_ago = |s: &Server| s.context.now_ms() - 2 * notifications::inbox::DAY;
    event(&s, "scan_problems", None, "", days_ago(&s)).await;
    s.api.notify().await.unwrap();
    // Nor to the administrators' shared destination, which has a story of its own.
    let stories = "SELECT count(*) FROM notifications WHERE kind='summary'";
    assert_eq!(sqlx::query_scalar::<_, i64>(stories).fetch_one(s.db.read()).await.unwrap(), 0);
    as_administrator(&s, &["UPDATE locations SET unreadable='[\"/films/locked\"]'"]).await;
    event(&s, "scan_problems", None, "", days_ago(&s)).await;
    s.api.notify().await.unwrap();
    assert_eq!(kinds_told(&s).await, ["summary"]);
}
