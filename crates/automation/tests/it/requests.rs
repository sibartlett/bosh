//! Requests: what goes to Radarr and Sonarr, shared wants, and what
//! removing a request undoes there.

use automation::{EpisodesAsked, RequestError};
use catalog::ImportTarget;

use crate::{ALEX, FILMS, HEAT, SAM, SHOW, TV, ask, asker, episode, movies, season_of, shows};

#[tokio::test]
async fn a_request_prompts_a_read_of_its_connection() {
    let setup = movies().await;
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    let due = tokio::time::timeout(std::time::Duration::from_secs(1), setup.automation.hooks().take_due())
        .await
        .expect("prompted at once");
    assert_eq!(due, [setup.connection]);
}

#[tokio::test]
async fn a_movie_requested_is_added_searched_for_and_wanted() {
    let setup = movies().await;
    let made = setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    assert_eq!(made.library, FILMS);

    let added = setup.fake.movies();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0]["tmdbId"], 949);
    assert_eq!(added[0]["monitored"], true);
    assert_eq!(added[0]["rootFolderPath"], "/media/one", "the connection's own root folder");
    assert!(setup.fake.commands().iter().any(|c| c["name"] == "MoviesSearch"), "searched for");

    let want = setup.want_of(HEAT).await;
    assert_eq!((want.reason.as_str(), want.state.as_str(), want.library), ("request", "wanted", FILMS));
    assert_eq!(want.by, vec![SAM]);
    let mine = setup.automation.requests(Some(SAM)).await.unwrap();
    assert_eq!(mine.iter().map(|r| (r.id, r.work, r.library)).collect::<Vec<_>>(), [(made.request, HEAT, FILMS)]);
}

#[tokio::test]
async fn the_library_s_root_folder_is_where_it_goes() {
    let setup = movies().await;
    let target = ImportTarget { connection: setup.connection, root_folder: Some("/media/two".into()) };
    setup.catalog.set_import_target(FILMS, Some(&target)).await.unwrap();
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    assert_eq!(setup.fake.movies()[0]["rootFolderPath"], "/media/two");
}

#[tokio::test]
async fn two_asking_share_one_want_and_asking_again_is_already_asked() {
    let setup = movies().await;
    let sams = setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    let alexs = setup.automation.request(&asker(ALEX), &ask(HEAT)).await.unwrap();
    assert_ne!(sams.request, alexs.request, "a request each");
    assert_eq!(setup.fake.movies().len(), 1, "added once");
    let mut by = setup.want_of(HEAT).await.by;
    by.sort();
    assert_eq!(by, vec![SAM, ALEX]);
    assert!(matches!(setup.automation.request(&asker(SAM), &ask(HEAT)).await, Err(RequestError::AlreadyHere)));
}

#[tokio::test]
async fn removing_spares_others_and_the_last_takes_out_what_a_request_added() {
    let setup = movies().await;
    let sams = setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    let alexs = setup.automation.request(&asker(ALEX), &ask(HEAT)).await.unwrap();

    // Someone else's request isn't theirs to remove.
    assert!(matches!(setup.automation.remove_request(ALEX, false, sams.request).await, Err(RequestError::NotFound)));

    setup.automation.remove_request(SAM, false, sams.request).await.unwrap();
    assert_eq!(setup.fake.movies().len(), 1, "Alex still asks");
    assert_eq!(setup.want_of(HEAT).await.by, vec![ALEX]);

    // An administrator may remove anyone's.
    setup.automation.remove_request(SAM, true, alexs.request).await.unwrap();
    assert!(setup.fake.movies().is_empty(), "added by a request, with no file: taken out");
    assert!(setup.wants().await.is_empty());
    assert!(setup.automation.requests(None).await.unwrap().is_empty());
    // With no copy, nothing keeps it in the library now.
    assert!(setup.catalog.libraries_of_work(HEAT).await.unwrap().is_empty());
}

