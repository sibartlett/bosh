//! Asking on purpose for what a request got and was deleted since: wanted
//! anew, on the request there is.

use std::time::Duration;

use automation::{Ask, Asker, RESCAN_AT_MOST, RequestError, Timings};
use catalog::Access;
use uuid::Uuid;

use crate::requests::{hidden, set_wants};
use crate::requests_ended::{status, third_season, upkeep_on};
use crate::requests_merged::{coming, monitored, next_sonarr, seasons};
use crate::{ALEX, HEAT, SAM, SHOW, Setup, arrives, ask, asker, episode, leaves, movies, season_of, shows, sql};

fn everything() -> Access {
    Access::everything()
}

async fn states(setup: &Setup, request: Uuid) -> Vec<(Uuid, String)> {
    crate::states(setup, request, &everything()).await
}

/// Asks, which makes or widens a request: which.
async fn asks(setup: &Setup, who: &Asker, what: &Ask) -> Uuid {
    setup.automation.request(who, what).await.unwrap().request
}

/// Asks for what's here, on its way or gone for the moment alone.
async fn refused(setup: &Setup, who: &Asker, what: &Ask) {
    let sent = setup.fake.commands().len();
    let before = setup.wants().await;
    assert!(matches!(setup.automation.request(who, what).await, Err(RequestError::AlreadyHere)));
    assert_eq!(setup.wants().await, before);
    assert_eq!(setup.fake.commands().len(), sent, "nothing is looked for");
}

/// The hourly upkeep and each read, once automation's clock is `days` from the start.
async fn hour_on(setup: &Setup, days: i64) {
    upkeep_on(setup, days).await;
    setup.automation.read(setup.connection, true).await.unwrap();
}

/// `work`'s file goes, its record kept a day.
async fn goes_missing(setup: &Setup, work: Uuid) {
    sql(
        setup,
        "UPDATE files SET missing_since = 1 WHERE id IN (SELECT p.file_id FROM copy_parts p JOIN copies c
         ON c.id = p.copy_id WHERE c.work_id = ?1)",
        &[work],
    )
    .await;
    sql(setup, "UPDATE library_works SET copies = 0, reachable = 0 WHERE work_id = ?1", &[work]).await;
}

/// What of `request` can be asked for again: each season, and whether the
/// rest of it is on its way.
async fn gone(setup: &Setup, request: Uuid, access: &Access) -> Vec<(Option<i64>, bool)> {
    let rows = setup.catalog.requests(None).await.unwrap();
    let mut gone = setup.catalog.requests_gone(&rows, access).await.unwrap();
    gone.remove(&request).unwrap_or_default().into_iter().map(|g| (g.season, g.waiting)).collect()
}

/// How many episodes a command names.
fn ids(command: &serde_json::Value) -> usize {
    command["episodeIds"].as_array().map_or(0, Vec::len)
}

fn wanted(works: &[Uuid]) -> Vec<(Uuid, String)> {
    works.iter().map(|w| (*w, "wanted".to_owned())).collect()
}

fn whole() -> Ask {
    ask(SHOW)
}

#[tokio::test]
async fn a_movie_deleted_is_wanted_anew_when_asked_for_again() {
    let setup = movies().await;
    let sam = asker(SAM);
    let made = asks(&setup, &sam, &ask(HEAT)).await;
    refused(&setup, &sam, &ask(HEAT)).await;
    arrives(&setup, HEAT, 1).await;
    refused(&setup, &sam, &ask(HEAT)).await;
    assert!(gone(&setup, made, &everything()).await.is_empty());
    leaves(&setup, HEAT).await;
    assert_eq!(gone(&setup, made, &everything()).await, [(None, false)]);
    let sent = setup.fake.commands().len();

    assert_eq!(asks(&setup, &sam, &ask(HEAT)).await, made, "the request there is");
    assert_eq!(setup.fake.commands().len(), sent + 1, "looked for in Radarr");
    assert_eq!(states(&setup, made).await, wanted(&[HEAT]));
    assert!(gone(&setup, made, &everything()).await.is_empty());
    refused(&setup, &sam, &ask(HEAT)).await;
    // The hourly pass leaves it wanted, however long ago the first came.
    hour_on(&setup, 40).await;
    assert_eq!(states(&setup, made).await.len(), 1);
    assert_ne!(states(&setup, made).await[0].1, "met");

    // It comes, and is deleted a second time: not wanted unasked.
    arrives(&setup, HEAT, 41).await;
    leaves(&setup, HEAT).await;
    hour_on(&setup, 42).await;
    assert_eq!(states(&setup, made).await, [(HEAT, "met".to_owned())]);
    assert_eq!(asks(&setup, &sam, &ask(HEAT)).await, made);
}

