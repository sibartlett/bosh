use api::testing::casting::{cast_error, didnt_play, not_made, off_air};
use axum::http::StatusCode;
use cast::{CastError, OnChannel};

use crate::sso::json;

#[tokio::test]
async fn a_device_that_wants_a_pin_is_named() {
    let response = cast_error(CastError::PairingNeeded { device: "Den".into() });
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = json(response).await;
    assert_eq!((&body["code"], &body["details"]["device"]["name"]), (&"pairing_needed".into(), &"Den".into()));
}

#[tokio::test]
async fn a_cast_its_caster_stopped_says_so() {
    let response = cast_error(CastError::Stopped);
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = json(response).await;
    assert_eq!((&body["code"], &body["details"]["reason"]), (&"cast_failed".into(), &"stopped".into()));
}

#[tokio::test]
async fn a_channel_off_air_or_refused_is_named_so_a_step_can_go_on_from_it() {
    let channel = OnChannel { id: uuid::Uuid::from_u128(7), name: "Nine".into(), number: Some("102".into()) };
    let response = didnt_play(channel.clone(), "casting.failed.didntPlay");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = json(response).await;
    assert_eq!((&body["code"], &body["details"]["channel"]["name"]), (&"cast_failed".into(), &"Nine".into()));
    let response = not_made(channel.clone());
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = json(response).await;
    assert_eq!((&body["code"], &body["details"]["channel"]["name"]), (&"unavailable".into(), &"Nine".into()));
    let response = off_air(channel.clone(), true);
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = json(response).await;
    assert_eq!((&body["code"], &body["details"]["reason"]), (&"unavailable".into(), &"offline".into()));
    assert_eq!(body["details"]["channel"]["id"], channel.id.to_string());
    assert_eq!(body["details"]["stopped"], true);
}