#[tokio::test]
async fn what_was_monitored_before_any_request_stays_monitored() {
    let setup = movies().await;
    let fulfiller = automation_api::fulfiller_of(setup.connections.get(setup.connection).unwrap().as_ref()).unwrap();
    let add = automation_api::Add {
        ids: automation_api::TitleIds { tmdb: Some(949), ..automation_api::TitleIds::default() },
        part: automation_api::Part::Whole,
        search: false,
        root_folder: None,
    };
    fulfiller.add(&add).await.unwrap();

    let made = setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    setup.automation.remove_request(SAM, false, made.request).await.unwrap();
    let left = setup.fake.movies();
    assert_eq!(left.len(), 1, "not taken out");
    assert_eq!(left[0]["monitored"], true, "still monitored");
}

#[tokio::test]
async fn a_service_that_s_down_refuses_and_changes_nothing() {
    let setup = movies().await;
    let made = setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    setup.fake.set_down(true);
    assert!(matches!(
        setup.automation.request(&asker(ALEX), &ask(HEAT)).await,
        Err(RequestError::ConnectionDown { connection, .. }) if connection == setup.connection
    ));
    assert!(matches!(
        setup.automation.remove_request(SAM, false, made.request).await,
        Err(RequestError::ConnectionDown { .. })
    ));
    assert_eq!(setup.automation.requests(None).await.unwrap().len(), 1, "still there");
    assert_eq!(setup.want_of(HEAT).await.by, vec![SAM]);
}

#[tokio::test]
async fn a_library_without_an_import_target_takes_no_requests() {
    let setup = movies().await;
    setup.catalog.set_import_target(FILMS, None).await.unwrap();
    assert!(matches!(setup.automation.request(&asker(SAM), &ask(HEAT)).await, Err(RequestError::NoLibrary)));
    assert!(setup.fake.movies().is_empty());
}

#[tokio::test]
async fn what_the_profile_doesn_t_see_isn_t_found() {
    let setup = movies().await;
    let elsewhere = automation::Asker { profile: SAM, access: catalog::Access::new(Some(Vec::new()), Vec::new()) };
    assert!(matches!(setup.automation.request(&elsewhere, &ask(HEAT)).await, Err(RequestError::NotFound)));
}

#[tokio::test]
async fn a_movie_with_a_copy_is_already_here() {
    let setup = movies().await;
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?1, ?1, 'scanned', 0, 0)")
        .bind(HEAT)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(matches!(setup.automation.request(&asker(SAM), &ask(HEAT)).await, Err(RequestError::AlreadyHere)));
}

#[tokio::test]
async fn a_movie_takes_no_seasons() {
    let setup = movies().await;
    let with_seasons = automation::Ask { seasons: Some(vec![1]), ..ask(HEAT) };
    assert!(matches!(
        setup.automation.request(&asker(SAM), &with_seasons).await,
        Err(RequestError::Invalid { field: "seasons", .. })
    ));
}

