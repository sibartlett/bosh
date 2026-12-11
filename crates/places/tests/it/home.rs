//! The server's networks: read at start, and again each minute off the
//! request path (ops.md#places-for-addresses).

use std::sync::Arc;
use std::time::Duration;

use places::{Options, Places};

use crate::common::setup;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_servers_networks_are_read_again_in_the_background() {
    let s = setup().await;
    // This computer's, not a test's.
    let budget = integrations::Budget::new(s.context.clone(), integrations::Limits::default());
    let http = integrations::OutsideClient::new(
        s.context.clone(),
        integrations::Reach::Public,
        budget,
        integrations::Redactor::default(),
    )
    .unwrap();
    let places = Places::new(s.context.clone(), s.db.clone(), http, Options::new(s.dir.path().join("own")));
    places.load().await.unwrap();
    let read = places.home();
    assert!(Arc::ptr_eq(&read, &places.home()), "kept within the minute");
    s.clock.advance(Duration::from_secs(61));
    // A request past the minute goes on with the networks it has…
    assert!(Arc::ptr_eq(&read, &places.home()), "never waiting for the read");
    // …while they're read again behind it.
    let mut again = places.home();
    for _ in 0..500 {
        if !Arc::ptr_eq(&read, &again) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        again = places.home();
    }
    assert!(!Arc::ptr_eq(&read, &again), "read again");
    assert!(Arc::ptr_eq(&again, &places.home()), "and kept for the next minute");
}
