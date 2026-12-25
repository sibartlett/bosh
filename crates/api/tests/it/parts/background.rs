use api::testing::background::BackgroundKindName;

#[test]
fn kinds_are_named() {
    assert_eq!(BackgroundKindName::parse("previews"), Some(BackgroundKindName::Previews));
    assert_eq!(BackgroundKindName::parse("markers"), None);
}
