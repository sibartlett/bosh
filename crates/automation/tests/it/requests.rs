//! Requests: what goes to Radarr and Sonarr, shared wants, and what
//! removing a request undoes there.

use automation::{EpisodesAsked, RequestError};
use catalog::{Access, ImportTarget, Rule};
use uuid::Uuid;

use crate::{ALEX, DAY, FILMS, HEAT, SAM, SHOW, TV, ask, asker, episode, movies, season_of, shows};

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

/// Busy or failing, it answers: that's told from a service nothing answers
/// at, whether its connection was open or it kept it from opening.
#[tokio::test]
async fn a_service_that_s_busy_or_failing_is_told_from_one_that_s_away() {
    let setup = movies().await;
    let made = setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    for open in [true, false] {
        for (status, busy) in [(503, true), (500, true), (502, false), (401, false)] {
            setup.fake.set_failing(status);
            if !open {
                setup.connections.open(setup.connection).await.unwrap_err();
                assert!(setup.connections.get(setup.connection).is_none());
            }
            let asked = setup.automation.request(&asker(ALEX), &ask(HEAT)).await.map(|_| ());
            let removed = setup.automation.remove_request(SAM, false, made.request).await.map(|_| ());
            for refused in [asked, removed] {
                match refused {
                    Err(RequestError::ConnectionDown { failing, .. }) => {
                        assert_eq!(failing, busy, "{status}, open: {open}");
                    }
                    other => panic!("{status}, open: {open}: {other:?}"),
                }
            }
        }
    }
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
    let removable = setup.catalog.requests_failed_before(setup.now, &[]).await.unwrap();
    assert_eq!(removable, vec![seasons.request], "a whole show's waits for what's to come");
    assert!(!removable.contains(&whole.request));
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

    setup.catalog.remove_library(TV, &|_, _| catalog::Named::default()).await.unwrap();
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

    setup.catalog.remove_library(TV, &|_, _| catalog::Named::default()).await.unwrap();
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

/// Labels `works`, and who asks as Sam without seeing that label.
pub(crate) async fn hidden(setup: &crate::Setup, works: &[Uuid]) -> automation::Asker {
    for work in works {
        setup.catalog.set_work_labels(*work, &["Scary".into()]).await.unwrap();
    }
    let rule = Rule { hidden: vec!["Scary".into()], ..Rule::default() };
    automation::Asker { profile: SAM, access: Access::new(None, vec![rule]) }
}

pub(crate) async fn set_wants(setup: &crate::Setup, works: &[Uuid], state: &str, ended: Option<i64>) {
    let mut tx = setup.db.write().await.unwrap();
    for work in works {
        sqlx::query("UPDATE wants SET state = ?2, ended = ?3 WHERE work_id = ?1")
            .bind(work)
            .bind(state)
            .bind(ended)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn what_a_request_can_ask_for_goes_by_the_episodes_its_profile_sees() {
    let setup = shows().await;
    let sam = hidden(&setup, &[episode(1, 2), episode(2, 1), episode(2, 2)]).await;
    let seasons = |seasons: &[u32]| automation::Ask { seasons: Some(seasons.to_vec()), ..ask(SHOW) };
    let asked = async |ask: &automation::Ask| setup.automation.request(&sam, ask).await;
    assert!(matches!(asked(&seasons(&[2])).await, Err(RequestError::Invalid { field: "seasons", .. })));
    assert!(matches!(asked(&seasons(&[1])).await, Err(RequestError::AlreadyHere)));
    assert!(matches!(asked(&ask(SHOW)).await, Err(RequestError::AlreadyHere)));
    assert!(setup.fake.series().is_empty(), "nothing was sent");

    // What's still to come of a show that goes on can be asked for all the same.
    let coming = automation::Ask { episodes: Some(EpisodesAsked::Coming), ..ask(SHOW) };
    asked(&coming).await.unwrap();
    // Someone who sees them all asks for them all.
    setup.automation.request(&asker(ALEX), &seasons(&[1, 2])).await.unwrap();
    assert_eq!(setup.wants().await.len(), 3);
}

#[tokio::test]
async fn a_season_asked_for_is_wanted_whole_and_asked_again_for_what_its_profile_sees() {
    let setup = shows().await;
    let sam = hidden(&setup, &[episode(2, 2)]).await;
    setup.automation.request(&sam, &ask(season_of(2))).await.unwrap();
    let mut wanted: Vec<_> = setup.wants().await.into_iter().map(|w| w.work).collect();
    wanted.sort();
    assert_eq!(wanted, [episode(2, 1), episode(2, 2)], "as Sonarr gets it, and an administrator follows it");

    set_wants(&setup, &[episode(2, 2)], "failed", Some(1)).await;
    let again = setup.automation.request(&sam, &ask(season_of(2))).await;
    assert!(matches!(again, Err(RequestError::AlreadyHere)));
    set_wants(&setup, &[episode(2, 1)], "failed", Some(1)).await;
    setup.automation.request(&sam, &ask(season_of(2))).await.unwrap();
    assert!(setup.wants().await.iter().all(|w| w.state == "wanted"));
}

#[tokio::test]
async fn a_request_widened_counts_an_episode_once_when_its_copy_has_gone() {
    let setup = shows().await;
    let sam = asker(SAM);
    setup.automation.request(&sam, &ask(season_of(2))).await.unwrap();
    set_wants(&setup, &[episode(2, 1)], "met", Some(1)).await;
    let both = automation::Ask { seasons: Some(vec![1, 2]), ..ask(SHOW) };
    let request = setup.automation.request(&sam, &both).await.unwrap().request;
    let wants =
        setup.catalog.requests_wants(&[request], &Access::everything()).await.unwrap().remove(&request).unwrap();
    let mut works: Vec<_> = wants.iter().map(|w| (w.work, w.state.as_str())).collect();
    works.sort();
    assert_eq!(works, [episode(1, 2), episode(2, 1), episode(2, 2)].map(|e| (e, "wanted")));
}

#[tokio::test]
async fn a_seasons_request_keeps_what_arrived_until_all_of_it_is_done() {
    let setup = shows().await;
    let sam = hidden(&setup, &[episode(2, 2)]).await;
    let made = setup.automation.request(&sam, &ask(season_of(2))).await.unwrap();
    let whole = setup.automation.request(&asker(ALEX), &ask(SHOW)).await.unwrap();
    let states = async |request: Uuid, access: &Access| {
        let mut wants = setup.catalog.requests_wants(&[request], access).await.unwrap();
        wants.remove(&request).unwrap_or_default().into_iter().map(|w| w.state).collect::<Vec<_>>()
    };
    // A day after they were made.
    let before = setup.now + DAY;
    let forget = async || {
        setup.catalog.forget_requests(before, &[]).await.unwrap();
        setup.catalog.forget_wants(before).await.unwrap();
    };
    // Long ago, but for one still wanted.
    set_wants(&setup, &[episode(1, 2), episode(2, 1)], "met", Some(1)).await;
    forget().await;
    assert_eq!(states(made.request, &sam.access).await, ["met"], "ready, and it stays so");
    assert_eq!(states(made.request, &Access::everything()).await.len(), 2);
    assert_eq!(states(whole.request, &Access::everything()).await.len(), 2, "the season's alone are kept");

    // It fails: the request goes once that's as long ago.
    set_wants(&setup, &[episode(2, 2)], "failed", Some(before)).await;
    assert!(setup.catalog.requests_failed_before(before, &[]).await.unwrap().is_empty());
    set_wants(&setup, &[episode(2, 2)], "failed", Some(1)).await;
    assert_eq!(setup.catalog.requests_failed_before(before, &[]).await.unwrap(), [made.request]);

    // It arrives: the request goes with its wants, once that's as long ago.
    set_wants(&setup, &[episode(2, 2)], "met", Some(before)).await;
    assert!(setup.catalog.requests_failed_before(before, &[]).await.unwrap().is_empty());
    forget().await;
    assert_eq!(states(made.request, &sam.access).await, ["met"], "ready until all of it has had its time");
    set_wants(&setup, &[episode(2, 2)], "met", Some(1)).await;
    forget().await;
    let left: Vec<_> = setup.automation.requests(None).await.unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(left, [whole.request], "a whole show's stays for what's to come");
}