#[tokio::test]
async fn a_season_requested_wants_its_missing_episodes() {
    let setup = shows().await;
    setup.automation.request(&asker(SAM), &ask(season_of(1))).await.unwrap();

    let series = setup.fake.series();
    assert_eq!(series.len(), 1);
    let monitored: Vec<(u64, bool)> = series[0]["seasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["seasonNumber"].as_u64().unwrap(), s["monitored"].as_bool().unwrap()))
        .collect();
    assert_eq!(monitored, [(1, true), (2, false)]);

    let wanted: Vec<_> = setup.wants().await.into_iter().map(|w| (w.work, w.reason, w.library)).collect();
    assert_eq!(wanted, [(episode(1, 2), "request".to_owned(), TV)], "the first episode is here");
}

#[tokio::test]
async fn seasons_and_episodes_together_are_refused() {
    let setup = shows().await;
    let both = automation::Ask { seasons: Some(vec![1]), episodes: Some(EpisodesAsked::All), ..ask(SHOW) };
    assert!(matches!(
        setup.automation.request(&asker(SAM), &both).await,
        Err(RequestError::Invalid { field: "seasons", .. })
    ));
}

#[tokio::test]
async fn removing_one_season_of_two_unmonitors_only_that_one() {
    let setup = shows().await;
    let first = setup.automation.request(&asker(SAM), &ask(season_of(1))).await.unwrap();
    setup.automation.request(&asker(ALEX), &ask(season_of(2))).await.unwrap();
    assert_eq!(setup.wants().await.len(), 3);

    setup.automation.remove_request(SAM, false, first.request).await.unwrap();
    let series = setup.fake.series();
    assert_eq!(series.len(), 1, "Alex's season keeps the show");
    let monitored: Vec<bool> =
        series[0]["seasons"].as_array().unwrap().iter().map(|s| s["monitored"].as_bool().unwrap()).collect();
    assert_eq!(monitored, [false, true]);
    let left: Vec<_> = setup.wants().await.into_iter().map(|w| w.work).collect();
    assert_eq!(left.len(), 2);
    assert!(!left.contains(&episode(1, 2)));
}

#[tokio::test]
async fn a_request_is_undone_where_it_went_after_the_library_s_target_changes() {
    let setup = movies().await;
    let made = setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    setup.catalog.set_import_target(FILMS, None).await.unwrap();
    setup.automation.remove_request(SAM, false, made.request).await.unwrap();
    assert!(setup.fake.movies().is_empty(), "taken out of the Radarr it was sent to");
}

#[tokio::test]
async fn a_show_with_some_files_is_never_taken_out() {
    let setup = shows().await;
    let made = setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap();
    let series = setup.fake.series()[0]["id"].as_i64().unwrap();
    setup.fake.give_episode_file(series, 1, 2);
    setup.automation.remove_request(SAM, false, made.request).await.unwrap();
    assert_eq!(setup.fake.series().len(), 1, "it has a file: left, unmonitored");
}

#[tokio::test]
async fn a_season_the_show_doesn_t_have_is_refused() {
    let setup = shows().await;
    let ninth = automation::Ask { seasons: Some(vec![9]), ..ask(SHOW) };
    assert!(matches!(
        setup.automation.request(&asker(SAM), &ninth).await,
        Err(RequestError::Invalid { field: "seasons", .. })
    ));
    assert!(setup.fake.series().is_empty());
}

#[tokio::test]
async fn a_profile_removed_takes_the_wants_only_it_asked_for() {
    let setup = shows().await;
    setup.automation.request(&asker(ALEX), &ask(season_of(1))).await.unwrap();
    setup.automation.request(&asker(ALEX), &ask(season_of(2))).await.unwrap();
    setup.automation.request(&asker(SAM), &ask(season_of(2))).await.unwrap();
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("DELETE FROM profiles WHERE id = ?1").bind(ALEX).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let mut left: Vec<_> = setup.wants().await.into_iter().map(|w| (w.work, w.by)).collect();
    left.sort();
    assert_eq!(left, [(episode(2, 1), vec![SAM]), (episode(2, 2), vec![SAM])]);
}

#[tokio::test]
async fn only_a_seasons_request_that_failed_long_ago_is_removed_for_it() {
    let setup = shows().await;
    let whole = setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap();
    let seasons = setup.automation.request(&asker(ALEX), &ask(season_of(2))).await.unwrap();
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("UPDATE wants SET state = 'failed', ended = 0").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let removable = setup.catalog.requests_failed_before(setup.now).await.unwrap();
    assert_eq!(removable, vec![seasons.request], "a whole show's waits for what's to come");
    assert!(!removable.contains(&whole.request));
}

#[tokio::test]
async fn a_request_follows_its_work_merged_into_another_and_stays_in_its_library() {
    let setup = movies().await;
    let made = setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    let other = uuid::Uuid::from_u128(101);
    // As a match merges a work: its wants move, then it goes.
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (?1, 'movie', ?1, 'en', 'Heat', 'heat', 'provider', 0)",
    )
    .bind(other)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE wants SET work_id = ?1 WHERE work_id = ?2")
        .bind(other)
        .bind(HEAT)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM works WHERE id = ?1").bind(HEAT).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    let request = setup.catalog.request(made.request).await.unwrap().unwrap();
    assert_eq!(request.work, other);
    assert_eq!(setup.catalog.libraries_of_work(other).await.unwrap(), vec![FILMS], "placed again");
    assert_eq!(setup.want_of(other).await.by, vec![SAM]);
}

