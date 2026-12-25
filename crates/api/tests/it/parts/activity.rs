use api::testing::activity::{ActivityTotals, totals};

#[test]
fn totals_count_only_what_is_listed() {
    assert_eq!(totals(&[], &places::Home::default()), ActivityTotals::default());
}
