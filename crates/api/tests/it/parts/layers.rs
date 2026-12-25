use std::collections::HashSet;

use api::testing::layers::{KeyedRoutes, in_the_error_shape, keyed_routes};
use axum::body::Body;
use axum::http::{Method, StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::sso::json;

#[tokio::test]
async fn axums_own_errors_take_the_apis_shape() {
    let plain = Response::builder()
        .status(StatusCode::PAYLOAD_TOO_LARGE)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::RETRY_AFTER, "5")
        .body(Body::from("length limit exceeded"))
        .unwrap();
    let shaped = in_the_error_shape(plain);
    assert_eq!(shaped.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(shaped.headers()[header::CONTENT_TYPE], "application/json");
    assert_eq!(shaped.headers()[header::RETRY_AFTER], "5", "other headers stay");
    let body = json(shaped).await;
    assert_eq!(body["code"], "too_large");

    let ok = in_the_error_shape(StatusCode::NO_CONTENT.into_response());
    assert_eq!(ok.status(), StatusCode::NO_CONTENT, "successes are left alone");
}

#[test]
fn the_operations_opened_by_a_key_are_those_the_document_says() {
    let document: serde_json::Value = serde_json::from_str(&api::openapi_json()).unwrap();
    let mut said = HashSet::new();
    for (path, operations) in document["paths"].as_object().unwrap() {
        for (method, operation) in operations.as_object().unwrap() {
            if operation["x-access"] == "key" {
                said.insert((method.to_ascii_uppercase().parse().unwrap(), path.clone()));
            }
        }
    }
    let keyed = keyed_routes();
    assert!(keyed.has(&Method::POST, "/api/v1/automation/hooks/{connection}/{key}"), "{keyed:?}");
    assert_eq!(keyed, KeyedRoutes(said));
}