#[tokio::test]
async fn widened_to_coming_episodes_counts_coming_from_the_widening() {
    let setup = shows().await;
    let made = setup.automation.request(&asker(SAM), &ask(season_of(1))).await.unwrap();
    // Made a month ago; a third season began since, one episode out ten
    // days ago and one out in ten days.
    let zone = context::Context::system().zone();
    let day = |days: i64| zone.date_at(setup.now + days * crate::DAY).to_string();
    let third = uuid::Uuid::from_u128(303);
    let (aired, airing) = (uuid::Uuid::from_u128(431), uuid::Uuid::from_u128(432));
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("UPDATE requests SET made = ?2 WHERE id = ?1")
        .bind(made.request)
        .bind(setup.now - 30 * crate::DAY)
        .execute(&mut *tx)
        .await
        .unwrap();
    crate::work(&mut tx, third, "season", Some(SHOW), SHOW, Some(3), None).await;
    crate::work(&mut tx, aired, "episode", Some(third), SHOW, Some(1), Some(&day(-10))).await;
    crate::work(&mut tx, airing, "episode", Some(third), SHOW, Some(2), Some(&day(10))).await;
    tx.commit().await.unwrap();

    let coming = automation::Ask { episodes: Some(EpisodesAsked::Coming), ..ask(SHOW) };
    let widened = setup.automation.request(&asker(SAM), &coming).await.unwrap();
    assert_eq!(widened.request, made.request, "widened");
    // The hourly upkeep looks for what the request asks for that came since.
    setup.automation.read(setup.connection, true).await.unwrap();
    let wanted: Vec<_> = setup.wants().await.into_iter().map(|w| w.work).collect();
    assert!(wanted.contains(&airing), "still to come when it was widened");
    assert!(!wanted.contains(&aired), "out before it was widened to coming episodes: {wanted:?}");
}

#[tokio::test]
async fn two_works_of_one_title_count_as_one_anothers_requests() {
    let setup = shows().await;
    // Before the catalog merges them, a second work knows the show by
    // TMDB's id alone, the first by TheTVDB's.
    let other = uuid::Uuid::from_u128(250);
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("DELETE FROM work_ids WHERE work_id = ?1 AND provider = 'tmdb'")
        .bind(SHOW)
        .execute(&mut *tx)
        .await
        .unwrap();
    crate::work(&mut tx, other, "show", None, other, None, None).await;
    crate::ids(&mut tx, other, "show", &[("tmdb", "1396")]).await;
    tx.commit().await.unwrap();

    let sams = setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap();
    let coming = automation::Ask { episodes: Some(EpisodesAsked::Coming), ..ask(other) };
    setup.automation.request(&asker(ALEX), &coming).await.unwrap();
    assert_eq!(setup.fake.series().len(), 1, "one title");

    setup.automation.remove_request(SAM, false, sams.request).await.unwrap();
    let series = setup.fake.series();
    assert_eq!(series.len(), 1, "Alex's request, of the other work, keeps the title a request added");
    assert_eq!(series[0]["monitored"], true, "and its coming episodes");
}

#[tokio::test]
async fn requests_that_go_with_their_profiles_are_taken_back_there() {
    let setup = movies().await;
    setup.automation.request(&asker(ALEX), &ask(HEAT)).await.unwrap();
    // The account goes, and its profiles with it.
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("DELETE FROM accounts WHERE id = ?1").bind(SAM).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert!(setup.automation.requests(None).await.unwrap().is_empty());
    assert_eq!(setup.fake.movies().len(), 1, "until its connection is next read");

    setup.fake.set_down(true);
    let _ = setup.automation.read(setup.connection, false).await;
    setup.fake.set_down(false);
    assert_eq!(setup.catalog.released_connections().await.unwrap(), [setup.connection], "kept for the next read");

    setup.automation.read(setup.connection, false).await.unwrap();
    assert!(setup.fake.movies().is_empty(), "added by a request, with no file: taken out");
    assert!(setup.catalog.released_connections().await.unwrap().is_empty());
}

