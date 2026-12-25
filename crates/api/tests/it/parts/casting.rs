use api::testing::casting::cast_error;
use axum::http::StatusCode;
use cast::CastError;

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
