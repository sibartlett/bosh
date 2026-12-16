//! Signing in through real providers: Authelia and Authentik, started in
//! Docker by `tests/providers/run.sh` (as CI's single sign-on job does).
//! Each test skips, passing, when its provider's address isn't set, so a
//! plain `cargo nextest run` without Docker runs none of them.
//!
//!   crates/oidc/tests/providers/run.sh     (needs Docker; Linux or macOS)
//!
//! The test plays the browser: it starts a sign-in, signs in at the
//! provider through the provider's own API as its login page would, and
//! hands the callback's parameters to the kind, as the server would.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;

use accounts::sso::{Ask, Callback, FlowSecrets, Kind, KindError, KindProvider, VerifiedIdentity};
use context::{Context, ManualClock, SeededRandom};
use integrations::{Budget, Limits, OutsideClient, Reach, Redactor};
use oidc::Oidc;
use reqwest::header::{COOKIE, LOCATION, SET_COOKIE};
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const REDIRECT: &str = "https://bosh.example/api/v1/auth/sso/callback";
const CLIENT_ID: &str = "bosh";
const CLIENT_SECRET: &str = "bosh-test-secret";
const USER: &str = "ada";
const PASSWORD: &str = "bosh-test-password";

/// A provider the run script started, from its environment.
struct Provider {
    issuer: String,
    /// Where its name is pinned, for an HTTPS provider with a name of the
    /// test's own.
    pin: Option<(String, SocketAddr)>,
    /// The test's certificate authority, which signed its certificate.
    ca: Option<Vec<u8>>,
}

impl Provider {
    fn from_env(name: &str) -> Option<Self> {
        let Ok(issuer) = std::env::var(format!("BOSH_OIDC_{name}_ISSUER")) else {
            eprintln!("BOSH_OIDC_{name}_ISSUER isn't set: skipped (crates/oidc/tests/providers/run.sh runs it)");
            return None;
        };
        let pin = std::env::var(format!("BOSH_OIDC_{name}_PIN")).ok().map(|addr| {
            let host = Url::parse(&issuer).unwrap().host_str().unwrap().to_owned();
            (host, addr.parse().unwrap())
        });
        let ca = std::env::var("BOSH_OIDC_CA").ok().map(|path| std::fs::read(path).unwrap());
        Some(Self { issuer, pin, ca })
    }

    /// The kind, reaching the provider as the server would (its name
    /// pinned, the test's authority trusted).
    fn oidc(&self, context: &Context) -> Oidc {
        let budget = || Budget::new(context.clone(), Limits::default());
        let pins: Vec<(&str, SocketAddr)> = self.pin.iter().map(|(h, a)| (h.as_str(), *a)).collect();
        let secure = match &self.ca {
            Some(ca) => OutsideClient::trusting(context.clone(), Reach::Local, budget(), &pins, ca).unwrap(),
            None => OutsideClient::new(context.clone(), Reach::Local, budget(), Redactor::default()).unwrap(),
        };
        let private = OutsideClient::new(context.clone(), Reach::Private, budget(), Redactor::default()).unwrap();
        Oidc::with_clients(context.clone(), secure, private)
    }

    /// A browser of the test's own: cookies kept, redirects not followed.
    fn browser(&self) -> Browser {
        let mut builder = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy();
        if let Some((host, addr)) = &self.pin {
            builder = builder.resolve(host, *addr);
        }
        if let Some(ca) = &self.ca {
            builder = builder.add_root_certificate(reqwest::Certificate::from_pem(ca).unwrap());
        }
        Browser { client: builder.build().unwrap(), cookies: BTreeMap::new() }
    }
}

/// What a browser keeps between requests: its cookies, by name (each test
/// talks to one host).
struct Browser {
    client: reqwest::Client,
    cookies: BTreeMap<String, String>,
}

struct Answer {
    status: reqwest::StatusCode,
    location: Option<String>,
    body: Value,
}

