//! Outside requests against a local server standing in for the services.

#![allow(clippy::unwrap_used)]

mod common;

use std::time::Duration;

use common::{client, public_pinned, serve, url};
use integrations::outside::REDIRECTS_AT_MOST;
use integrations::{Call, OutsideError, Reach, StatusCode};

#[tokio::test]
async fn a_local_connection_reaches_the_local_network() {
    let addr = serve().await;
    let answer = client(Reach::Local).send(Call::get(url(&format!("http://{addr}/to-loopback")))).await.unwrap();
    assert_eq!(answer.status, StatusCode::OK);
    let agent = String::from_utf8(answer.body).unwrap();
    assert_eq!(agent, integrations::outside::USER_AGENT, "a generic user agent");
    assert!(agent.starts_with("Bosh/"));
}

#[tokio::test]
async fn a_public_connection_cant_reach_this_computer() {
    let addr = serve().await;
    let public = client(Reach::Public);
    let by_address = public.send(Call::get(url(&format!("http://{addr}/ok")))).await;
    assert!(matches!(by_address, Err(OutsideError::Forbidden { .. })), "{by_address:?}");
    let by_name = public.send(Call::get(url(&format!("http://localhost:{}/ok", addr.port())))).await;
    assert!(matches!(by_name, Err(OutsideError::Forbidden { .. })), "{by_name:?}");
}

#[tokio::test]
async fn a_public_connection_cant_be_redirected_to_the_local_network() {
    let addr = serve().await;
    let public = public_pinned(addr, "hunter2");
    let start = |path: &str| url(&format!("http://public.test:{}{path}", addr.port()));
    assert_eq!(public.send(Call::get(start("/ok"))).await.unwrap().status, StatusCode::OK, "the pinned name works");
    for path in ["/to-loopback", "/to-localhost"] {
        let redirected = public.send(Call::get(start(path))).await;
        assert!(matches!(redirected, Err(OutsideError::Forbidden { .. })), "{path}: {redirected:?}");
    }
    let to_file = public.send(Call::get(start("/to-file"))).await;
    assert!(to_file.is_err() || to_file.is_ok_and(|a| a.status == StatusCode::FOUND), "not followed");
    let looping = public.send(Call::get(start("/loop"))).await;
    assert!(
        matches!(&looping, Err(OutsideError::Failed { message, .. }) if message.contains(&REDIRECTS_AT_MOST.to_string())),
        "{looping:?}"
    );
}

#[tokio::test]
async fn answers_are_bounded_in_size_and_time() {
    let addr = serve().await;
    let local = client(Reach::Local);
    for path in ["/big", "/big-unsized"] {
        let big = local.send(Call::get(url(&format!("http://{addr}{path}"))).at_most(16 * 1024)).await;
        assert!(matches!(big, Err(OutsideError::TooLarge { at_most: 16384, .. })), "{path}: {big:?}");
    }
    let whole = local.send(Call::get(url(&format!("http://{addr}/big")))).await.unwrap();
    assert_eq!(whole.body.len(), 64 * 1024);

    let slow = local.send(Call::get(url(&format!("http://{addr}/slow"))).timeout(Duration::from_millis(200))).await;
    assert!(matches!(slow, Err(OutsideError::TimedOut { .. })), "{slow:?}");
}

#[tokio::test]
async fn a_429_slows_the_connection_down() {
    let addr = serve().await;
    let local = client(Reach::Local);
    let answer = local.send(Call::get(url(&format!("http://{addr}/limited")))).await.unwrap();
    assert_eq!(answer.status, StatusCode::TOO_MANY_REQUESTS);
    let reason = local.budget().degraded().unwrap();
    assert_eq!((reason.key.as_str(), reason.values["seconds"].as_str()), ("rate_limited", "7"));
}
