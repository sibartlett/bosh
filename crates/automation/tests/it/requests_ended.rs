//! Requests for a whole show, or its coming episodes, once the show has
//! ended: ready while they're kept, and let go as a season's are.

use std::time::Duration;

use automation::{Ask, EpisodesAsked, WantChange};
use catalog::Access;
use tokio::sync::broadcast::Receiver;
use uuid::Uuid;

use crate::requests::{hidden, set_wants};
use crate::requests_merged::monitored;
use crate::{
    ALEX, DAY, HEAT, SAM, SHOW, Setup, arrives, ask, asker, episode, leaves, movies, season_of, shows, sql, states,
};

/// The rest of [`shows`]'s episodes: the first is here already.
const MISSING: [(u32, u32); 3] = [(1, 2), (2, 1), (2, 2)];

pub(crate) async fn status(setup: &Setup, status: &str) {
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("UPDATE works SET status = ?2 WHERE id = ?1").bind(SHOW).bind(status).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

/// The hourly upkeep, once automation's clock is `days` from the start.
pub(crate) async fn upkeep_on(setup: &Setup, days: i64) {
    let at = u64::try_from(setup.now + days * DAY).unwrap();
    setup.clock.set(std::time::UNIX_EPOCH + Duration::from_millis(at));
    setup.automation.forget().await;
}

/// A third season is listed, with one episode: that one.
pub(crate) async fn third_season(setup: &Setup, date: Option<&str>) -> Uuid {
    let mut tx = setup.db.write().await.unwrap();
    crate::work(&mut tx, season_of(3), "season", Some(SHOW), SHOW, Some(3), None).await;
    crate::work(&mut tx, episode(3, 1), "episode", Some(season_of(3)), SHOW, Some(1), date).await;
    tx.commit().await.unwrap();
    episode(3, 1)
}

fn all_met() -> Vec<(Uuid, String)> {
    MISSING.map(|(s, n)| (episode(s, n), "met".to_owned())).to_vec()
}

async fn left(setup: &Setup) -> Vec<Uuid> {
    setup.automation.requests(None).await.unwrap().into_iter().map(|r| r.id).collect()
}

/// How many arrivals are waiting to be told of.
async fn to_tell(setup: &Setup) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM notification_events WHERE kind = 'requests'")
        .fetch_one(setup.db.read())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_whole_ended_shows_request_stays_ready_until_its_let_go() {
    let setup = shows().await;
    status(&setup, "ended").await;
    let everything = Access::everything();
    let made = setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap().request;
    for ((season, number), day) in MISSING.into_iter().zip([1, 2, 20]) {
        arrives(&setup, episode(season, number), day).await;
    }
    upkeep_on(&setup, 45).await;
    assert_eq!(states(&setup, made, &everything).await, all_met(), "though two came over 30 days ago");
    // One is deleted, its file and all: as a season's does, it reads the same.
    leaves(&setup, episode(2, 1)).await;
    setup.automation.read(setup.connection, true).await.unwrap();
    upkeep_on(&setup, 49).await;
    assert_eq!(states(&setup, made, &everything).await, all_met(), "nor is it asked for again");

    upkeep_on(&setup, 51).await;
    assert!(left(&setup).await.is_empty(), "30 days after the last came");
    assert!(setup.wants().await.is_empty());
}

#[tokio::test]
async fn a_show_that_ends_gives_its_requests_back_what_arrived() {
    let setup = shows().await;
    status(&setup, "continuing").await;
    let made = setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap().request;
    let alexs = setup.automation.request(&asker(ALEX), &ask(SHOW)).await.unwrap().request;
    for ((season, number), day) in MISSING.into_iter().zip([1, 2, 20]) {
        arrives(&setup, episode(season, number), day).await;
    }
    let everything = Access::everything();
    upkeep_on(&setup, 40).await;
    assert_eq!(states(&setup, made, &everything).await.len(), 1, "a show still running forgets after 30 days");
    upkeep_on(&setup, 55).await;
    assert_eq!(states(&setup, made, &everything).await.len(), 0);
    assert_eq!(left(&setup).await.len(), 2, "and its requests stay for what's to come");

    // Its last episodes come as it ends.
    let last = third_season(&setup, Some("2999-01-01")).await;
    setup.automation.read(setup.connection, true).await.unwrap();
    status(&setup, "ended").await;
    let told = to_tell(&setup).await;
    let mut changes = setup.automation.changes();
    upkeep_on(&setup, 56).await;
    let mut changed: Vec<_> = std::iter::from_fn(|| changes.try_recv().ok()).map(|c| (c.work, c.state)).collect();
    changed.sort();
    changed.dedup();
    assert_eq!(changed, all_met(), "an open page asks again");
    let mut here = all_met();
    here.push((last, "searching".to_owned()));
    for request in [made, alexs] {
        assert_eq!(states(&setup, request, &everything).await, here, "all it asked for, but what was here before");
    }
    // Whoever doesn't see the last has all of it.
    let limited = hidden(&setup, &[last]).await.access;
    assert_eq!(states(&setup, made, &limited).await, all_met());
    assert_eq!(to_tell(&setup).await, told, "none of it is news");
    let wants = setup.wants().await;
    assert!(wants.iter().all(|w| w.by == [SAM, ALEX]), "shared, as they were: {wants:?}");
    let since: Vec<_> = wants.iter().filter_map(|w| w.ended).collect();
    assert_eq!(since.iter().max(), Some(&(setup.now + 20 * DAY)), "since they came");

    arrives(&setup, last, 60).await;
    upkeep_on(&setup, 89).await;
    assert_eq!(left(&setup).await.len(), 2);
    upkeep_on(&setup, 91).await;
    assert!(left(&setup).await.is_empty());
}

#[tokio::test]
async fn a_request_that_went_back_to_waiting_after_its_show_ended_is_let_go() {
    for asked in [EpisodesAsked::All, EpisodesAsked::Coming] {
        let setup = shows().await;
        status(&setup, "continuing").await;
        let ask = Ask { episodes: Some(asked), ..ask(SHOW) };
        let made = setup.automation.request(&asker(SAM), &ask).await.unwrap().request;
        for (season, number) in MISSING {
            arrives(&setup, episode(season, number), 1).await;
        }
        // Everything it wanted was forgotten.
        upkeep_on(&setup, 40).await;
        assert!(states(&setup, made, &Access::everything()).await.is_empty());
        assert_eq!(left(&setup).await.len(), 1);
        status(&setup, "canceled").await;
        upkeep_on(&setup, 41).await;
        assert!(left(&setup).await.is_empty(), "{asked:?}");
    }
}

#[tokio::test]
async fn an_ended_shows_request_stays_for_what_isnt_here() {
    let setup = shows().await;
    status(&setup, "ended").await;
    let made = setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap().request;
    for (season, number) in MISSING {
        arrives(&setup, episode(season, number), 1).await;
    }
    // A new season is announced, with no date yet, and Sonarr can't be read.
    let new = third_season(&setup, None).await;
    upkeep_on(&setup, 40).await;
    assert_eq!(left(&setup).await, [made], "it asks for that too");

    setup.automation.read(setup.connection, true).await.unwrap();
    upkeep_on(&setup, 41).await;
    let mut waiting = all_met();
    waiting.push((new, "searching".to_owned()));
    assert_eq!(states(&setup, made, &Access::everything()).await, waiting);
    // What failed stays with it 30 days, to ask for again.
    set_wants(&setup, &[new], "failed", Some(setup.now + 55 * DAY)).await;
    upkeep_on(&setup, 80).await;
    assert_eq!(left(&setup).await, [made]);

    // The show goes on: what arrived long ago is forgotten, as before it ended.
    status(&setup, "continuing").await;
    set_wants(&setup, &[new], "wanted", None).await;
    upkeep_on(&setup, 81).await;
    assert_eq!(states(&setup, made, &Access::everything()).await, [(new, "wanted".to_owned())]);
}

/// What open pages were told of since: to whom, of which work and library, and its state.
fn left_told(changes: &mut Receiver<WantChange>) -> Vec<(Vec<Uuid>, Uuid, Uuid, String)> {
    let mut told: Vec<_> =
        std::iter::from_fn(|| changes.try_recv().ok()).map(|c| (c.profiles, c.work, c.library, c.state)).collect();
    told.sort();
    told
}

/// The show in Sonarr: whether it's monitored, and its seasons that are.
fn followed(setup: &Setup) -> (bool, Vec<i64>) {
    (setup.fake.series()[0]["monitored"] == true, monitored(&setup.fake))
}

/// An ended show's request, made by Sam, with one episode that failed two days in.
async fn with_one_that_failed(asked: EpisodesAsked) -> (Setup, Uuid) {
    let setup = shows().await;
    status(&setup, "continuing").await;
    let ask = Ask { episodes: Some(asked), ..ask(SHOW) };
    let made = setup.automation.request(&asker(SAM), &ask).await.unwrap().request;
    let failed = third_season(&setup, Some("2999-01-01")).await;
    setup.automation.read(setup.connection, true).await.unwrap();
    let series = setup.fake.series()[0]["id"].as_i64().unwrap();
    for (season, number) in MISSING {
        arrives(&setup, episode(season, number), 1).await;
        setup.fake.give_episode_file(series, season, number);
    }
    set_wants(&setup, &[failed], "failed", Some(setup.now + 2 * DAY)).await;
    status(&setup, "ended").await;
    (setup, made)
}

#[tokio::test]
async fn an_ended_shows_request_that_failed_is_removed_and_undone_in_sonarr() {
    for asked in [EpisodesAsked::All, EpisodesAsked::Coming] {
        let (setup, made) = with_one_that_failed(asked).await;
        let told = to_tell(&setup).await;
        upkeep_on(&setup, 31).await;
        assert_eq!(left(&setup).await, [made], "{asked:?}");
        let mut changes = setup.automation.changes();
        upkeep_on(&setup, 33).await;
        assert_eq!(left_told(&mut changes), [(vec![SAM], SHOW, crate::TV, "removed".to_owned())], "once");
        assert!(left(&setup).await.is_empty(), "30 days after it failed: {asked:?}");
        assert!(!followed(&setup).0, "as before it was asked for, and what arrived stays there: {asked:?}");
        assert!(setup.catalog.has_copy(episode(2, 1)).await.unwrap());
        assert_eq!(to_tell(&setup).await, told, "none of it is news");
    }
}

#[tokio::test]
async fn an_ended_shows_request_that_failed_spares_what_others_ask_for() {
    let (setup, _) = with_one_that_failed(EpisodesAsked::All).await;
    leaves(&setup, episode(2, 2)).await;
    let alexs = setup.automation.request(&asker(ALEX), &ask(season_of(2))).await.unwrap().request;
    upkeep_on(&setup, 33).await;
    assert_eq!(left(&setup).await, [alexs]);
    assert_eq!(followed(&setup), (true, vec![2]));
}

#[tokio::test]
async fn an_ended_shows_request_that_failed_stays_while_more_may_come_or_sonarr_is_down() {
    let (setup, made) = with_one_that_failed(EpisodesAsked::All).await;
    status(&setup, "continuing").await;
    upkeep_on(&setup, 33).await;
    assert_eq!(left(&setup).await, [made], "the show goes on");

    status(&setup, "ended").await;
    let mut tx = setup.db.write().await.unwrap();
    let new = episode(3, 2);
    crate::work(&mut tx, new, "episode", Some(season_of(3)), SHOW, Some(2), None).await;
    tx.commit().await.unwrap();
    upkeep_on(&setup, 34).await;
    assert_eq!(left(&setup).await, [made], "one still to come, not wanted yet");
    setup.automation.read(setup.connection, true).await.unwrap();
    upkeep_on(&setup, 35).await;
    assert_eq!(left(&setup).await, [made], "one on its way");

    set_wants(&setup, &[new], "met", Some(setup.now + 2 * DAY)).await;
    setup.fake.set_down(true);
    upkeep_on(&setup, 36).await;
    assert_eq!(left(&setup).await, [made], "it can't be undone now");
    assert!(followed(&setup).0);
    setup.fake.set_down(false);
    upkeep_on(&setup, 37).await;
    assert!(left(&setup).await.is_empty());
}

#[tokio::test]
async fn a_show_that_goes_on_as_its_requests_go_keeps_those_left() {
    let (setup, _) = with_one_that_failed(EpisodesAsked::All).await;
    setup.automation.request(&asker(ALEX), &ask(SHOW)).await.unwrap();
    set_wants(&setup, &[episode(3, 1)], "failed", Some(setup.now + 2 * DAY)).await;
    sql(
        &setup,
        "CREATE TRIGGER goes_on AFTER DELETE ON requests BEGIN UPDATE works SET status = 'continuing'; END",
        &[],
    )
    .await;
    upkeep_on(&setup, 33).await;
    assert_eq!(left(&setup).await.len(), 1, "the other, though both could go as it began");
    assert!(followed(&setup).0);
}

#[tokio::test]
async fn an_episode_that_came_back_keeps_a_request_from_then() {
    let setup = shows().await;
    status(&setup, "continuing").await;
    let made = setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap().request;
    for (season, number) in MISSING {
        arrives(&setup, episode(season, number), 1).await;
    }
    upkeep_on(&setup, 40).await;
    leaves(&setup, episode(2, 1)).await;
    arrives(&setup, episode(2, 1), 41).await;
    status(&setup, "ended").await;
    upkeep_on(&setup, 70).await;
    assert_eq!(states(&setup, made, &Access::everything()).await, all_met());
    upkeep_on(&setup, 72).await;
    assert!(left(&setup).await.is_empty());
}

#[tokio::test]
async fn an_episode_that_arrived_isnt_wanted_again_once_its_deleted() {
    let setup = shows().await;
    status(&setup, "continuing").await;
    let made = setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap().request;
    let new = third_season(&setup, Some("2999-01-01")).await;
    setup.automation.read(setup.connection, true).await.unwrap();
    for (season, number) in MISSING.into_iter().chain([(3, 1)]) {
        arrives(&setup, episode(season, number), 1).await;
    }
    upkeep_on(&setup, 40).await;
    let everything = Access::everything();
    assert!(states(&setup, made, &everything).await.is_empty(), "forgotten");
    // Long ago by the catalog's clock too, which is the system's.
    let mut tx = setup.db.write().await.unwrap();
    for query in ["UPDATE requests SET made = made - ?1", "UPDATE wants SET ended = ended - ?1"] {
        sqlx::query(query).bind(60 * DAY).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    assert!(setup.wants().await.is_empty(), "nor listed");
    leaves(&setup, new).await;
    // Forgotten again an hour later, and wanted by none of its reads.
    upkeep_on(&setup, 41).await;
    setup.automation.read(setup.connection, true).await.unwrap();
    assert!(states(&setup, made, &everything).await.is_empty(), "as in a season's request");

    status(&setup, "ended").await;
    upkeep_on(&setup, 42).await;
    assert!(left(&setup).await.is_empty(), "nor does its request wait for it");
    assert!(setup.wants().await.is_empty());
    // Asked for by a new request, it's wanted.
    let again = setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap().request;
    assert_eq!(states(&setup, again, &everything).await, [(new, "wanted".to_owned())]);
}

#[tokio::test]
async fn an_open_page_is_told_once_as_a_request_leaves_by_itself() {
    let setup = shows().await;
    status(&setup, "ended").await;
    setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap();
    // One with nothing wanted leaves too.
    let coming = Ask { episodes: Some(EpisodesAsked::Coming), ..ask(SHOW) };
    status(&setup, "continuing").await;
    setup.automation.request(&asker(ALEX), &coming).await.unwrap();
    status(&setup, "ended").await;
    for (season, number) in MISSING {
        arrives(&setup, episode(season, number), 1).await;
    }
    let mut changes = setup.automation.changes();
    let mut told = async |day: i64| {
        upkeep_on(&setup, day).await;
        left_told(&mut changes)
    };
    assert!(told(20).await.is_empty());
    let removed = |profile| (vec![profile], SHOW, crate::TV, "removed".to_owned());
    assert_eq!(told(40).await, [removed(SAM), removed(ALEX)]);
    assert!(left(&setup).await.is_empty());
    assert!(told(41).await.is_empty());
}

/// Live TV forgets old wants too, at its own hour.
#[tokio::test]
async fn a_movies_request_stays_ready_until_its_let_go_whoever_forgets_old_wants() {
    let setup = movies().await;
    let made = setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap().request;
    arrives(&setup, HEAT, 1).await;
    let before = setup.now + 2 * DAY;
    setup.catalog.forget_wants(before).await.unwrap();
    assert_eq!(
        states(&setup, made, &Access::everything()).await,
        [(HEAT, "met".to_owned())],
        "Ready to watch, not Requested"
    );
    assert_eq!(setup.catalog.forget_requests(before, &[]).await.unwrap().len(), 1);
    setup.catalog.forget_wants(before).await.unwrap();
    assert!(setup.wants().await.is_empty());
}
