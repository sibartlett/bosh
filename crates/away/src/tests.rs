use std::sync::Arc;
use std::time::Duration;

use context::{ManualClock, SeededRandom};

use super::*;

const OWNER: Uuid = Uuid::from_u128(1);

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

async fn away() -> (Away, Arc<ManualClock>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_800_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let away = Away::open(db, context, Signer::from_seed(&[3; 32]).unwrap()).await.unwrap();
    (away, clock, dir)
}

/// The server started again on the same database, with the address its
/// environment sets.
async fn started(dir: &tempfile::TempDir, configured: Option<Address>) -> (Away, Option<Address>) {
    let db = Db::open(&dir.path().join("bosh.db")).await.unwrap();
    let signer = Signer::from_seed(&[3; 32]).unwrap();
    Away::with_configured(db, Context::system(), signer, configured).await.unwrap()
}

fn proxy(name: &str) -> Address {
    Address { way: Way::Proxy, name: Some(name.to_owned()) }
}

#[tokio::test]
async fn the_address_starts_home_only_and_is_kept() {
    let (away, _, dir) = away().await;
    assert_eq!(away.address(), Address::default());
    assert!(away.set(proxy("bosh.example.com"), OWNER).await.unwrap());
    assert!(!away.set(proxy("bosh.example.com"), OWNER).await.unwrap(), "the same changes nothing");
    let (again, _) = started(&dir, None).await;
    assert_eq!(again.address(), proxy("bosh.example.com"));
    assert_eq!(again.view().set_by, Some(OWNER));
    // Home only forgets the name.
    away.set(Address { way: Way::Home, name: Some("x.example.com".into()) }, OWNER).await.unwrap();
    assert_eq!(away.address(), Address::default());
}

#[tokio::test]
async fn the_environments_address_is_used_over_the_saved_one_which_comes_back() {
    let (away, _, dir) = away().await;
    away.set(proxy("saved.example.com"), OWNER).await.unwrap();
    let failed = |away: Away| async move {
        away.start_away(Lookup::Skipped, false).await.unwrap();
        away.told(Told::Unreachable).await.unwrap();
    };
    failed(away).await;
    let given = proxy("given.example.com");
    let (away, before) = started(&dir, Some(given.clone())).await;
    assert_eq!((away.address(), before), (given.clone(), Some(proxy("saved.example.com"))));
    let view = away.view();
    assert!(away.configured() && view.away.is_none(), "the check was of the other");
    let refused = away.set(proxy("typed.example.com"), OWNER).await;
    assert!(matches!(refused, Err(AwayError::Configured)), "{refused:?}");
    failed(away).await;

    let (away, before) = started(&dir, Some(given.clone())).await;
    assert!(before.is_none() && away.view().away.is_some(), "the same again keeps its checks");

    let (away, before) = started(&dir, None).await;
    assert_eq!((away.address(), before), (proxy("saved.example.com"), Some(given)));
    let view = away.view();
    assert!(!away.configured() && view.away.is_none());
    assert_eq!(view.set_by, Some(OWNER), "as it was saved");
    let (away, before) = started(&dir, None).await;
    assert!(before.is_none() && away.view().away.is_none());
}

#[tokio::test]
async fn no_offer_is_made_while_the_environment_sets_the_address() {
    let (away, _, dir) = away().await;
    drop(away);
    let at_home = Address { way: Way::HomeHttps, ..proxy("given.example.com") };
    let (away, _) = started(&dir, Some(at_home)).await;
    assert!(!away.offer(Occasion::Phone).await.unwrap(), "Settings can't change it");
    let (away, _) = started(&dir, None).await;
    assert!(away.offer(Occasion::Phone).await.unwrap(), "and that didn't use it up");
}