#[tokio::test]
async fn an_episode_deleted_is_asked_for_again_by_its_season_alone() {
    for asked in [seasons(SHOW, &[1, 2]), whole()] {
        let setup = shows().await;
        let sam = asker(SAM);
        let made = asks(&setup, &sam, &asked).await;
        arrives(&setup, episode(2, 1), 1).await;
        leaves(&setup, episode(2, 1)).await;
        // The rest of its season is on its way.
        assert_eq!(gone(&setup, made, &everything()).await, [(Some(2), true)]);
        refused(&setup, &sam, &seasons(SHOW, &[1])).await;
        let kept = setup.want_of(episode(2, 2)).await;
        let sent = setup.fake.commands().len();
        assert_eq!(asks(&setup, &sam, &seasons(SHOW, &[2])).await, made);
        assert_eq!(states(&setup, made).await, wanted(&[episode(1, 2), episode(2, 1), episode(2, 2)]));
        assert_eq!(setup.want_of(episode(2, 2)).await.id, kept.id);
        let commands = setup.fake.commands();
        assert_eq!(commands.len(), sent + 1);
        assert_eq!(commands[sent]["name"], "SeasonSearch", "{commands:?}");
        assert_eq!(commands[sent]["body"]["seasonNumber"], 2);
        let row = setup.automation.requests(None).await.unwrap().remove(0);
        assert_eq!(row.asked.episodes(), if asked.seasons.is_some() { "seasons" } else { "all" }, "asks for as much");
        assert!(gone(&setup, made, &everything()).await.is_empty());
        refused(&setup, &sam, &seasons(SHOW, &[2])).await;
    }
}

#[tokio::test]
async fn a_running_shows_season_deleted_after_its_wants_were_forgotten_is_asked_for_again() {
    let setup = shows().await;
    status(&setup, "continuing").await;
    let sam = asker(SAM);
    let made = asks(&setup, &sam, &whole()).await;
    let all = [episode(1, 2), episode(2, 1), episode(2, 2)];
    for e in all {
        arrives(&setup, e, 1).await;
    }
    hour_on(&setup, 40).await;
    assert!(states(&setup, made).await.is_empty(), "forgotten");
    // One here before the request goes too, which it never wanted.
    for e in all.into_iter().chain([episode(1, 1)]) {
        leaves(&setup, e).await;
    }
    hour_on(&setup, 41).await;
    assert!(states(&setup, made).await.is_empty(), "nobody asked");
    assert_eq!(gone(&setup, made, &everything()).await, [(Some(1), false), (Some(2), false)]);

    asks(&setup, &sam, &seasons(SHOW, &[2])).await;
    assert_eq!(states(&setup, made).await, wanted(&all[1..]));
    assert_eq!(gone(&setup, made, &everything()).await, [(Some(1), false)]);
    hour_on(&setup, 42).await;
    assert_eq!(states(&setup, made).await.len(), 2);
    for e in &all[1..] {
        arrives(&setup, *e, 43).await;
        leaves(&setup, *e).await;
    }
    hour_on(&setup, 80).await;
    hour_on(&setup, 81).await;
    assert!(states(&setup, made).await.is_empty(), "nor wanted a third time unasked");

    // The whole show again asks for all that isn't here.
    asks(&setup, &sam, &whole()).await;
    assert_eq!(states(&setup, made).await, wanted(&[episode(1, 1), episode(1, 2), episode(2, 1), episode(2, 2)]));
    assert_eq!(setup.automation.requests(None).await.unwrap().len(), 1);
}

