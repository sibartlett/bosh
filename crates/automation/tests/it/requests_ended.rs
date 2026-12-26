//! Requests for a whole show, or its coming episodes, once the show has
//! ended: ready while they're kept, and let go as a season's are.

use std::time::Duration;

use automation::{Ask, EpisodesAsked};
use catalog::Access;
use uuid::Uuid;

use crate::requests::{hidden, set_wants};
use crate::{ALEX, DAY, SAM, SHOW, Setup, arrives, ask, asker, episode, leaves, season_of, shows, states};

/// The rest of [`shows`]'s episodes: the first is here already.
const MISSING: [(u32, u32); 3] = [(1, 2), (2, 1), (2, 2)];

async fn status(setup: &Setup, status: &str) {
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("UPDATE works SET status = ?2 WHERE id = ?1").bind(SHOW).bind(status).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

/// The hourly upkeep, once automation's clock is `days` from the start.
async fn upkeep_on(setup: &Setup, days: i64) {
    let at = u64::try_from(setup.now + days * DAY).unwrap();
    setup.clock.set(std::time::UNIX_EPOCH + Duration::from_millis(at));
    setup.automation.forget().await;
}

/// A third season is listed, with one episode: that one.
async fn third_season(setup: &Setup, date: Option<&str>) -> Uuid {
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
        setup.automation.request(&asker(SAM), &ask).await.unwrap();
        for (season, number) in MISSING {
            arrives(&setup, episode(season, number), 1).await;
        }
        // Everything it wanted was forgotten.
        upkeep_on(&setup, 40).await;
        assert!(setup.wants().await.is_empty());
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
    // What failed stays with it, to ask for again.
    set_wants(&setup, &[new], "failed", Some(1)).await;
    upkeep_on(&setup, 80).await;
    assert_eq!(left(&setup).await, [made]);

    // The show goes on: what arrived long ago is forgotten, as before it ended.
    status(&setup, "continuing").await;
    set_wants(&setup, &[new], "wanted", None).await;
    upkeep_on(&setup, 81).await;
    assert_eq!(states(&setup, made, &Access::everything()).await, [(new, "wanted".to_owned())]);
}