#[tokio::test]
async fn a_phone_away_checks_once_and_its_report_is_kept() {
    let (away, _, _dir) = away().await;
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    let open = away.start_away(Lookup::Skipped, false).await.unwrap().open.unwrap();
    assert_eq!(open.phase, Phase::Waiting);
    assert_eq!(open.code.len(), 7);
    let phone = ip("198.51.100.9");
    let started = away.phone_start(&open.id, phone, PhoneAt::Away).await.unwrap();
    assert_eq!(started, PhoneStarted::Check { id: open.id.clone(), name: "bosh.example.com".into() });
    assert_eq!(away.view().open.unwrap().phase, Phase::Running);
    assert_eq!(away.phone_start(&open.id, phone, PhoneAt::Away).await, Err(PhoneRefused::Expired), "used");
    assert!(away.may_download(&open.id));
    assert!(!away.may_download("another"));
    let found = PhoneReport { round_trip_ms: 84, mbps: 41.04, signed: Some(true), listed: 0 };
    let report = away.phone_report(&open.id, found).await.unwrap();
    assert_eq!(report.outcome, AwayOutcome::Passed);
    assert_eq!(report.mbps, Some(41.0));
    assert!(away.view().open.is_none());
    assert_eq!(away.view().away.unwrap().outcome, AwayOutcome::Passed);
    assert!(!away.may_download(&open.id), "not once it's done");
    assert_eq!(away.phone_report(&open.id, found).await, Err(PhoneRefused::Unknown));
}

#[tokio::test]
async fn a_report_says_what_failed() {
    let (away, _, _dir) = away().await;
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    for (found, outcome) in [
        (PhoneReport { round_trip_ms: 9, mbps: 3.1, signed: Some(true), listed: 0 }, AwayOutcome::Slow),
        (PhoneReport { round_trip_ms: 9, mbps: 50.0, signed: Some(false), listed: 0 }, AwayOutcome::OtherServer),
        (PhoneReport { round_trip_ms: 9, mbps: 50.0, signed: None, listed: 2 }, AwayOutcome::TakenForHome),
        (PhoneReport { round_trip_ms: 9, mbps: f64::NAN, signed: None, listed: 0 }, AwayOutcome::Slow),
    ] {
        let open = away.start_away(Lookup::Skipped, false).await.unwrap().open.unwrap();
        away.phone_start(&open.code.to_lowercase(), ip("198.51.100.9"), PhoneAt::Away).await.unwrap();
        assert_eq!(away.phone_report(&open.id, found).await.unwrap().outcome, outcome, "{found:?}");
    }
}

#[tokio::test]
async fn a_phone_at_home_tries_again_and_one_taken_for_home_ends_the_check() {
    let (away, _, _dir) = away().await;
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    let open = away.start_away(Lookup::Skipped, false).await.unwrap().open.unwrap();
    let started = away.phone_start(&open.code, ip("192.168.1.20"), PhoneAt::Lan).await.unwrap();
    assert!(matches!(started, PhoneStarted::AtHome { .. }));
    assert_eq!(away.view().open.unwrap().phase, Phase::AtHome);
    away.show_again();
    assert_eq!(away.view().open.unwrap().phase, Phase::Waiting);
    let started = away.phone_start(&open.code, ip("192.168.65.1"), PhoneAt::CountsHome).await.unwrap();
    assert_eq!(started, PhoneStarted::TakenForHome { name: "bosh.example.com".into(), seen: ip("192.168.65.1") });
    assert!(away.view().open.is_none());
    let report = away.view().away.unwrap();
    assert_eq!((report.outcome, report.seen.as_deref()), (AwayOutcome::TakenForHome, Some("192.168.65.1")));
}

#[tokio::test]
async fn a_phone_a_proxy_hides_may_try_again_with_its_counts_kept() {
    let (away, clock, _dir) = away().await;
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    // The home's own public address says nothing of a phone behind a proxy there.
    let home = ip("203.0.113.7");
    let nonce = away.start_home(None).unwrap();
    let network = ArrivalNetwork::Public;
    away.arrived(
        &nonce,
        Arrival { client: Some(home), via: None, untrusted: None, silent: None, network, learnable: true },
    );
    away.finish_home(&nonce, true).await.unwrap();
    assert!(away.is_home_public(home));

    let open = away.start_away(Lookup::Skipped, false).await.unwrap().open.unwrap();
    let wrong = if open.code == "AAA-AAA" { "CCC-CCC" } else { "AAA-AAA" };
    for _ in 1..WRONG_CODES_AT_MOST {
        assert!(away.phone_start(wrong, home, PhoneAt::Untrusted(home)).await.is_err());
    }
    let told = away.phone_start(&open.id, home, PhoneAt::Untrusted(home)).await.unwrap();
    assert_eq!(told, PhoneStarted::ThroughProxy { name: "bosh.example.com".into() });
    assert_eq!(away.untrusted(), Some(home));
    assert_eq!(away.view().open.unwrap().phase, Phase::ThroughProxy);
    clock.advance(Duration::from_secs(300));
    away.proxy_trusted(|ip| ip == home);
    let again = away.view().open.unwrap();
    assert_eq!((again.opened_at, again.until), (open.opened_at + 300_000, open.until + 300_000));
    assert!(away.phone_start(wrong, home, PhoneAt::Away).await.is_err());
    assert!(away.view().open.is_none(), "one wrong code more closes it, as before");

    // One that ran out isn't opened again.
    let open = away.start_away(Lookup::Skipped, false).await.unwrap().open.unwrap();
    away.phone_start(&open.id, home, PhoneAt::Untrusted(home)).await.unwrap();
    clock.advance(Duration::from_secs(600));
    away.proxy_trusted(|_| true);
    assert!(away.view().open.is_none());
}

