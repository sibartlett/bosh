use api::testing::notices::worker::{TRANSCODER_STARTS_WITHIN, Watch};

#[test]
fn a_server_still_starting_has_no_transcoder_yet() {
    let mut watch = Watch::default();
    assert!(!watch.should_have_transcoder(5));
    assert!(!watch.should_have_transcoder(4 + TRANSCODER_STARTS_WITHIN));
    assert!(watch.should_have_transcoder(5 + TRANSCODER_STARTS_WITHIN));
    let mut watch = Watch::default();
    watch.had_transcoder = true;
    assert!(watch.should_have_transcoder(5), "one that was there is missed at once");
}
