//! Reading progress back: the queue, the history and files arriving move a
//! want along; a failed want can be asked for again.

use automation::RequestError;
use serde_json::json;

use crate::{ALEX, HEAT, SAM, ask, asker, episode, movies, season_of, shows};

#[tokio::test]
async fn a_want_moves_from_searching_to_downloading_to_importing() {
    let setup = movies().await;
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    let movie = setup.fake.movies()[0]["id"].as_i64().unwrap();

    // The search queued when it was added is still running.
    assert!(setup.automation.read(setup.connection, false).await.unwrap(), "on its way");
    assert_eq!(setup.want_of(HEAT).await.state, "searching");

    setup.fake.finish_commands();
    setup.fake.add_queued(json!({
        "movieId": movie, "status": "downloading", "trackedDownloadStatus": "ok",
        "trackedDownloadState": "downloading", "size": 1000, "sizeleft": 250, "downloadId": "SAB_1",
    }));
    setup.automation.read(setup.connection, false).await.unwrap();
    let want = setup.want_of(HEAT).await;
    assert_eq!((want.state.as_str(), want.progress), ("downloading", Some(0.75)));

    setup.fake.clear_queue();
    setup.fake.give_movie_file(movie);
    setup.automation.read(setup.connection, false).await.unwrap();
    let want = setup.want_of(HEAT).await;
    assert_eq!((want.state.as_str(), want.progress), ("importing", None));
}

#[tokio::test]
async fn a_file_the_library_never_finds_is_noted_and_the_library_scanned_again() {
    let mut setup = movies().await;
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    let movie = setup.fake.movies()[0]["id"].as_i64().unwrap();
    setup.fake.finish_commands();
    setup.fake.give_movie_file(movie);
    setup.automation.read(setup.connection, false).await.unwrap();
    let want = setup.want_of(HEAT).await;
    assert_eq!((want.state.as_str(), want.note.as_deref()), ("importing", None));

    // A while on, still not found: Radarr's root folder isn't one of the library's folders.
    setup.clock.advance(std::time::Duration::from_secs(29 * 60));
    setup.automation.read(setup.connection, false).await.unwrap();
    assert_eq!(setup.want_of(HEAT).await.note, None, "not yet");
    setup.clock.advance(std::time::Duration::from_secs(60));
    setup.automation.read(setup.connection, false).await.unwrap();
    let want = setup.want_of(HEAT).await;
    assert_eq!((want.state.as_str(), want.note.as_deref()), ("importing", Some("not_found")));

    // A restart forgets when it was filed, but not that it's unfound.
    setup.restarted();
    setup.automation.read(setup.connection, false).await.unwrap();
    assert_eq!(setup.want_of(HEAT).await.note.as_deref(), Some("not_found"), "still noted");
}

#[tokio::test]
async fn a_request_just_made_keeps_its_connection_read_often_for_an_hour() {
    let setup = movies().await;
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    setup.fake.finish_commands();
    let active = setup.automation.read(setup.connection, false).await.unwrap();
    assert_eq!(setup.want_of(HEAT).await.state, "wanted");
    assert!(active, "its download may not be listed yet");
    setup.clock.advance(std::time::Duration::from_secs(61 * 60));
    assert!(!setup.automation.read(setup.connection, false).await.unwrap(), "an hour on, read hourly");
}

#[tokio::test]
async fn a_failed_download_fails_the_want_and_asking_again_sends_it_again() {
    let setup = movies().await;
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    let movie = setup.fake.movies()[0]["id"].as_i64().unwrap();
    setup.fake.finish_commands();
    setup.event(("movieId", movie), "downloadFailed", 5_000);
    assert!(!setup.automation.read(setup.connection, false).await.unwrap(), "nothing on its way");
    let want = setup.want_of(HEAT).await;
    assert_eq!((want.state.as_str(), want.note.as_deref()), ("failed", Some("download_failed")));

    // Read again, it stays failed: the event isn't new, but the want is.
    setup.automation.read(setup.connection, false).await.unwrap();
    assert_eq!(setup.want_of(HEAT).await.state, "failed");

    let searches = setup.fake.commands().len();
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    assert_eq!(setup.want_of(HEAT).await.state, "wanted", "sent again");
    assert!(setup.fake.commands().len() > searches, "looked for again");
}