#[tokio::test]
async fn an_episode_that_came_for_a_shows_coming_ones_is_asked_for_by_its_season() {
    let setup = shows().await;
    status(&setup, "continuing").await;
    let sam = asker(SAM);
    let coming = coming(SHOW);
    let made = asks(&setup, &sam, &coming).await;
    refused(&setup, &sam, &coming).await;
    asks(&setup, &sam, &seasons(SHOW, &[2])).await;
    arrives(&setup, episode(2, 1), 1).await;
    arrives(&setup, episode(2, 2), 1).await;
    leaves(&setup, episode(2, 2)).await;
    refused(&setup, &sam, &coming).await;
    assert_eq!(gone(&setup, made, &everything()).await, [(Some(2), false)]);
    assert_eq!(asks(&setup, &sam, &seasons(SHOW, &[2])).await, made);
    assert_eq!(
        states(&setup, made).await,
        [(episode(2, 1), "met".to_owned()), (episode(2, 2), "wanted".to_owned())],
        "what's here stays ready"
    );
}

#[tokio::test]
async fn two_who_asked_each_ask_again_and_share_the_want() {
    let setup = movies().await;
    let (sam, alex) = (asker(SAM), asker(ALEX));
    let sams = asks(&setup, &sam, &ask(HEAT)).await;
    let alexs = asks(&setup, &alex, &ask(HEAT)).await;
    arrives(&setup, HEAT, 1).await;
    leaves(&setup, HEAT).await;
    asks(&setup, &sam, &ask(HEAT)).await;
    assert_eq!(states(&setup, alexs).await, [(HEAT, "met".to_owned())], "Alex didn't ask");
    assert_eq!(asks(&setup, &alex, &ask(HEAT)).await, alexs);
    let open: Vec<_> = setup.wants().await.into_iter().filter(|w| w.state == "wanted").collect();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].by, [SAM, ALEX]);
    // Removing one spares the other's.
    setup.automation.remove_request(SAM, false, sams).await.unwrap();
    assert_eq!(states(&setup, alexs).await, wanted(&[HEAT]));
}

#[tokio::test]
async fn what_its_profile_doesnt_see_isnt_asked_for_again() {
    let setup = shows().await;
    let made = asks(&setup, &asker(SAM), &seasons(SHOW, &[2])).await;
    for e in [episode(2, 1), episode(2, 2)] {
        arrives(&setup, e, 1).await;
    }
    leaves(&setup, episode(2, 2)).await;
    let sam = hidden(&setup, &[episode(2, 2)]).await;
    assert!(gone(&setup, made, &sam.access).await.is_empty());
    refused(&setup, &sam, &seasons(SHOW, &[2])).await;
    // An administrator's own view of it has it.
    assert_eq!(gone(&setup, made, &everything()).await, [(Some(2), false)]);
    let nothing = Asker { profile: SAM, access: Access::new(Some(Vec::new()), Vec::new()) };
    assert!(matches!(setup.automation.request(&nothing, &seasons(SHOW, &[2])).await, Err(RequestError::NotFound)));
}

#[tokio::test]
async fn whats_gone_only_for_the_moment_isnt_asked_for_again() {
    let setup = movies().await;
    let sam = asker(SAM);
    let made = asks(&setup, &sam, &ask(HEAT)).await;
    arrives(&setup, HEAT, 1).await;
    // Its folder can't be reached, or holds what's missing.
    for (away, back) in [
        ("UPDATE locations SET reachable = 0", "UPDATE locations SET reachable = 1"),
        ("UPDATE locations SET holding = 1", "UPDATE locations SET holding = 0"),
    ] {
        sql(&setup, away, &[]).await;
        assert!(gone(&setup, made, &everything()).await.is_empty(), "{away}");
        refused(&setup, &sam, &ask(HEAT)).await;
        sql(&setup, back, &[]).await;
    }
    // Deleted, with its record kept a day.
    goes_missing(&setup, HEAT).await;
    assert!(!setup.catalog.has_copy(HEAT).await.unwrap());
    assert!(setup.catalog.on_record(HEAT).await.unwrap(), "nor by TMDB's id, for anyone");
    assert!(gone(&setup, made, &everything()).await.is_empty());
    refused(&setup, &sam, &ask(HEAT)).await;
    leaves(&setup, HEAT).await;
    asks(&setup, &sam, &ask(HEAT)).await;

    // Of a season, only what's gone for good is asked for.
    let setup = shows().await;
    let made = asks(&setup, &sam, &seasons(SHOW, &[2])).await;
    for e in [episode(2, 1), episode(2, 2)] {
        arrives(&setup, e, 1).await;
        goes_missing(&setup, e).await;
    }
    refused(&setup, &sam, &seasons(SHOW, &[2])).await;
    leaves(&setup, episode(2, 2)).await;
    assert_eq!(gone(&setup, made, &everything()).await, [(Some(2), false)]);
    asks(&setup, &sam, &seasons(SHOW, &[2])).await;
    assert_eq!(states(&setup, made).await, [(episode(2, 1), "met".to_owned()), (episode(2, 2), "wanted".to_owned())]);
    let command = setup.fake.commands().pop().unwrap()["body"].clone();
    assert_eq!((&command["name"], ids(&command)), (&"EpisodeSearch".into(), 1), "a season's looks for both");
    // One that failed is asked for again without it.
    set_wants(&setup, &[episode(2, 2)], "failed", Some(setup.now)).await;
    set_wants(&setup, &[episode(2, 1)], "met", Some(setup.now)).await;
    asks(&setup, &sam, &seasons(SHOW, &[2])).await;
    assert_eq!(states(&setup, made).await, [(episode(2, 1), "met".to_owned()), (episode(2, 2), "wanted".to_owned())]);
}