#[tokio::test]
async fn requests_that_go_with_their_library_spare_others_and_what_was_there_before() {
    let setup = shows().await;
    // Sam asks for the first season into the library, Alex for the
    // second into another that sends to the same Sonarr.
    let other = uuid::Uuid::from_u128(12);
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'Other', 'shows', 1, 'en', 'US', 0, 0)",
    )
    .bind(other)
    .execute(&mut *tx)
    .await
    .unwrap();
    crate::in_library(&mut tx, other, SHOW, None, SHOW, "show").await;
    tx.commit().await.unwrap();
    let target = ImportTarget { connection: setup.connection, root_folder: None };
    setup.catalog.set_import_target(other, Some(&target)).await.unwrap();
    setup.automation.request(&asker(SAM), &automation::Ask { library: Some(TV), ..ask(season_of(1)) }).await.unwrap();
    let second = automation::Ask { seasons: Some(vec![2]), library: Some(other), ..ask(SHOW) };
    setup.automation.request(&asker(ALEX), &second).await.unwrap();

    setup.catalog.remove_library(TV).await.unwrap();
    setup.automation.read(setup.connection, false).await.unwrap();
    let series = setup.fake.series();
    assert_eq!(series.len(), 1, "Alex's season keeps the show");
    let monitored: Vec<bool> =
        series[0]["seasons"].as_array().unwrap().iter().map(|s| s["monitored"].as_bool().unwrap()).collect();
    assert_eq!(monitored, [false, true], "only the season that went with its library is unmonitored");
}

#[tokio::test]
async fn requests_of_one_title_that_go_together_are_each_taken_back() {
    let setup = shows().await;
    // Sonarr has the show already, looking for what's to come.
    let fulfiller = automation_api::fulfiller_of(setup.connections.get(setup.connection).unwrap().as_ref()).unwrap();
    let add = automation_api::Add {
        ids: automation_api::TitleIds { tvdb: Some(81189), ..automation_api::TitleIds::default() },
        part: automation_api::Part::Coming,
        search: false,
        root_folder: None,
    };
    fulfiller.add(&add).await.unwrap();
    setup.automation.request(&asker(SAM), &ask(season_of(1))).await.unwrap();
    let alexs = setup.automation.request(&asker(ALEX), &ask(season_of(2))).await.unwrap();
    // Alex's made before titles were kept: the same title by its ids.
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("UPDATE requests SET title_id = NULL WHERE id = ?1")
        .bind(alexs.request)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    setup.catalog.remove_library(TV).await.unwrap();
    setup.automation.read(setup.connection, false).await.unwrap();
    let series = setup.fake.series();
    assert_eq!(series.len(), 1, "it was there before any request");
    assert_eq!(series[0]["monitored"], true, "as it was");
    let monitored: Vec<bool> =
        series[0]["seasons"].as_array().unwrap().iter().map(|s| s["monitored"].as_bool().unwrap()).collect();
    assert_eq!(monitored, [false, false], "neither season asked for is looked for now");
}

#[tokio::test]
async fn a_request_gone_is_taken_back_from_the_title_it_was_sent_to() {
    let setup = movies().await;
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    // The work's ids corrected since: it's found by the title it went to.
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("UPDATE work_ids SET value = '950' WHERE work_id = ?1 AND provider = 'tmdb'")
        .bind(HEAT)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM accounts WHERE id = ?1").bind(SAM).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    setup.automation.read(setup.connection, false).await.unwrap();
    assert!(setup.fake.movies().is_empty(), "added by the request, with no file: taken out");
}

#[tokio::test]
async fn a_request_released_whose_service_answers_unreadably_is_tried_less_often_then_let_go() {
    let setup = movies().await;
    setup.automation.request(&asker(ALEX), &ask(HEAT)).await.unwrap();
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("DELETE FROM accounts WHERE id = ?1").bind(SAM).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    setup.fake.set_garbled(true);
    let _ = setup.automation.read(setup.connection, false).await;
    let tries = async || -> Vec<(i64, Option<i64>)> {
        sqlx::query_as("SELECT tries, retry_at FROM requests_released").fetch_all(setup.db.read()).await.unwrap()
    };
    let kept = tries().await;
    assert_eq!(kept.len(), 1, "kept to try again");
    assert_eq!(kept[0].0, 1);
    assert!(kept[0].1.is_some_and(|at| at >= setup.now + catalog::RELEASE_RETRY_FIRST_MS), "later: {kept:?}");
    assert!(setup.catalog.released_connections().await.unwrap().is_empty(), "not at the next read");

    // Its last try: let go, though the service never answered.
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("UPDATE requests_released SET tries = ?1, retry_at = 0")
        .bind(catalog::RELEASE_TRIES_AT_MOST - 1)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let _ = setup.automation.read(setup.connection, false).await;
    assert!(tries().await.is_empty(), "let go");
    setup.fake.set_garbled(false);
    assert_eq!(setup.fake.movies().len(), 1, "never taken back");
}

