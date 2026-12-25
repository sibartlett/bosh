use api::ApiError;
use api::testing::language::{Lang, localized};
use axum::extract::FromRequestParts;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use http_body_util::BodyExt;

use crate::sso::json;

#[tokio::test]
async fn an_errors_words_are_written_again_and_other_answers_left_alone() {
    let written = localized(ApiError::not_found().into_response(), Lang("en"));
    assert_eq!(written.status(), StatusCode::NOT_FOUND);
    assert!(written.headers().get(header::CONTENT_LENGTH).is_none(), "the length is the new body's");
    let body = json(written).await;
    assert_eq!(body["message"], "There's nothing here.");

    let other = localized((StatusCode::OK, "as it is").into_response(), Lang("en"));
    assert_eq!(other.into_body().collect().await.unwrap().to_bytes(), "as it is");
}

#[tokio::test]
async fn a_request_that_skipped_the_layer_goes_by_its_header() {
    let request = axum::http::Request::builder().header("accept-language", "de, en;q=0.1").body(()).unwrap();
    let (mut parts, ()) = request.into_parts();
    assert_eq!(Lang::from_request_parts(&mut parts, &()).await.unwrap(), Lang("en"));
    parts.extensions.insert(Lang("en"));
    assert_eq!(Lang::from_request_parts(&mut parts, &()).await.unwrap(), Lang("en"));
}
