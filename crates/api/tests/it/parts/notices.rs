use api::testing::notices::{NAME_AT_MOST, short_name};

#[test]
fn a_shows_name_is_one_short_line() {
    assert_eq!(short_name(" Harbor\r\n Lights\t").as_deref(), Some("Harbor Lights"));
    assert_eq!(short_name(" \n"), None);
    let whole = "é".repeat(NAME_AT_MOST);
    assert_eq!(short_name(&whole).as_ref(), Some(&whole));
    assert_eq!(short_name(&format!("{whole}é")), Some(format!("{whole}…")));
}