#[tokio::test]
async fn a_request_released_waiting_to_be_tried_again_still_asks_of_its_title() {
    let setup = movies().await;
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    setup.automation.request(&asker(ALEX), &ask(HEAT)).await.unwrap();
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("DELETE FROM accounts WHERE id = ?1").bind(SAM).execute(&mut *tx).await.unwrap();
    // The first of the two waits to be tried again.
    sqlx::query(
        "UPDATE requests_released SET tries = 1, retry_at = ?1 WHERE id = (SELECT min(id) FROM requests_released)",
    )
    .bind(setup.now + crate::DAY)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let released: i64 =
        sqlx::query_scalar("SELECT count(*) FROM requests_released").fetch_one(setup.db.read()).await.unwrap();
    assert_eq!(released, 2);

    setup.automation.read(setup.connection, false).await.unwrap();
    assert_eq!(setup.fake.movies().len(), 1, "the one waiting still asks for it");
}

#[tokio::test]
async fn a_request_merged_into_one_through_another_connection_is_released_through_its_own() {
    let setup = movies().await;
    // Sam's request goes to the first Radarr; then the library sends to a
    // second, and Sam asks there for another work of the same film (which
    // TMDB's id now names, until the catalog merges them).
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    let other = uuid::Uuid::from_u128(101);
    let mut tx = setup.db.write().await.unwrap();
    crate::work(&mut tx, other, "movie", None, other, None, None).await;
    crate::in_library(&mut tx, FILMS, other, None, other, "movie").await;
    sqlx::query("UPDATE work_ids SET work_id = ?1 WHERE work_id = ?2 AND provider = 'tmdb'")
        .bind(other)
        .bind(HEAT)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let second = crate::second_radarr(&setup).await;
    let target = ImportTarget { connection: second.1, root_folder: None };
    setup.catalog.set_import_target(FILMS, Some(&target)).await.unwrap();
    let kept = setup.automation.request(&asker(SAM), &ask(other)).await.unwrap();
    assert_eq!((setup.fake.movies().len(), second.0.movies().len()), (1, 1));

    // The catalog merges Heat into the other: its wants move, then it goes.
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("UPDATE wants SET work_id = ?1 WHERE work_id = ?2")
        .bind(other)
        .bind(HEAT)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM works WHERE id = ?1").bind(HEAT).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let left: Vec<_> = setup.automation.requests(Some(SAM)).await.unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(left, [kept.request], "one request, the second's");
    let theirs: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM want_requests wr JOIN wants w ON w.id = wr.want_id
         WHERE wr.request_id = ?1 AND w.rule_id = ?2",
    )
    .bind(kept.request)
    .bind(setup.connection)
    .fetch_one(setup.db.read())
    .await
    .unwrap();
    assert_eq!(theirs, 0, "the first's wants went with the request folded away");

    assert_eq!(setup.catalog.released_connections().await.unwrap(), [setup.connection]);
    setup.automation.read(setup.connection, false).await.unwrap();
    assert!(setup.fake.movies().is_empty(), "added by the request folded away, with no file: taken out");
    assert_eq!(second.0.movies().len(), 1, "the second keeps it");
    assert!(setup.catalog.released_connections().await.unwrap().is_empty());
    let request = setup.automation.requests(Some(SAM)).await.unwrap().remove(0);
    let failed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM want_requests wr JOIN wants w ON w.id = wr.want_id
         WHERE wr.request_id = ?1 AND w.state = 'failed'",
    )
    .bind(request.id)
    .fetch_one(setup.db.read())
    .await
    .unwrap();
    assert_eq!(failed, 0, "the request kept isn't failed by the first's read");
}

