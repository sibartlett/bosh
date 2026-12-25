use api::testing::show_marks::from_token;
use api::testing::watched::undo;
use catalog::{Mark, WatchedMark};
use uuid::Uuid;

#[test]
fn an_undo_reads_back_its_episodes() {
    let one = Uuid::from_u128(7);
    let watched = WatchedMark { watched: true, times_watched: 1, last_watched: Some(5) };
    let token = format!("{}:{}", one.simple(), undo(WatchedMark::default(), watched, 1));
    let read = from_token(&token).unwrap();
    assert_eq!(read, vec![(one, Mark::Restore { mark: WatchedMark::default(), after: watched, changes: 1 })]);
    assert_eq!(from_token(""), Some(Vec::new()));
    for bad in ["x", "nope:w0.0.-.w0.0.-.0", &format!("{}:w9", one.simple()), &format!("{}", one.simple())] {
        assert_eq!(from_token(bad), None, "{bad}");
    }
}
