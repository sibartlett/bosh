use api::testing::choice_orders::ChoiceOrders;
use uuid::Uuid;

#[test]
fn the_page_whose_last_change_is_oldest_makes_way() {
    let page = |n: u128| (Uuid::nil(), Uuid::nil(), Uuid::from_u128(n));
    let mut orders = ChoiceOrders::default();
    orders.take(page(1), 4, [true, false, false], 2);
    orders.take(page(2), 1, [false, true, false], 2);
    // Page 1 chooses again: page 2's change is the oldest now.
    orders.take(page(1), 5, [false, false, true], 2);
    assert_eq!(orders.standing(&page(1)), [4, 0, 5]);
    orders.take(page(3), 1, [true, true, true], 2);
    assert_eq!(orders.standing(&page(2)), [0, 0, 0], "page 2 made way");
    assert_eq!(orders.standing(&page(1)), [4, 0, 5], "page 1 kept");
    assert_eq!(orders.standing(&page(3)), [1, 1, 1]);
    // A later choice of a part is kept over an earlier one taken after it.
    orders.take(page(3), 0, [true, false, false], 2);
    assert_eq!(orders.standing(&page(3)), [1, 1, 1]);
    assert_eq!((orders.pages.len(), orders.by_last.len()), (2, 2));
}