#[tokio::test]
async fn a_merged_show_asks_the_other_sonarr_for_the_extra_season() {
    let mut setup = shows().await;
    // Two matches of one show, one season each. The library changes
    // Sonarr between Sam's requests.
    let other = uuid::Uuid::from_u128(250);
    let mut tx = setup.db.write().await.unwrap();
    crate::work(&mut tx, other, "show", None, other, None, None).await;
    crate::in_library(&mut tx, TV, other, None, other, "show").await;
    sqlx::query("UPDATE work_ids SET work_id = ?1 WHERE work_id = ?2 AND provider = 'tmdb'")
        .bind(other)
        .bind(SHOW)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE works SET root_id = ?1, parent_id = CASE WHEN id = ?2 THEN ?1 ELSE parent_id END
                 WHERE id = ?2 OR parent_id = ?2",
    )
    .bind(other)
    .bind(season_of(2))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    setup.automation.request(&asker(SAM), &ask(season_of(2))).await.unwrap();
    let fake = servarr::fake::FakeServarr::sonarr(crate::KEY, setup.now, vec![crate::series(setup.now)]).await;
    let (second, connection) = crate::second_service(&setup, fake, "sonarr").await;
    setup.catalog.set_import_target(TV, Some(&ImportTarget { connection, root_folder: None })).await.unwrap();
    let kept = setup.automation.request(&asker(SAM), &ask(season_of(1))).await.unwrap();
    let old = setup.catalog.wants_on(setup.connection).await.unwrap().remove(0);

    let mut tx = setup.db.write().await.unwrap();
    sqlx::query(
        "UPDATE works SET root_id = ?1, parent_id = CASE WHEN parent_id = ?2 THEN ?1 ELSE parent_id END
                 WHERE root_id = ?2 AND id != ?2",
    )
    .bind(SHOW)
    .bind(other)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("DELETE FROM works WHERE id = ?1").bind(other).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let request = setup.catalog.request(kept.request).await.unwrap().unwrap();
    assert_eq!(request.asked.seasons.into_iter().collect::<Vec<_>>(), [1, 2]);
    assert_eq!(setup.catalog.wants_on(connection).await.unwrap().len(), 3);
    let late = catalog::WantProgress { state: "failed", note: Some("removed".into()), progress: None, done_at: None };
    assert!(!setup.catalog.set_want_progress(setup.connection, old.id, old.since, &late).await.unwrap());
    setup.automation.read(setup.connection, false).await.unwrap();
    assert!(setup.fake.series().is_empty());

    second.set_down(true);
    assert!(setup.automation.read(connection, false).await.is_err());
    second.set_down(false);

    // Before the retry, the same Sonarr's request for a third match
    // survives another merge. Its episodes have already moved to SHOW.
    let mut tx = setup.db.write().await.unwrap();
    crate::work(&mut tx, other, "show", None, other, None, None).await;
    sqlx::query("UPDATE requests SET work_id = ?1 WHERE id = ?2")
        .bind(other)
        .bind(kept.request)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO requests (id, profile_id, work_id, library_id, connection_id, episodes, seasons, made, seq, title_id)
                 SELECT ?1, profile_id, ?2, library_id, connection_id, 'seasons', '[1]', made, seq, title_id
                 FROM requests WHERE id = ?3")
        .bind(uuid::Uuid::from_u128(251)).bind(SHOW).bind(kept.request).execute(&mut *tx).await.unwrap();
    sqlx::query("DELETE FROM works WHERE id = ?1").bind(other).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    setup.restarted();
    for _ in 0..2 {
        setup.automation.read(connection, false).await.unwrap();
    }
    assert_eq!(second.series()[0]["seasons"][1]["monitored"], true);
    let searches: Vec<_> = second.commands().into_iter().filter(|c| c["name"] == "SeasonSearch").collect();
    assert_eq!(searches.len(), 1, "{searches:?}");
    assert_eq!(searches[0]["body"]["seasonNumber"], 2);
}
