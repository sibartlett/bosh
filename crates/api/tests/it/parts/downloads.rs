use api::testing::downloads::percent;

#[test]
fn a_files_name_is_percent_encoded() {
    assert_eq!(percent("Heat (1995) - 720p.mp4"), "Heat%20%281995%29%20-%20720p.mp4");
    assert_eq!(percent("Amélie"), "Am%C3%A9lie");
}
