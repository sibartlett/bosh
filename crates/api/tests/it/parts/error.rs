use i18n::Text;

use api::testing::error::body as body_of;
use api::{ApiError, ErrorCode};

#[test]
fn a_field_that_failed_is_said_in_the_message_and_its_details() {
    let error = ApiError::invalid("name", "catalog.invalid.nameEmpty");
    let body = body_of(&error, "en");
    assert_eq!(body["code"], "invalid");
    assert_eq!(body["message"], "A name can't be empty.");
    assert_eq!(body["details"]["fields"]["name"], "A name can't be empty.");

    let with_more = ApiError::invalid("name", "catalog.invalid.nameEmpty")
        .with_details(serde_json::json!({ "reason": "tmdb.key_refused" }));
    let body = body_of(&with_more, "en");
    assert_eq!(body["details"]["reason"], "tmdb.key_refused", "machine fields stay as they are");
    assert_eq!(body["details"]["fields"]["name"], "A name can't be empty.");

    let plain = body_of(&ApiError::not_found(), "en");
    assert!(plain.get("details").is_none());
    assert_eq!(plain["message"], "There's nothing here.");
}

#[test]
fn words_go_in_where_their_names_are() {
    let error = ApiError::new(ErrorCode::Invalid, Text::new("connections.settings.missing").with("name", "key"));
    assert_eq!(body_of(&error, "en")["message"], "The setting “key” is needed.");
}
