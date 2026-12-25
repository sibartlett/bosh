use api::testing::queue::queue_error;
use axum::http::StatusCode;
use playback::queue::QueueError;

#[tokio::test]
async fn unreadable_limits_answer_with_their_own_reason() {
    let response = queue_error(QueueError::LimitsUnreadable("the household can't be read".into()));
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["details"]["why"], "limits_unreadable", "{body}");
}
