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