#[tokio::test]
async fn a_result_that_says_a_proxy_hid_the_phone_raises_no_alert() {
    let (away, _, _dir) = away().await;
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    away.checked(&away.view(), Lookup::Found(vec![ip("203.0.113.7")])).await.unwrap();
    let through = ip("127.0.0.1");
    for at in [PhoneAt::Untrusted(through), PhoneAt::Silent(through)] {
        let open = away.start_away(Lookup::Skipped, false).await.unwrap().open.unwrap();
        away.phone_start(&open.id, through, at).await.unwrap();
        assert!(!away.view().away.unwrap().outcome.passed());
        assert_eq!(away.incident(), Some(None), "{at:?}");
    }
}

#[tokio::test]
async fn a_check_runs_out_and_guessed_codes_close_it() {
    let (away, clock, _dir) = away().await;
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    let open = away.start_away(Lookup::Skipped, false).await.unwrap().open.unwrap();
    clock.advance(Duration::from_secs(601));
    assert!(away.view().open.is_none());
    assert_eq!(away.phone_start(&open.id, ip("198.51.100.9"), PhoneAt::Away).await, Err(PhoneRefused::Unknown));

    let open = away.start_away(Lookup::Skipped, false).await.unwrap().open.unwrap();
    for _ in 0..WRONG_CODES_AT_MOST {
        let wrong = if open.code == "AAA-AAA" { "CCC-CCC" } else { "AAA-AAA" };
        assert_eq!(away.phone_start(wrong, ip("198.51.100.9"), PhoneAt::Away).await, Err(PhoneRefused::Unknown));
    }
    assert!(away.view().open.is_none(), "too many wrong codes close it");
    assert_eq!(away.phone_start(&open.code, ip("198.51.100.9"), PhoneAt::Away).await, Err(PhoneRefused::Unknown));
}

#[tokio::test]
async fn the_name_is_looked_up_first() {
    let (away, _, _dir) = away().await;
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    let view = away.start_away(Lookup::NotFound, false).await.unwrap();
    assert!(view.open.is_none());
    assert_eq!(view.away.unwrap().outcome, AwayOutcome::NotFound);
    // Without the home's address known, where it leads says nothing.
    let view = away.start_away(Lookup::Found(vec![ip("198.51.100.24")]), false).await.unwrap();
    assert!(view.open.is_some());
    // Forced, a phone checks anyway.
    assert!(away.start_away(Lookup::NotFound, true).await.unwrap().open.is_some());
}

#[tokio::test]
async fn the_long_way_is_learned_from_the_check_from_home() {
    let (away, _, _dir) = away().await;
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    let nonce = away.start_home(None).unwrap();
    let home = ip("203.0.113.7");
    let arrival = Arrival {
        client: Some(home),
        via: None,
        untrusted: None,
        silent: None,
        network: ArrivalNetwork::Public,
        learnable: true,
    };
    away.arrived(&nonce, arrival);
    away.note_long_way("Living room TV".into());
    let report = away.finish_home(&nonce, true).await.unwrap();
    assert_eq!(report.outcome, HomeOutcome::LongWay);
    assert_eq!(report.long_way.len(), 1);
    assert!(away.is_home_public(home));
    assert!(matches!(away.finish_home(&nonce, true).await, Err(AwayError::Gone)), "once");

    // Now the home's address is known, a name leading elsewhere is a caution.
    let view = away.start_away(Lookup::Found(vec![ip("198.51.100.24")]), false).await.unwrap();
    assert_eq!(view.away.as_ref().unwrap().outcome, AwayOutcome::Elsewhere);
    away.checked(&view, Lookup::Found(vec![ip("198.51.100.24")])).await.unwrap();
    assert_eq!(away.view().daily.unwrap().result, Resolution::Elsewhere);
    away.checked(&view, Lookup::Found(vec![home, ip("198.51.100.24")])).await.unwrap();
    assert_eq!(away.view().daily.unwrap().result, Resolution::Found);
    // And a phone from the home's address is at home.
    let open = away.start_away(Lookup::Found(vec![home]), false).await.unwrap().open.unwrap();
    assert!(matches!(away.phone_start(&open.id, home, PhoneAt::Away).await, Ok(PhoneStarted::AtHome { .. })));
}