impl Browser {
    async fn send(&mut self, request: reqwest::RequestBuilder) -> Answer {
        let cookies = self.cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
        let request = if cookies.is_empty() { request } else { request.header(COOKIE, cookies) };
        let response = request.send().await.unwrap();
        for set in response.headers().get_all(SET_COOKIE) {
            let pair = set.to_str().unwrap().split(';').next().unwrap();
            if let Some((name, value)) = pair.split_once('=') {
                self.cookies.insert(name.trim().to_owned(), value.trim().to_owned());
            }
        }
        let status = response.status();
        let location = response.headers().get(LOCATION).map(|l| l.to_str().unwrap().to_owned());
        let url = response.url().clone();
        let location = location.map(|l| url.join(&l).unwrap().to_string());
        let body = response.json().await.unwrap_or(Value::Null);
        Answer { status, location, body }
    }

    async fn get(&mut self, url: &str) -> Answer {
        let request = self.client.get(url).header("accept", "application/json, text/html");
        self.send(request).await
    }

    /// Follows redirects from `url` until one goes back to Bosh: that
    /// one's address, or where they stopped.
    async fn follow(&mut self, url: &str) -> Result<String, String> {
        let mut at = url.to_owned();
        for _ in 0..12 {
            if at.starts_with(REDIRECT) {
                return Ok(at);
            }
            match self.get(&at).await.location {
                Some(next) => at = next,
                None => return Err(at),
            }
        }
        Err(at)
    }
}

fn context() -> Context {
    // The real time: the provider's tokens are issued now.
    #[allow(clippy::disallowed_methods)]
    let now = std::time::SystemTime::now();
    Context::new(Arc::new(ManualClock::new(now)), Arc::new(SeededRandom::new(9)))
}

fn flow(seed: u8) -> FlowSecrets {
    let hex = |c: u8| format!("{c:02x}").repeat(32);
    FlowSecrets { state: hex(seed), nonce: hex(seed + 1), verifier: hex(seed + 2) }
}

fn callback(back: &str) -> Callback {
    let params = Url::parse(back).unwrap().query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
    Callback { params }
}

struct Signing {
    oidc: Oidc,
    settings: Value,
}

impl Signing {
    async fn new(provider: &Provider) -> Self {
        let oidc = provider.oidc(&context());
        let settings = oidc.check(&json!({ "issuer": provider.issuer, "client_id": CLIENT_ID })).await.unwrap();
        Self { oidc, settings }
    }

