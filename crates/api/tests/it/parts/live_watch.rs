use api::testing::live_watch::is_file_name;

#[test]
fn only_the_transcoders_own_names_are_files() {
    assert!(is_file_name("index.m3u8"));
    assert!(is_file_name("s000123.ts"));
    for bad in ["", "..", "../index.m3u8", "a/b.ts", "index", ".hidden", "a.b.ts", "a%2fb.ts"] {
        assert!(!is_file_name(bad), "{bad}");
    }
}