#[tokio::test]
async fn the_check_from_home_says_how_the_browser_came() {
    let (away, _, _dir) = away().await;
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    for (arrival, reached, outcome) in [
        (Some((Some("192.168.1.20"), None, ArrivalNetwork::Home)), true, HomeOutcome::Passed),
        (Some((Some("100.101.7.20"), None, ArrivalNetwork::Tailscale)), true, HomeOutcome::Tailscale),
        (Some((Some("127.0.0.1"), Some("127.0.0.1"), ArrivalNetwork::Home)), true, HomeOutcome::Proxy),
        (Some((Some("10.8.0.5"), None, ArrivalNetwork::Private)), true, HomeOutcome::OtherNetwork),
        (Some((Some("192.168.1.20"), None, ArrivalNetwork::Home)), false, HomeOutcome::Unreachable),
        (None, true, HomeOutcome::Unreachable),
    ] {
        let nonce = away.start_home(None).unwrap();
        if let Some((client, untrusted, network)) = arrival {
            let arrival = Arrival {
                client: client.map(ip),
                via: None,
                untrusted: untrusted.map(ip),
                silent: None,
                network,
                learnable: true,
            };
            away.arrived(&nonce, arrival);
        }
        assert_eq!(away.finish_home(&nonce, reached).await.unwrap().outcome, outcome);
    }
}

#[tokio::test]
async fn a_hidden_browser_that_cant_open_the_name_may_be_away() {
    let (away, _, _dir) = away().await;
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    let nonce = away.start_home(Some(ip("127.0.0.1"))).unwrap();
    let report = away.finish_home(&nonce, false).await.unwrap();
    assert_eq!((report.outcome, report.proxy.as_deref()), (HomeOutcome::ProxySilent, Some("127.0.0.1")));
}

#[tokio::test]
async fn a_new_address_clears_the_checks() {
    let (away, _, _dir) = away().await;
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    away.told(Told::Certificate).await.unwrap();
    assert!(away.view().away.is_some());
    away.start_away(Lookup::Skipped, false).await.unwrap();
    away.set(proxy("media.example.org"), OWNER).await.unwrap();
    let view = away.view();
    assert!(view.away.is_none() && view.open.is_none());
}

#[tokio::test]
async fn home_https_has_no_check_from_away() {
    let (away, _, _dir) = away().await;
    away.set(Address { way: Way::HomeHttps, name: Some("bosh.example.com".into()) }, OWNER).await.unwrap();
    assert!(matches!(away.start_away(Lookup::Skipped, false).await, Err(AwayError::NotAway)));
    assert!(away.start_home(None).is_ok());
}

#[tokio::test]
async fn each_address_is_limited() {
    let (away, clock, _dir) = away().await;
    let (one, two) = (ip("198.51.100.1"), ip("198.51.100.2"));
    for _ in 0..10 {
        assert!(away.allow(one, Limited::Phone));
    }
    assert!(!away.allow(one, Limited::Phone));
    assert!(away.allow(two, Limited::Phone), "another address has its own");
    assert!(away.allow(one, Limited::Answer), "and another route");
    clock.advance(Duration::from_secs(60));
    assert!(away.allow(one, Limited::Phone), "a new minute");
}

