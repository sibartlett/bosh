use api::testing::watched::{from_undo, undo};
use catalog::WatchedMark;

#[test]
fn undo_reads_back_what_it_wrote() {
    let watched = WatchedMark { watched: true, times_watched: 3, last_watched: Some(1_795_000_000_123) };
    for (was, after) in [(WatchedMark::default(), watched), (watched, WatchedMark::default())] {
        assert_eq!(from_undo(&undo(was, after, 4)), Some((was, after, 4)));
    }
    for bad in [
        "",
        "w1",
        "w2.0.-.w0.0.-.0",
        "w1.-1.-.w0.0.-.0",
        "w1.1.-5.w0.0.-.0",
        "w1.1.-.w0.0.-.x",
        "w1.1.-.w0.0.-.-1",
        "w1.1.-.w0.0.-.0.0",
        "x1.1.-.w0.0.-.0",
        "w0.0.-",
        "w0.0.-.w0.0.-",
    ] {
        assert_eq!(from_undo(bad), None, "{bad}");
    }
}
