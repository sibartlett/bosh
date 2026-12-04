//! DB-IP's list: off until turned on, downloaded, checked, swapped in,
//! looked for each month, and out of date when updates fail.

use places::testing::TestList;
use places::{Change, Maker, Month, Place, Source, State, Updated};

use crate::common::{Answer, DAY, HOUR, ip, made, places_on, setup};

fn on() -> Change {
    Change { on: Some(true), ..Change::default() }
}

#[tokio::test]
async fn off_by_default_networks_are_named_and_countries_wait_for_a_list() {
    let s = setup().await;
    s.served.list("2026-12", &TestList::dbip(made("2026-12")));
    let status = s.places.status();
    assert!(!status.on);
    assert_eq!(status.state, State::Off);
    assert_eq!(s.places.place(ip("192.168.1.34")), Place::Home);
    assert_eq!(s.places.place(ip("127.0.0.1")), Place::Home);
    assert_eq!(s.places.place(ip("10.8.0.6")), Place::Private);
    assert_eq!(s.places.place(ip("100.100.1.1")), Place::Tailscale);
    assert_eq!(s.places.place(ip("203.0.113.42")), Place::None, "no list: away from home");
    assert_eq!(s.places.update().await, Updated::Nothing, "off: nothing is downloaded");
    assert!(!s.dir.path().join("places").exists());
}