#[test]
fn an_address_is_matched_as_asked_for() {
    let address = proxy("bosh.example.com");
    assert!(address.is("bosh.example.com"));
    assert!(address.is("Bosh.Example.com."));
    assert!(address.is("bosh.example.com:443"));
    assert!(!address.is("bosh.example.com:8443"));
    assert!(!address.is("192.168.1.10:2674"));
    assert!(proxy("bosh.example.com:8443").is("bosh.example.com:8443"));
    // A proxy passing on `$host` drops the port.
    assert!(proxy("bosh.example.com:8443").is("bosh.example.com"));
    assert!(!proxy("bosh.example.com:8443").is("bosh.example.com:9443"));
    assert!(!proxy("bosh.example.com:8443").is("bosh.example.com:443"));
    assert!(!Address::default().is("bosh.example.com"));
}

#[tokio::test]
async fn an_address_a_proxy_hides_is_not_learned() {
    let (away, _, _dir) = away().await;
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    let nonce = away.start_home(None).unwrap();
    let edge = ip("198.51.100.9");
    away.arrived(
        &nonce,
        Arrival {
            client: Some(edge),
            via: None,
            untrusted: None,
            silent: None,
            network: ArrivalNetwork::Public,
            learnable: false,
        },
    );
    assert_eq!(away.finish_home(&nonce, true).await.unwrap().outcome, HomeOutcome::LongWay);
    assert!(!away.is_home_public(edge));
}

#[tokio::test]
async fn a_rate_limit_counts_an_ipv6_network_as_one() {
    let (away, _, _dir) = away().await;
    let per_minute = Limited::Answer.per_minute();
    for n in 0..per_minute {
        assert!(away.allow(ip(&format!("2001:db8:1:2::{:x}", n + 1)), Limited::Answer));
    }
    assert!(!away.allow(ip("2001:db8:1:2::ffff"), Limited::Answer), "one /64");
    assert!(away.allow(ip("2001:db8:1:3::1"), Limited::Answer), "another /64");
}

#[tokio::test]
async fn daily_checks_keep_the_phone_check_and_forget_a_replaced_address() {
    let (away, clock, _dir) = away().await;
    assert!(away.due(true).is_none());
    assert!(away.offer(Occasion::Quick).await.unwrap());
    assert!(!away.offer(Occasion::Quick).await.unwrap());
    away.set(proxy("media.example.org"), OWNER).await.unwrap();
    assert!(!away.offer(Occasion::Phone).await.unwrap());
    let open = away.start_away(Lookup::Skipped, true).await.unwrap().open;
    let first = away.due(false).unwrap();
    away.checked(&first, Lookup::NotFound).await.unwrap();
    assert_eq!(away.view().open, open);
    assert!(!away.view().daily.unwrap().repeated);
    let away =
        Away::open(away.0.db.clone(), away.0.context.clone(), Signer::from_seed(&[3; 32]).unwrap()).await.unwrap();
    assert!(away.due(false).is_none());
    clock.advance(Duration::from_secs(86400));
    let next = away.due(false).unwrap();
    away.checked(&next, Lookup::Skipped).await.unwrap();
    assert_eq!(away.view().daily.unwrap().result, Resolution::Timeout);
    away.checked(&away.due(true).unwrap(), Lookup::Found(vec![ip("192.168.0.1")])).await.unwrap();
    assert!(away.view().daily.unwrap().failed_since.is_none());
    away.set(Address::default(), OWNER).await.unwrap();
    away.checked(&next, Lookup::NotFound).await.unwrap();
    assert!(away.view().daily.is_none());
    assert!(!away.offer(Occasion::Quick).await.unwrap());
    assert!(away.offer(Occasion::Phone).await.unwrap());
}

