use api::testing::scan_status::{seen_only, status_of};
use uuid::Uuid;

fn progress(to_read: u64, read: u64, reading_since: Option<i64>) -> scan::ScanProgress {
    scan::ScanProgress {
        library: Uuid::from_u128(1),
        location: Uuid::from_u128(2),
        started: 1_000,
        first: false,
        listed: true,
        found: 1000,
        to_read,
        read,
        grouped: 1000 - to_read + read,
        reading_since,
    }
}

#[test]
fn the_time_left_is_told_once_the_pace_is_known() {
    let counts = catalog::LibraryCounts::default();
    assert_eq!(status_of(&[], 0, counts).seconds_left, None, "nothing runs");
    // 100 of 400 read in 20 seconds: 60 seconds for the 300 left.
    let one = progress(400, 100, Some(10_000));
    let status = status_of(&[one], 30_000, counts);
    assert!(status.scanning && status.listed);
    assert_eq!(status.seconds_left, Some(60));
    assert_eq!(status.started.as_deref(), Some("1970-01-01T00:00:01Z"));
    assert_eq!(status_of(&[one], 15_000, counts).seconds_left, None, "too soon to tell");
    assert_eq!(status_of(&[progress(400, 0, None)], 30_000, counts).seconds_left, None);
    assert_eq!(status_of(&[progress(400, 400, Some(10_000))], 30_000, counts).seconds_left, Some(0));
    // Two scans: both must be told, and they run side by side.
    let both = status_of(&[one, progress(400, 0, None)], 30_000, counts);
    assert_eq!((both.seconds_left, both.found, both.read), (None, 2000, 100));
    let quicker = progress(400, 300, Some(10_000));
    assert_eq!(status_of(&[one, quicker], 30_000, counts).seconds_left, Some(60));
    let unlisted = scan::ScanProgress { listed: false, ..progress(0, 0, None) };
    assert_eq!(status_of(&[unlisted], 30_000, counts).seconds_left, None, "still listing");
}

#[test]
fn a_profile_whose_limits_hide_works_is_told_only_of_the_files_it_sees() {
    let counts = catalog::LibraryCounts { files: 120, identified: 100, fetched: 90 };
    let status = seen_only(status_of(&[progress(400, 100, Some(10_000))], 30_000, counts));
    assert!(status.scanning && status.listed);
    assert_eq!((status.found, status.to_read, status.read, status.grouped), (120, 0, 0, 120));
    assert_eq!(status.seconds_left, None);
    assert_eq!((status.files, status.identified, status.fetched), (120, 100, 90));
}

#[test]
fn a_library_fills_while_one_of_its_scans_is_a_first() {
    let counts = catalog::LibraryCounts::default();
    assert!(!status_of(&[], 0, counts).first);
    let later = progress(0, 0, None);
    assert!(!status_of(&[later], 0, counts).first);
    let first = scan::ScanProgress { first: true, ..later };
    assert!(status_of(&[later, first], 0, counts).first);
}