    fn provider(&self, secret: &'static str) -> KindProvider<'_> {
        KindProvider { id: Uuid::nil(), settings: &self.settings, secret: Some(secret), redirect: REDIRECT }
    }

    async fn start(&self, flow: &FlowSecrets, ask: Ask) -> String {
        self.oidc.start(self.provider(CLIENT_SECRET), flow, ask).await.unwrap()
    }

    async fn finish(
        &self,
        flow: &FlowSecrets,
        back: &str,
        secret: &'static str,
    ) -> Result<VerifiedIdentity, KindError> {
        self.oidc.finish(self.provider(secret), flow, &callback(back)).await
    }
}

fn signed_in_as_ada(identity: &VerifiedIdentity) {
    assert!(!identity.subject.is_empty());
    assert_eq!(identity.name.as_deref(), Some(USER));
    assert!(identity.groups.iter().any(|g| g == "bosh-admins"), "{:?}", identity.groups);
    assert!(identity.auth_time.is_some(), "auth_time, for confirming");
    assert!(identity.sign_out_hint.is_some());
}

/// Signs in at Authelia as its login page does: its first factor, then
/// on to where it says.
async fn authelia_sign_in(browser: &mut Browser, issuer: &str, authorize: &str) -> String {
    let login = browser.get(authorize).await.location.expect("Authelia sends the browser to its login page");
    let flow_id = Url::parse(&login).unwrap().query_pairs().find(|(k, _)| k == "flow_id").map(|(_, v)| v.into_owned());
    let body = json!({
        "username": USER, "password": PASSWORD, "keepMeLoggedIn": false,
        "targetURL": authorize, "flow": "openid_connect", "flowID": flow_id,
    });
    let request = browser.client.post(format!("{issuer}/api/firstfactor")).header("origin", issuer).json(&body);
    let signed_in = browser.send(request).await;
    assert!(signed_in.status.is_success(), "Authelia's first factor: {} {}", signed_in.status, signed_in.body);
    let next = signed_in.body["data"]["redirect"].as_str().map_or(authorize.to_owned(), str::to_owned);
    browser.follow(&next).await.unwrap_or_else(|at| panic!("Authelia didn't send the browser back: stopped at {at}"))
}

#[tokio::test]
async fn authelia_signs_in() {
    let Some(provider) = Provider::from_env("AUTHELIA") else { return };
    let signing = Signing::new(&provider).await;
    let mut browser = provider.browser();

    let first = flow(1);
    let authorize = signing.start(&first, Ask::default()).await;
    let back = authelia_sign_in(&mut browser, &provider.issuer, &authorize).await;
    let identity = signing.finish(&first, &back, CLIENT_SECRET).await.unwrap();
    signed_in_as_ada(&identity);

    // A wrong secret: the client is turned down.
    let second = flow(4);
    let authorize = signing.start(&second, Ask::default()).await;
    let back = browser.follow(&authorize).await.unwrap();
    assert!(matches!(signing.finish(&second, &back, "wrong").await, Err(KindError::TurnedDown(_))));
}

/// Runs an Authentik flow through its executor API, as its flow page
/// does, answering each stage: where it sends the browser after.
async fn authentik_flow(browser: &mut Browser, base: &Url, page: &str) -> String {
    let page = Url::parse(page).unwrap();
    let slug = page.path_segments().unwrap().filter(|s| !s.is_empty()).nth(2).unwrap().to_owned();
    let mut executor = base.join(&format!("/api/v3/flows/executor/{slug}/")).unwrap();
    executor.query_pairs_mut().append_pair("query", page.query().unwrap_or_default());
    let mut answered = browser.get(executor.as_str()).await;
    for _ in 0..8 {
        // The executor answers a POST with a redirect to read the next
        // stage, and a finished flow with a redirect onward.
        while let Some(next) = answered.location.clone().filter(|_| answered.status.is_redirection()) {
            if !next.contains("/api/v3/flows/executor/") {
                return next;
            }
            answered = browser.get(&next).await;
        }
        let challenge = answered.body;
        let component = challenge["component"].as_str().unwrap_or_default().to_owned();
        let answer = match component.as_str() {
            "xak-flow-redirect" => return base.join(challenge["to"].as_str().unwrap()).unwrap().to_string(),
            "ak-stage-identification" => json!({ "component": component, "uid_field": USER, "password": PASSWORD }),
            "ak-stage-password" => json!({ "component": component, "password": PASSWORD }),
            "ak-stage-user-login" => json!({ "component": component, "remember_me": false }),
            "ak-stage-consent" => json!({ "component": component, "token": challenge["token"] }),
            _ => panic!("an Authentik stage the test doesn't answer: {challenge}"),
        };
        let mut request = browser.client.post(executor.as_str()).json(&answer);
        if let Some(csrf) = browser.cookies.get("authentik_csrf") {
            request = request.header("x-authentik-csrf", csrf.clone());
        }
        answered = browser.send(request).await;
    }
    panic!("Authentik's flow didn't end: {}", answered.body);
}

/// Signs in at Authentik: through its authentication flow, then its
/// authorization flow, back to Bosh.
async fn authentik_sign_in(browser: &mut Browser, authorize: &str) -> String {
    let base = Url::parse(authorize).unwrap();
    let mut at = authorize.to_owned();
    for _ in 0..6 {
        match browser.follow(&at).await {
            Ok(back) => return back,
            Err(page) if page.contains("/if/flow/") => at = authentik_flow(browser, &base, &page).await,
            Err(other) => panic!("Authentik stopped at {other}"),
        }
    }
    panic!("Authentik didn't send the browser back");
}

#[tokio::test]
async fn authentik_signs_in() {
    let Some(provider) = Provider::from_env("AUTHENTIK") else { return };
    let signing = Signing::new(&provider).await;
    let mut browser = provider.browser();

    let first = flow(1);
    let authorize = signing.start(&first, Ask::default()).await;
    let back = authentik_sign_in(&mut browser, &authorize).await;
    let identity = signing.finish(&first, &back, CLIENT_SECRET).await.unwrap_or_else(|err| panic!("{err:?} at {back}"));
    signed_in_as_ada(&identity);

    // Confirming: the provider signs the person in again, and says when.
    let fresh = flow(4);
    let authorize = signing.start(&fresh, Ask { fresh: true, show_sign_in: false }).await;
    let back = authentik_sign_in(&mut browser, &authorize).await;
    let again = signing.finish(&fresh, &back, CLIENT_SECRET).await.unwrap();
    assert_eq!(again.subject, identity.subject);
    assert!(again.auth_time >= identity.auth_time);
}