#[tokio::test]
async fn failures_alert_after_a_day_and_recovery_shows_sooner() {
    let (away, clock, _dir) = away().await;
    assert_eq!(away.incident(), Some(None), "Home only");
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    assert_eq!(away.incident(), None, "not looked up yet");
    let look = async |lookup| away.checked(&away.due(true).unwrap(), lookup).await.unwrap();
    let minutes = |n: u64| clock.advance(Duration::from_secs(n * 60));
    // A router restarting: the networks change twice within a minute.
    look(Lookup::NotFound).await;
    minutes(1);
    look(Lookup::Skipped).await;
    assert_eq!(away.incident(), None);
    assert!(away.due(false).is_none());
    minutes(15);
    assert!(away.due(false).is_some(), "a failure is looked at again soon");
    look(Lookup::Found(vec![ip("192.168.0.1")])).await;
    assert_eq!(away.incident(), Some(None));
    minutes(15);
    assert!(away.due(false).is_none(), "found: tomorrow");
    // The server off for a weekend between two failures.
    look(Lookup::NotFound).await;
    minutes(48 * 60);
    look(Lookup::NotFound).await;
    assert_eq!(away.incident(), None);
    // A day of failures.
    let since = away.view().daily.unwrap().failed_since.unwrap();
    for quarter in 0..96 {
        minutes(15);
        assert_eq!(away.incident(), None, "{quarter}");
        look(if quarter % 2 == 0 { Lookup::NotFound } else { Lookup::Skipped }).await;
        // Off for a night partway: the day goes on from where it was.
        if quarter == 40 {
            minutes(6 * 60);
            look(Lookup::NotFound).await;
        }
    }
    assert_eq!(away.incident(), Some(Some(since + 6 * 60 * 60 * 1000)));
    let again =
        Away::open(away.0.db.clone(), away.0.context.clone(), Signer::from_seed(&[3; 32]).unwrap()).await.unwrap();
    assert_eq!(again.incident(), away.incident(), "a restart keeps it");
    // Another address that fails too leaves the alert as it is; found, it's over.
    away.set(proxy("media.example.org"), OWNER).await.unwrap();
    assert_eq!(away.incident(), None);
    look(Lookup::NotFound).await;
    assert_eq!(away.incident(), None);
    look(Lookup::Found(vec![ip("192.168.0.1")])).await;
    assert_eq!(away.incident(), Some(None));
}

#[tokio::test]
async fn a_name_leading_elsewhere_is_a_caution_and_never_an_alert() {
    let (away, clock, _dir) = away().await;
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    let nonce = away.start_home(None).unwrap();
    let client = Some(ip("203.0.113.7"));
    let network = ArrivalNetwork::Public;
    away.arrived(&nonce, Arrival { client, via: None, untrusted: None, silent: None, network, learnable: true });
    away.finish_home(&nonce, true).await.unwrap();
    let elsewhere = || Lookup::Found(vec![ip("198.51.100.24")]);
    // A day of failures, then a name that's found: the alert is over.
    for lookup in std::iter::repeat_n(Lookup::NotFound, 97) {
        clock.advance(Duration::from_secs(15 * 60));
        away.checked(&away.due(false).unwrap(), lookup).await.unwrap();
    }
    assert!(matches!(away.incident(), Some(Some(_))));
    for _ in 0..200 {
        clock.advance(Duration::from_secs(15 * 60));
        away.checked(&away.due(false).expect("looked at again soon"), elsewhere()).await.unwrap();
        assert_eq!(away.incident(), Some(None));
    }
    assert_eq!(away.view().daily.unwrap().result, Resolution::Elsewhere);
}

#[tokio::test]
async fn a_look_from_before_the_clock_was_set_back_doesnt_hold_the_next() {
    let (away, clock, _dir) = away().await;
    away.set(proxy("bosh.example.com"), OWNER).await.unwrap();
    clock.advance(Duration::from_secs(30 * 86400));
    away.checked(&away.due(false).unwrap(), Lookup::NotFound).await.unwrap();
    let back = Context::new(Arc::new(ManualClock::at_unix_secs(1_800_000_000)), Arc::new(SeededRandom::new(7)));
    let away = Away::open(away.0.db.clone(), back, Signer::from_seed(&[3; 32]).unwrap()).await.unwrap();
    away.checked(&away.due(false).unwrap(), Lookup::NotFound).await.unwrap();
    let daily = away.view().daily.unwrap();
    assert_eq!(daily.failed_since, Some(daily.at));
    assert!(away.due(false).is_none());
}

#[tokio::test]
async fn a_tailscale_name_isnt_looked_up() {
    let (away, _, _dir) = away().await;
    away.set(proxy("bosh.tail1234.ts.net"), OWNER).await.unwrap();
    away.checked(&away.due(false).unwrap(), Lookup::NotFound).await.unwrap();
    // As an earlier version left it: looked up, and failing.
    let mut tx = away.0.db.write().await.unwrap();
    sqlx::query("UPDATE away_address SET way = 'tailscale'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let away =
        Away::open(away.0.db.clone(), away.0.context.clone(), Signer::from_seed(&[3; 32]).unwrap()).await.unwrap();
    assert!(away.due(true).is_none());
    assert!(away.view().daily.is_none());
    assert_eq!(away.incident(), Some(None));
}