#[tokio::test]
async fn sonarr_down_leaves_it_as_it_was() {
    let setup = shows().await;
    let sam = asker(SAM);
    let made = asks(&setup, &sam, &seasons(SHOW, &[2])).await;
    arrives(&setup, episode(2, 1), 1).await;
    leaves(&setup, episode(2, 1)).await;
    let before = states(&setup, made).await;
    setup.fake.set_down(true);
    let again = setup.automation.request(&sam, &seasons(SHOW, &[2])).await;
    assert!(matches!(again, Err(RequestError::ConnectionDown { .. })));
    assert_eq!(states(&setup, made).await, before);
}

#[tokio::test]
async fn asking_for_more_leaves_what_is_gone_only_for_the_moment() {
    let setup = shows().await;
    let sam = asker(SAM);
    let made = asks(&setup, &sam, &seasons(SHOW, &[2])).await;
    for e in [episode(2, 1), episode(2, 2)] {
        arrives(&setup, e, 1).await;
    }
    goes_missing(&setup, episode(2, 1)).await;
    leaves(&setup, episode(2, 2)).await;
    let sent = setup.fake.commands().len();
    assert_eq!(asks(&setup, &sam, &whole()).await, made);
    assert_eq!(
        states(&setup, made).await,
        [(episode(1, 2), "wanted".to_owned()), (episode(2, 1), "met".to_owned()), (episode(2, 2), "wanted".to_owned())]
    );
    assert_eq!(monitored(&setup.fake), [1, 2], "followed whole");
    let looked: Vec<_> = setup.fake.commands()[sent..].iter().map(|c| c["body"].clone()).collect();
    assert_eq!(looked.len(), 2, "{looked:?}");
    assert_eq!((&looked[0]["name"], &looked[0]["seasonNumber"]), (&"SeasonSearch".into(), &1.into()));
    assert_eq!((&looked[1]["name"], ids(&looked[1])), (&"EpisodeSearch".into(), 1));
}

#[tokio::test]
async fn an_episode_listed_since_is_left_to_the_request_there_is() {
    let setup = shows().await;
    status(&setup, "continuing").await;
    let sam = asker(SAM);
    let made = asks(&setup, &sam, &whole()).await;
    for e in [episode(1, 2), episode(2, 1), episode(2, 2)] {
        arrives(&setup, e, 1).await;
    }
    let today: String = sqlx::query_scalar("SELECT date(?1 / 1000, 'unixepoch')")
        .bind(setup.now)
        .fetch_one(setup.db.read())
        .await
        .unwrap();
    for date in [Some(today.as_str()), None] {
        let new = third_season(&setup, date).await;
        assert!(gone(&setup, made, &everything()).await.is_empty(), "wanted within the hour");
        // With its Sonarr deleted, nothing would.
        sql(&setup, "UPDATE requests SET connection_id = ?1", &[ALEX]).await;
        assert_eq!(gone(&setup, made, &everything()).await, [(Some(3), false)]);
        sql(&setup, "UPDATE requests SET connection_id = ?1", &[setup.connection]).await;
        setup.automation.read(setup.connection, true).await.unwrap();
        let wanted = states(&setup, made).await;
        assert!(wanted.iter().any(|(work, state)| *work == new && state != "met"), "{date:?}: {wanted:?}");
        // Once it has come, and gone, it's as any other.
        arrives(&setup, new, 2).await;
        leaves(&setup, new).await;
        assert_eq!(gone(&setup, made, &everything()).await, [(Some(3), false)]);
        sql(&setup, "DELETE FROM wants WHERE work_id = ?1", &[new]).await;
        sql(&setup, "DELETE FROM works WHERE id = ?1", &[new]).await;
        sql(&setup, "DELETE FROM works WHERE id = ?1", &[season_of(3)]).await;
    }
}

