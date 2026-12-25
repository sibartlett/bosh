use api::testing::manage::poster_address;

#[test]
fn a_candidates_poster_is_served_by_its_name_only() {
    assert_eq!(
        poster_address("tmdb", "https://image.tmdb.org/t/p/w780/abc_D-1.jpg").as_deref(),
        Some("/api/v1/metadata/posters/tmdb/abc_D-1.jpg")
    );
    for bad in ["https://x/.env", "https://x/a b.jpg", "https://x/", "https://x/a%2F.jpg"] {
        assert_eq!(poster_address("tmdb", bad), None, "{bad}");
    }
}
