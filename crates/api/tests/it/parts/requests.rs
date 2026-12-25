use api::Viewer;
use api::testing::requests::{going, seasons_waiting, who_asked};
use catalog::{Asked, WantListed};
use uuid::Uuid;

fn want(state: &str, progress: Option<f64>) -> WantListed {
    WantListed {
        id: Uuid::nil(),
        work: Uuid::nil(),
        kind: "episode".into(),
        root: Uuid::nil(),
        title: String::new(),
        root_title: String::new(),
        season: Some(1),
        number: Some(1),
        to_air: false,
        library: Uuid::nil(),
        reason: "request".into(),
        state: state.into(),
        note: (state == "failed").then(|| "download_failed".into()),
        progress,
        done_at: None,
        since: 0,
        until: None,
        ended: None,
        by: Vec::new(),
    }
}

#[test]
fn a_request_goes_as_its_wants_do() {
    assert_eq!(going(&[]).state, "requested");
    assert_eq!(going(&[want("met", None), want("met", None)]).state, "available");
    let failed = going(&[want("met", None), want("failed", None), want("downloading", Some(0.5))]);
    assert_eq!((failed.state, failed.failure.as_deref()), ("failed", Some("download_failed")));
    let on_its_way = going(&[want("downloading", Some(0.5)), want("downloading", Some(1.0)), want("wanted", None)]);
    assert_eq!((on_its_way.state, on_its_way.progress), ("downloading", Some(0.75)));
    assert_eq!(going(&[want("searching", None), want("met", None)]).state, "searching");
    assert_eq!(going(&[want("wanted", None), want("met", None)]).state, "requested");
}

#[test]
fn a_season_asked_for_beside_coming_episodes_waits_until_what_is_out_is_here() {
    let asked = Asked { seasons: [1].into(), ..Asked::coming() };
    let to_air = WantListed { to_air: true, ..want("wanted", None) };
    let another = WantListed { season: Some(2), ..want("wanted", None) };
    assert!(seasons_waiting(&asked, &[want("met", None), want("wanted", None), to_air.clone()]), "partly here");
    assert!(!seasons_waiting(&asked, &[want("met", None), to_air, another]), "all that's out of it is here");
    assert!(!seasons_waiting(&Asked::coming(), &[want("wanted", None)]), "no season asked for");
}

#[test]
fn a_member_sees_only_itself_among_who_asked() {
    let (me, them) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let member = Viewer { account: Uuid::nil(), profile: me, admin: false };
    assert_eq!(who_asked(vec![me, them], &member), vec![me]);
    assert_eq!(who_asked(vec![them], &member), Vec::<Uuid>::new());
    let admin = Viewer { admin: true, ..member };
    assert_eq!(who_asked(vec![me, them], &admin), vec![me, them]);
}