#[tokio::test]
async fn an_episode_with_no_number_to_ask_by_isnt_offered() {
    let setup = shows().await;
    let made = asks(&setup, &asker(SAM), &seasons(SHOW, &[2])).await;
    for e in [episode(2, 1), episode(2, 2)] {
        arrives(&setup, e, 1).await;
    }
    leaves(&setup, episode(2, 2)).await;
    for index in ["5.5", "NULL"] {
        let statement = if index == "NULL" {
            "UPDATE works SET \"index\" = NULL WHERE id = ?1"
        } else {
            "UPDATE works SET \"index\" = 5.5 WHERE id = ?1"
        };
        sql(&setup, statement, &[episode(2, 2)]).await;
        assert!(gone(&setup, made, &everything()).await.is_empty(), "{index}");
        refused(&setup, &asker(SAM), &seasons(SHOW, &[2])).await;
    }
}

#[tokio::test]
async fn an_episode_sonarr_stopped_monitoring_as_it_was_deleted_is_monitored_again() {
    let setup = shows().await;
    let sam = asker(SAM);
    asks(&setup, &sam, &whole()).await;
    let series = setup.fake.series()[0]["id"].as_i64().unwrap();
    arrives(&setup, episode(2, 1), 1).await;
    leaves(&setup, episode(2, 1)).await;
    setup.fake.stop_monitoring(series, 2, 1);
    asks(&setup, &sam, &seasons(SHOW, &[2])).await;
    assert!(setup.fake.is_monitored(series, 2, 1), "or its season's search passes it by");
}

#[tokio::test]
async fn a_request_whose_sonarr_was_deleted_goes_to_the_next_with_all_it_asks_for() {
    // The next has the show already, or it's added there.
    for there in [false, true] {
        let setup = shows().await;
        let sam = asker(SAM);
        let made = asks(&setup, &sam, &whole()).await;
        arrives(&setup, episode(2, 1), 1).await;
        leaves(&setup, episode(2, 1)).await;
        let (second, connection) = next_sonarr(&setup).await;
        if there {
            asks(&setup, &asker(ALEX), &seasons(SHOW, &[2])).await;
            assert_eq!(monitored(&second), [2]);
        }
        setup.connections.store().delete(setup.connection).await.unwrap();
        setup.connections.close(setup.connection).await;
        let sent = second.commands().len();

        assert_eq!(asks(&setup, &sam, &seasons(SHOW, &[2])).await, made);
        setup.automation.read(connection, true).await.unwrap();
        assert_eq!(monitored(&second), [1, 2], "season 1 too, still on its way: {there}");
        assert_eq!(second.series()[0]["monitorNewItems"], "all", "and those to come: {there}");
        let commands = second.commands().split_off(sent);
        let names: Vec<_> = commands.iter().map(|c| c["name"].as_str().unwrap()).collect();
        // Added, it looks for the season asked for, which is all it monitors then.
        assert_eq!(names, [if there { "SeasonSearch" } else { "SeriesSearch" }, "EpisodeSearch"], "{commands:?}");
        assert_eq!(ids(&commands[1]["body"]), 1, "{commands:?}");
    }
}

