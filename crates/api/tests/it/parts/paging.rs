use api::testing::paging::{AFTER_AT_MOST, PAGE, limit, read, read_keys, write, write_keys};
use uuid::Uuid;

#[test]
fn a_place_reads_as_it_was_written() {
    let id = Uuid::from_u128(7);
    assert_eq!(read(&write(id, "matrix")), Some((id, "matrix".to_owned())));
    assert_eq!(read(&write(id, "")), Some((id, String::new())));
    assert_eq!(read_keys::<(i64, String)>(&write_keys(id, &(5, "é"))), Some((id, (5, "é".to_owned()))));
    for bad in ["", "0", "zz", "00", &"0".repeat(31), &"0".repeat(AFTER_AT_MOST + 2)] {
        assert_eq!(read(bad), None, "{bad}");
    }
    // Keys of another shape aren't a place in this list.
    assert_eq!(read_keys::<(i64, String)>(&write_keys(id, &["a"])), None);
}

#[test]
fn a_limit_is_one_to_two_hundred() {
    assert_eq!(limit(None).ok(), Some(PAGE));
    assert_eq!(limit(Some(1)).ok(), Some(1));
    assert_eq!(limit(Some(200)).ok(), Some(200));
    for bad in [0, -1, 201, i64::MAX] {
        assert!(limit(Some(bad)).is_err(), "{bad}");
    }
}