#[tokio::test]
async fn turned_on_it_downloads_this_months_list_and_places_countries() {
    let s = setup().await;
    s.served.list("2026-12", &TestList::dbip(made("2026-12")));
    let status = s.places.change(on()).await.unwrap();
    assert_eq!(status.source, Source::DbIp);
    assert_eq!(status.state, State::Downloading(None));
    assert_eq!(s.places.update().await, Updated::Downloaded(Month { year: 2026, month: 12 }));
    let status = s.places.status();
    assert_eq!(status.state, State::Ready);
    let list = status.list.unwrap();
    assert_eq!(list.maker, Maker::DbIp);
    assert_eq!(list.month, Some(Month { year: 2026, month: 12 }));
    assert_eq!(list.credit.text, "IP Geolocation by DB-IP");
    assert!(status.updated.is_some());
    match s.places.place(ip("203.0.113.42")) {
        Place::Country { code, by } => {
            assert_eq!(code, "PT");
            assert_eq!(by.link.as_deref(), Some("https://db-ip.com"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(s.places.place(ip("198.51.100.9")), Place::None, "not in the list");
    assert_eq!(s.places.place_of("[::ffff:81.2.69.142]:52000").map(|p| matches!(p, Place::Country { .. })), Some(true));
    assert!(s.dir.path().join("places/list.mmdb").is_file());
    assert!(!s.dir.path().join("places/list.mmdb.part").exists());
    assert_eq!(s.places.update().await, Updated::Nothing, "this month's is in");

    // After a restart, the list is read from the data folder.
    let again = places_on(&s.context, &s.db, &s.dir, s.addr, None).await;
    assert!(matches!(again.place(ip("203.0.113.42")), Place::Country { .. }));
    assert_eq!(again.status().state, State::Ready);
}

#[tokio::test]
async fn before_this_months_list_is_out_last_months_is_used_and_the_new_one_looked_for_daily() {
    let s = setup().await;
    s.served.list("2026-11", &TestList::dbip(made("2026-11")));
    s.places.change(on()).await.unwrap();
    assert_eq!(s.places.update().await, Updated::Downloaded(Month { year: 2026, month: 11 }));
    assert_eq!(s.places.status().state, State::Ready);
    assert!(s.places.status().failure.is_none(), "a list not out yet isn't a failure");

    // December's isn't out: looked for once a day.
    assert_eq!(s.places.update().await, Updated::NotYet(Month { year: 2026, month: 12 }));
    assert_eq!(s.places.update().await, Updated::Nothing, "not again the same day");
    s.served.list("2026-12", &TestList::dbip(made("2026-12")).network("203.0.113.0", 24, "ES"));
    s.clock.advance(DAY);
    assert_eq!(s.places.update().await, Updated::Downloaded(Month { year: 2026, month: 12 }));
    assert!(matches!(s.places.place(ip("203.0.113.42")), Place::Country { code, .. } if code == "ES"));
}

#[tokio::test]
async fn a_failed_download_tries_again_in_an_hour_then_daily_and_says_why() {
    let s = setup().await;
    s.served.set("2026-12", Answer::Status(500));
    s.places.change(on()).await.unwrap();
    assert!(matches!(s.places.update().await, Updated::Failed(_)));
    let status = s.places.status();
    assert_eq!(status.state, State::Failed);
    assert_eq!(status.failure.as_deref(), Some("answer"));
    let first = status.failing_since.unwrap();
    let next = status.next_try.unwrap();
    assert_eq!(next - first, 3_600_000, "the first retry is in an hour");

    assert_eq!(s.places.update().await, Updated::Nothing, "not before its next try");
    s.clock.advance(HOUR);
    assert!(matches!(s.places.update().await, Updated::Failed(_)));
    let status = s.places.status();
    assert_eq!(status.failing_since, Some(first), "failing since the first");
    assert_eq!(status.next_try.unwrap() - (first + 3_600_000), 86_400_000, "then daily");

    // Try now forgets the wait; a list that comes clears the failure.
    s.served.list("2026-12", &TestList::dbip(made("2026-12")));
    s.places.try_now().await.unwrap();
    assert_eq!(s.places.update().await, Updated::Downloaded(Month { year: 2026, month: 12 }));
    let status = s.places.status();
    assert_eq!(status.state, State::Ready);
    assert_eq!((status.failure, status.failing_since, status.next_try), (None, None, None));
}

#[tokio::test]
async fn what_isnt_a_list_never_replaces_the_one_in_use() {
    let s = setup().await;
    s.served.list("2026-11", &TestList::dbip(made("2026-11")));
    s.places.change(on()).await.unwrap();
    s.places.update().await;
    let before = std::fs::read(s.dir.path().join("places/list.mmdb")).unwrap();
    for bad in [
        Answer::File(b"<html>not today</html>".to_vec()),
        Answer::File(crate::common::gzip(b"not a list")),
        Answer::File(crate::common::gzip(&TestList::empty(made("2026-12")).bytes())),
    ] {
        s.served.set("2026-12", bad);
        s.places.try_now().await.unwrap();
        assert!(matches!(s.places.update().await, Updated::Failed(_)));
        assert_eq!(s.places.status().failure.as_deref(), Some("notAList"));
        assert_eq!(s.places.status().state, State::Ready, "the old list stays in use");
        assert!(matches!(s.places.place(ip("203.0.113.42")), Place::Country { .. }));
        assert_eq!(std::fs::read(s.dir.path().join("places/list.mmdb")).unwrap(), before);
    }
}

#[tokio::test]
async fn two_months_without_an_update_the_list_is_out_of_date_but_still_used() {
    let s = setup().await;
    s.served.list("2026-12", &TestList::dbip(made("2026-12")));
    s.places.change(on()).await.unwrap();
    s.places.update().await;
    s.served.clear();
    s.served.set("2027-01", Answer::Status(503));
    s.served.set("2027-02", Answer::Status(503));
    // January: failing, but a month behind isn't out of date.
    s.clock.advance(DAY * 31);
    assert!(matches!(s.places.update().await, Updated::Failed(_)));
    assert_eq!(s.places.status().state, State::Ready);
    // February: two months since December's.
    s.clock.advance(DAY * 31);
    assert!(matches!(s.places.update().await, Updated::Failed(_)));
    let status = s.places.status();
    assert_eq!(status.state, State::Stale);
    assert!(status.failing_since.is_some());
    assert!(matches!(s.places.place(ip("203.0.113.42")), Place::Country { .. }), "places still come from it");
}

#[tokio::test]
async fn turning_it_off_deletes_the_list_and_places_go_at_once() {
    let s = setup().await;
    s.served.list("2026-12", &TestList::dbip(made("2026-12")));
    s.places.change(on()).await.unwrap();
    s.places.update().await;
    assert!(s.dir.path().join("places/list.mmdb").exists());
    let status = s.places.change(places::Change { on: Some(false), ..Default::default() }).await.unwrap();
    assert_eq!(status.state, State::Off);
    assert!(status.list.is_none());
    assert!(!s.dir.path().join("places/list.mmdb").exists());
    assert_eq!(s.places.place(ip("203.0.113.42")), Place::None);
    let again = places_on(&s.context, &s.db, &s.dir, s.addr, None).await;
    assert_eq!(again.status().state, State::Off, "off is kept");
}

#[tokio::test]
async fn turning_it_on_queues_the_download_at_once_each_time() {
    let s = setup().await;
    let jobs = jobs::Jobs::builder(s.context.clone(), s.db.clone()).build();
    s.places.set_jobs(jobs.clone());
    let queued = || async { jobs.queued(places::jobs::UPDATE, &[String::new()]).await.unwrap() };
    assert!(queued().await.is_empty());
    s.places.change(on()).await.unwrap();
    assert_eq!(queued().await, vec![String::new()], "turned on: queued, not left to the hourly check");
    for job in jobs.list(10).await.unwrap() {
        jobs.cancel(job.id).await.unwrap();
    }
    assert!(queued().await.is_empty());
    s.places.change(places::Change { on: Some(false), ..Default::default() }).await.unwrap();
    s.places.change(on()).await.unwrap();
    assert_eq!(queued().await, vec![String::new()], "and again when turned on again");
}

#[tokio::test]
async fn a_try_due_in_a_few_minutes_is_made_by_the_check_before_it() {
    let s = setup().await;
    s.served.set("2026-12", Answer::Status(500));
    s.places.change(on()).await.unwrap();
    assert!(matches!(s.places.update().await, Updated::Failed(_)));
    // The hourly check comes a moment before the hour the try set.
    s.clock.advance(HOUR - std::time::Duration::from_secs(60));
    assert!(matches!(s.places.update().await, Updated::Failed(_)), "tried, not left for another hour");
}