#[tokio::test]
async fn a_file_that_arrives_while_its_request_is_sent_is_ready() {
    let setup = movies().await;
    let held = setup.fake.hold("POST /movie");
    let (automation, sam) = (setup.automation.clone(), asker(SAM));
    let asking = tokio::spawn(async move { automation.request(&sam, &ask(HEAT)).await.unwrap().request });
    held.reached().await;
    arrives(&setup, HEAT, 0).await;
    drop(held);
    let made = asking.await.unwrap();
    assert_eq!(states(&setup, made).await, [(HEAT, "met".to_owned())]);

    // Into its own library alone.
    let setup = movies().await;
    let held = setup.fake.hold("POST /movie");
    let (automation, sam) = (setup.automation.clone(), asker(SAM));
    let asking = tokio::spawn(async move { automation.request(&sam, &ask(HEAT)).await.unwrap().request });
    held.reached().await;
    arrives(&setup, HEAT, 0).await;
    let elsewhere = "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
                     VALUES (?1, 'Another', 'movies', 1, 'en', 'US', 0, 0)";
    sql(&setup, elsewhere, &[Uuid::from_u128(77)]).await;
    sql(&setup, "UPDATE locations SET library_id = ?1", &[Uuid::from_u128(77)]).await;
    drop(held);
    let made = asking.await.unwrap();
    assert_eq!(states(&setup, made).await, wanted(&[HEAT]));

    // Of a season, the episode that came alone; one whose file is only missing isn't here.
    let setup = shows().await;
    let held = setup.fake.hold("POST /series");
    let (automation, sam) = (setup.automation.clone(), asker(SAM));
    let asking = tokio::spawn(async move { automation.request(&sam, &seasons(SHOW, &[2])).await.unwrap().request });
    held.reached().await;
    for e in [episode(2, 1), episode(2, 2)] {
        arrives(&setup, e, 0).await;
    }
    goes_missing(&setup, episode(2, 2)).await;
    drop(held);
    let made = asking.await.unwrap();
    assert_eq!(states(&setup, made).await, [(episode(2, 1), "met".to_owned()), (episode(2, 2), "wanted".to_owned())]);
}

/// What the service is asked to do, by name, after its first `sent`
/// commands.
fn asked_of(setup: &Setup, sent: usize) -> Vec<String> {
    setup.fake.commands()[sent..].iter().map(|c| c["name"].as_str().unwrap().to_owned()).collect()
}

async fn read(setup: &Setup) {
    setup.automation.read(setup.connection, false).await.unwrap();
}

/// Sam's movie came, and was deleted where Radarr didn't see it: the
/// request, and how many commands Radarr was sent for it.
async fn movie_deleted_outside(setup: &Setup) -> (Uuid, i64, usize) {
    let made = asks(setup, &asker(SAM), &ask(HEAT)).await;
    let movie = setup.fake.movies()[0]["id"].as_i64().unwrap();
    setup.fake.give_movie_file(movie);
    setup.fake.finish_commands();
    arrives(setup, HEAT, 0).await;
    leaves(setup, HEAT).await;
    setup.fake.delete_movie_file(movie);
    (made, movie, setup.fake.commands().len())
}

/// The same of season 2 of Sam's show, both its episodes.
async fn season_deleted_outside(setup: &Setup) -> (Uuid, i64, usize) {
    let made = asks(setup, &asker(SAM), &seasons(SHOW, &[2])).await;
    let series = setup.fake.series()[0]["id"].as_i64().unwrap();
    setup.fake.finish_commands();
    for number in 1..=2 {
        setup.fake.give_episode_file(series, 2, number);
        arrives(setup, episode(2, number), 0).await;
        leaves(setup, episode(2, number)).await;
        setup.fake.delete_episode_file(series, 2, number);
    }
    (made, series, setup.fake.commands().len())
}

#[tokio::test]
async fn a_movie_radarr_still_has_is_looked_for_once_its_rescan_has_finished() {
    let mut setup = movies().await;
    setup.fake.stop_monitoring_deleted();
    let (made, movie, sent) = movie_deleted_outside(&setup).await;
    asks(&setup, &asker(SAM), &ask(HEAT)).await;
    assert_eq!(asked_of(&setup, sent), ["RescanMovie"]);
    assert_eq!(setup.fake.commands()[sent]["body"]["movieId"], movie);
    // Radarr says it has the file until then: neither here nor on its way in.
    read(&setup).await;
    assert_eq!(states(&setup, made).await, [(HEAT, "searching".to_owned())]);
    setup.restarted();
    read(&setup).await;
    assert_eq!(asked_of(&setup, sent), ["RescanMovie"]);

    setup.fake.finish_commands();
    read(&setup).await;
    assert_eq!(asked_of(&setup, sent), ["RescanMovie", "MoviesSearch"]);
    assert_eq!(setup.fake.movies()[0]["monitored"], true, "which Radarr stopped as it found it gone");
    read(&setup).await;
    assert_eq!(asked_of(&setup, sent).len(), 2, "once");
    assert_eq!(states(&setup, made).await, [(HEAT, "searching".to_owned())]);
}