#[tokio::test]
async fn a_title_taken_out_there_fails_its_request() {
    let setup = movies().await;
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    let fulfiller = automation_api::fulfiller_of(setup.connections.get(setup.connection).unwrap().as_ref()).unwrap();
    let movie = setup.fake.movies()[0]["id"].as_i64().unwrap();
    fulfiller.remove(movie).await.unwrap();
    setup.automation.read(setup.connection, false).await.unwrap();
    let want = setup.want_of(HEAT).await;
    assert_eq!((want.state.as_str(), want.note.as_deref()), ("failed", Some("removed")));
}

#[tokio::test]
async fn an_episode_s_file_arriving_moves_its_want_to_importing() {
    let setup = shows().await;
    setup.automation.request(&asker(SAM), &ask(season_of(2))).await.unwrap();
    let series = setup.fake.series()[0]["id"].as_i64().unwrap();
    setup.fake.finish_commands();
    setup.fake.give_episode_file(series, 2, 1);
    setup.automation.read(setup.connection, false).await.unwrap();
    assert_eq!(setup.want_of(episode(2, 1)).await.state, "importing");
    assert_eq!(setup.want_of(episode(2, 2)).await.state, "wanted");
}

#[tokio::test]
async fn titles_monitored_there_that_no_request_covers_are_fulfiller_wants() {
    let setup = movies().await;
    let fulfiller = automation_api::fulfiller_of(setup.connections.get(setup.connection).unwrap().as_ref()).unwrap();
    let add = automation_api::Add {
        ids: automation_api::TitleIds { tmdb: Some(949), ..automation_api::TitleIds::default() },
        part: automation_api::Part::Whole,
        search: false,
        root_folder: None,
    };
    fulfiller.add(&add).await.unwrap();
    setup.automation.read(setup.connection, true).await.unwrap();
    let want = setup.want_of(HEAT).await;
    assert_eq!((want.reason.as_str(), want.by.as_slice()), ("fulfiller", &[][..]));

    // A request takes its place.
    setup.automation.request(&asker(ALEX), &ask(HEAT)).await.unwrap();
    let want = setup.want_of(HEAT).await;
    assert_eq!((want.reason.as_str(), want.by), ("request", vec![ALEX]));
}

#[tokio::test]
async fn a_request_s_history_is_read_a_page_at_a_time() {
    let setup = movies().await;
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    let movie = setup.fake.movies()[0]["id"].as_i64().unwrap();
    setup.fake.finish_commands();
    // The failure, then more grabs of other titles than a page holds: the
    // newest first, so the failure is on the second page.
    setup.event(("movieId", movie), "downloadFailed", 5_000);
    for other in 0..(servarr::HISTORY_PAGE as i64 + 10) {
        setup.event(("movieId", 1000 + other), "grabbed", 10_000);
    }
    setup.automation.read(setup.connection, false).await.unwrap();
    assert_eq!(setup.want_of(HEAT).await.state, "failed", "found past the first page");
    assert!(setup.fake.requests().iter().any(|r| r.contains("history?page=2")));
}

#[tokio::test]
async fn a_request_down_is_refused_not_lost() {
    let setup = movies().await;
    setup.fake.set_down(true);
    assert!(matches!(
        setup.automation.request(&asker(SAM), &ask(HEAT)).await,
        Err(RequestError::ConnectionDown { .. })
    ));
    assert!(setup.wants().await.is_empty());
    assert!(setup.automation.read(setup.connection, false).await.is_err());
}

#[tokio::test]
async fn a_connection_opening_after_the_reads_start_is_read_as_it_opens() {
    let setup = movies().await;
    setup.connections.close(setup.connection).await;
    let (stop, stopping) = tokio::sync::watch::channel(false);
    let running = tokio::spawn(setup.automation.clone().run(stopping));
    let queue_reads = || setup.fake.requests().iter().filter(|r| r.contains("queue")).count();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(queue_reads(), 0, "not read while it's closed");

    setup.connections.open(setup.connection).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while queue_reads() == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("read once it opens, not an hour on");
    stop.send(true).unwrap();
    running.await.unwrap();
}
