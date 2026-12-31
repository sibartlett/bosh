//! Outside requests against a local server standing in for the services.

#![allow(clippy::unwrap_used)]

use crate::common;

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
    assert_eq!(to_file.unwrap_err(), OutsideError::BadAddress);
    let looping = public.send(Call::get(start("/loop"))).await;
    assert!(matches!(&looping, Err(OutsideError::TooManyRedirects { .. })), "{looping:?}");
    assert!(looping.unwrap_err().to_string().contains(&REDIRECTS_AT_MOST.to_string()));
}

#[tokio::test]
async fn a_calls_headers_go_to_its_own_service_alone() {
    let addr = serve().await;
    let public = public_pinned(addr, "hunter2");
    let call = |path: &str| {
        let mut call = Call::get(url(&format!("http://public.test:{}{path}", addr.port())));
        call.headers.insert("x-api-key", "hunter2".parse().unwrap());
        call
    };
    let same = public.send(call("/to-same")).await.unwrap();
    assert_eq!(same.body, b"hunter2", "kept on its own service");
    let other = public.send(call("/to-other")).await.unwrap();
    assert_eq!(other.status, StatusCode::OK);
    assert!(other.body.is_empty(), "dropped on the way to another: {:?}", String::from_utf8_lossy(&other.body));

    // Which bytes are asked for says nothing private, and the answer is
    // another without it: that alone goes along.
    let mut part = call("/to-other");
    part.headers.insert("range", "bytes=0-9".parse().unwrap());
    assert_eq!(public.send(part).await.unwrap().body, b"bytes=0-9");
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

#[tokio::test]
async fn a_notifier_stops_at_the_first_redirect_even_with_local_reach() {
    let addr = serve().await;
    let mut call = Call::get(url(&format!("http://{addr}/to-loopback")));
    call.follow_redirects = false;
    let answer = client(Reach::Local).send(call).await.unwrap();
    assert!(answer.status.is_redirection());
}

#[tokio::test]
async fn a_notifier_can_cancel_after_waiting_for_the_budget() {
    let addr = serve().await;
    let call = Call::get(url(&format!("http://{addr}/ok")));
    let result = client(Reach::Local).send_if(call, async { false }).await;
    assert!(matches!(result, Err(OutsideError::Withdrawn)));
}

#[tokio::test]
async fn a_call_that_may_not_wait_for_the_budget_fails_unsent() {
    let addr = serve().await;
    let client = client(Reach::Local);
    client.budget().slow_down(Some(Duration::from_secs(600)));
    let call = Call::get(url(&format!("http://{addr}/ok"))).waiting_at_most(Duration::from_secs(10));
    let asked = client.send_if(call, async { panic!("never asked: there's no room") });
    let result = tokio::time::timeout(Duration::from_secs(5), asked).await.unwrap();
    assert!(matches!(result, Err(OutsideError::Busy)));
}