#[tokio::test]
async fn a_season_sonarr_still_has_is_looked_for_once_its_rescan_has_finished() {
    let setup = shows().await;
    setup.fake.stop_monitoring_deleted();
    let (made, series, sent) = season_deleted_outside(&setup).await;
    asks(&setup, &asker(SAM), &seasons(SHOW, &[2])).await;
    // Another of the show it hasn't, asked for meanwhile, is looked for at once.
    asks(&setup, &asker(ALEX), &seasons(SHOW, &[1])).await;
    assert_eq!(asked_of(&setup, sent), ["RescanSeries", "SeasonSearch"]);
    assert_eq!(setup.fake.commands()[sent]["body"]["seriesId"], series);
    read(&setup).await;
    let searching = [2, 1].map(|n| (episode(2, n), "searching".to_owned()));
    let mut found = states(&setup, made).await;
    found.reverse();
    assert_eq!(found, searching);

    setup.fake.finish_commands();
    read(&setup).await;
    assert_eq!(asked_of(&setup, sent), ["RescanSeries", "SeasonSearch", "SeasonSearch"]);
    assert_eq!(setup.fake.commands()[sent + 2]["body"]["seasonNumber"], 2);
    assert!((1..=2).all(|n| setup.fake.is_monitored(series, 2, n)), "which Sonarr stopped as it found them gone");
}

#[tokio::test]
async fn what_cant_be_rescanned_is_looked_for_all_the_same() {
    // It can't be asked to.
    let setup = movies().await;
    let (_, _, sent) = movie_deleted_outside(&setup).await;
    setup.fake.refuse("POST /command", 0, 500);
    asks(&setup, &asker(SAM), &ask(HEAT)).await;
    assert_eq!(asked_of(&setup, sent), ["MoviesSearch"]);

    // It fails, is forgotten, or never ends.
    for ends in ["fails", "never"] {
        let setup = movies().await;
        let (made, _, sent) = movie_deleted_outside(&setup).await;
        asks(&setup, &asker(SAM), &ask(HEAT)).await;
        if ends == "fails" {
            setup.fake.fail_commands();
        } else {
            setup.clock.advance(RESCAN_AT_MOST - Duration::from_secs(1));
            read(&setup).await;
            assert_eq!(asked_of(&setup, sent), ["RescanMovie"]);
            setup.clock.advance(Duration::from_secs(1));
        }
        read(&setup).await;
        assert_eq!(asked_of(&setup, sent), ["RescanMovie", "MoviesSearch"], "{ends}");
        assert_eq!(states(&setup, made).await, [(HEAT, "importing".to_owned())], "as Radarr has it: {ends}");
    }
}

/// The seasons looked for since the first `sent` commands.
fn seasons_looked_for(setup: &Setup, sent: usize) -> Vec<i64> {
    let commands = &setup.fake.commands()[sent..];
    let searches = commands.iter().filter(|c| c["name"] == "SeasonSearch");
    searches.map(|c| c["body"]["seasonNumber"].as_i64().unwrap()).collect()
}

#[tokio::test]
async fn a_search_that_fails_after_a_rescan_is_sent_again_without_what_was_sent() {
    let setup = shows().await;
    let (_, series, sent) = season_deleted_outside(&setup).await;
    let made = asks(&setup, &asker(SAM), &seasons(SHOW, &[1, 2])).await;
    read(&setup).await;
    let states = states(&setup, made).await;
    assert!(states.iter().all(|(_, state)| state == "searching"), "season 1 waits for it too: {states:?}");
    setup.fake.finish_commands();
    // Sonarr has read the show again meanwhile, and no longer lists one it had.
    setup.fake.forget_episode(series, 2, 2);
    setup.fake.refuse("POST /command", 1, 500);
    read(&setup).await;
    assert_eq!(seasons_looked_for(&setup, sent), [1]);
    read(&setup).await;
    assert_eq!(seasons_looked_for(&setup, sent), [1, 2]);
    read(&setup).await;
    assert_eq!(seasons_looked_for(&setup, sent), [1, 2]);
}

#[tokio::test]
async fn a_search_never_taken_after_a_rescan_fails_so_it_can_be_asked_for_again() {
    let setup = movies().await;
    let (made, _, sent) = movie_deleted_outside(&setup).await;
    asks(&setup, &asker(SAM), &ask(HEAT)).await;
    setup.fake.finish_commands();
    setup.fake.refuse("POST /command", 0, 400);
    read(&setup).await;
    assert_eq!(states(&setup, made).await, [(HEAT, "failed".to_owned())]);
    asks(&setup, &asker(SAM), &ask(HEAT)).await;
    assert_eq!(asked_of(&setup, sent), ["RescanMovie", "MoviesSearch"]);

    // Radarr says it has the file even then.
    let setup = movies().await;
    let (made, _, sent) = movie_deleted_outside(&setup).await;
    asks(&setup, &asker(SAM), &ask(HEAT)).await;
    setup.fake.fail_commands();
    setup.fake.refuse("POST /command", 0, 400);
    for _ in 0..2 {
        read(&setup).await;
        assert_eq!(states(&setup, made).await, [(HEAT, "failed".to_owned())], "not importing");
    }
    asks(&setup, &asker(SAM), &ask(HEAT)).await;
    assert_eq!(asked_of(&setup, sent), ["RescanMovie", "RescanMovie"]);

    // Of a season, not an episode still to air, unless Sonarr had a file of it.
    for had in [false, true] {
        let setup = shows().await;
        let (made, series, _) = season_deleted_outside(&setup).await;
        if !had {
            setup.fake.stop_having(series, 2, 2);
        }
        asks(&setup, &asker(SAM), &seasons(SHOW, &[2])).await;
        sql(&setup, "UPDATE works SET date = NULL WHERE id = ?1", &[episode(2, 2)]).await;
        setup.fake.finish_commands();
        setup.fake.refuse("POST /command", 0, 400);
        read(&setup).await;
        let second = if had { "failed" } else { "wanted" };
        assert_eq!(
            states(&setup, made).await,
            [(episode(2, 1), "failed".to_owned()), (episode(2, 2), second.to_owned())]
        );
    }
}

#[tokio::test]
async fn a_search_that_waits_for_a_rescan_goes_with_the_request() {
    let setup = shows().await;
    let (sams, series, sent) = season_deleted_outside(&setup).await;
    asks(&setup, &asker(SAM), &seasons(SHOW, &[2])).await;
    let alexs = asks(&setup, &asker(ALEX), &seasons(SHOW, &[1, 2])).await;
    // Alex's waits for it too, and still does with Sam's gone.
    setup.automation.remove_request(SAM, false, sams).await.unwrap();
    setup.fake.finish_commands();
    read(&setup).await;
    assert_eq!(seasons_looked_for(&setup, sent), [1, 2]);

    // Nobody's: nothing of it is looked for or monitored.
    for e in [episode(2, 1), episode(2, 2)] {
        arrives(&setup, e, 0).await;
        leaves(&setup, e).await;
    }
    for number in 1..=2 {
        setup.fake.give_episode_file(series, 2, number);
        setup.fake.delete_episode_file(series, 2, number);
    }
    asks(&setup, &asker(ALEX), &seasons(SHOW, &[2])).await;
    let sent = setup.fake.commands().len();
    setup.automation.remove_request(ALEX, false, alexs).await.unwrap();
    setup.fake.finish_commands();
    read(&setup).await;
    assert_eq!(asked_of(&setup, sent), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rescan_that_finishes_is_noticed_within_seconds() {
    let mut setup = movies().await;
    let (_, _, sent) = movie_deleted_outside(&setup).await;
    setup.restarted_with(Timings { rescan: Duration::from_millis(20), ..Timings::default() });
    let (stop, stopping) = tokio::sync::watch::channel(false);
    let running = tokio::spawn(setup.automation.clone().run(stopping));
    asks(&setup, &asker(SAM), &ask(HEAT)).await;
    let until = async |what: &str, done: &dyn Fn() -> bool| {
        for _ in 0..500 {
            if done() {
                return;
            }
            // Its clock runs as the wall's would.
            setup.clock.advance(Duration::from_millis(500));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("{what}: {:?}", setup.fake.requests());
    };
    let asked = |call: &str| setup.fake.requests().iter().filter(|r| r.contains(call)).count();
    until("looks at the rescan", &|| asked("GET /command/") > 3).await;
    assert_eq!(asked_of(&setup, sent), ["RescanMovie"]);
    let reads = asked("GET /queue");
    until("goes on looking", &|| asked("GET /command/") > 6).await;
    assert_eq!(asked("GET /queue"), reads, "without reading all Radarr has each time");
    setup.fake.finish_commands();
    until("looks for it", &|| asked_of(&setup, sent).len() == 2).await;
    stop.send(true).unwrap();
    running.await.unwrap();
}
