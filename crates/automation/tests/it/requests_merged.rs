//! Requests of works the catalog merges: which one stays, on which
//! connection, and what it's sent there.

use automation::{Ask, EpisodesAsked};
use catalog::{ImportTarget, Metadata, WantOn, Written};
use servarr::fake::{FakeSeries, FakeServarr};
use uuid::Uuid;

use crate::{
    ALEX, DAY, FILMS, HEAT, SAM, SHOW, Setup, TV, arrives, ask, asker, episode, movies, season_of, shows, sql,
};

/// Another work of Heat.
const HEAT_TOO: Uuid = Uuid::from_u128(101);
/// Another work of the show, known by TMDB's id alone while the first is
/// by TheTVDB's, with the same seasons and episodes, none here.
const TOO: Uuid = Uuid::from_u128(1000);

fn season_too(season: u32) -> Uuid {
    Uuid::from_u128(1000 + u128::from(season) + 1)
}

fn episode_too(season: u32, number: u32) -> Uuid {
    Uuid::from_u128(1100 + 10 * u128::from(season) + u128::from(number))
}

/// The day `days` from now, as works are dated.
fn day(setup: &Setup, days: i64) -> String {
    context::Context::system().zone().date_at(setup.now + days * DAY).to_string()
}

/// [`shows`], with [`TOO`] beside the show.
async fn two_shows() -> Setup {
    let setup = shows().await;
    let aired = day(&setup, -400);
    sql(&setup, "DELETE FROM work_ids WHERE work_id = ?1 AND provider = 'tmdb'", &[SHOW]).await;
    let mut tx = setup.db.write().await.unwrap();
    crate::work(&mut tx, TOO, "show", None, TOO, None, None).await;
    crate::ids(&mut tx, TOO, "show", &[("tmdb", "1396")]).await;
    crate::in_library(&mut tx, TV, TOO, None, TOO, "show").await;
    for season in 1..=2 {
        let id = season_too(season);
        crate::work(&mut tx, id, "season", Some(TOO), TOO, Some(i64::from(season)), None).await;
        for number in 1..=2 {
            let numbered = Some(i64::from(number));
            crate::work(&mut tx, episode_too(season, number), "episode", Some(id), TOO, numbered, Some(&aired)).await;
        }
    }
    tx.commit().await.unwrap();
    setup
}

/// Specials for both works of the show, one episode out.
async fn specials(setup: &Setup) {
    let aired = day(setup, -300);
    let mut tx = setup.db.write().await.unwrap();
    for (show, season, special) in
        [(SHOW, season_of(0), episode(0, 1)), (TOO, Uuid::from_u128(1001), episode_too(0, 1))]
    {
        crate::work(&mut tx, season, "season", Some(show), show, Some(0), None).await;
        crate::work(&mut tx, special, "episode", Some(season), show, Some(1), Some(&aired)).await;
    }
    tx.commit().await.unwrap();
}

/// Removes `asker`'s request, as the profile does.
async fn removes(setup: &Setup, profile: Uuid, request: Uuid) {
    setup.automation.remove_request(profile, false, request).await.unwrap();
}

/// What the catalog's Sonarr knows, with specials.
fn series_with_specials(now: i64) -> FakeSeries {
    let mut series = crate::series(now);
    series.seasons.push((0, vec![Some(now - 300 * DAY)]));
    series
}

/// A second Sonarr, which the library's requests go to from now on.
pub(crate) async fn next_sonarr(setup: &Setup) -> (FakeServarr, Uuid) {
    let fake = FakeServarr::sonarr(crate::KEY, setup.now, vec![series_with_specials(setup.now)]).await;
    let second = crate::second_service(setup, fake, "sonarr").await;
    goes_to(setup, TV, second.1).await;
    second
}

async fn goes_to(setup: &Setup, library: Uuid, connection: Uuid) {
    let target = ImportTarget { connection, root_folder: None };
    assert!(setup.catalog.set_import_target(library, Some(&target)).await.unwrap());
}

/// The catalog merges `from` into the work that has `id`, as a match does.
async fn merge(setup: &Setup, from: Uuid, id: (&str, &str), into: Uuid) {
    let revision = setup.catalog.work_revision(from).await.unwrap().unwrap();
    let found = Metadata { ids: vec![(id.0.into(), id.1.into())], title: "A title".into(), ..Metadata::default() };
    let written = setup.catalog.write_metadata(from, revision, id.0, &found, true).await.unwrap();
    assert_eq!(written, Written::Merged { into });
}

async fn merge_shows(setup: &Setup) {
    merge(setup, TOO, ("tvdb", "81189"), SHOW).await;
}

pub(crate) fn coming(work: Uuid) -> Ask {
    Ask { episodes: Some(EpisodesAsked::Coming), ..ask(work) }
}

pub(crate) fn seasons(work: Uuid, seasons: &[u32]) -> Ask {
    Ask { seasons: Some(seasons.to_vec()), ..ask(work) }
}

/// The works wanted through `connection`, in order.
async fn wanted_on(setup: &Setup, connection: Uuid) -> Vec<Uuid> {
    let mut works: Vec<_> = wants_on(setup, connection).await.into_iter().map(|w| w.work).collect();
    works.sort();
    works
}

async fn wants_on(setup: &Setup, connection: Uuid) -> Vec<WantOn> {
    setup.catalog.wants_on(connection).await.unwrap()
}

/// The works a request wants, in order.
async fn wanted_by(setup: &Setup, request: Uuid) -> Vec<Uuid> {
    let mut works = setup.catalog.request_wanted_works(request).await.unwrap();
    works.sort();
    works
}

/// The one request SAM has now.
async fn sams(setup: &Setup) -> catalog::RequestRow {
    let mut requests = setup.automation.requests(Some(SAM)).await.unwrap();
    assert_eq!(requests.len(), 1, "one request: {requests:?}");
    requests.remove(0)
}

/// The seasons a Sonarr monitors of its one series.
pub(crate) fn monitored(fake: &FakeServarr) -> Vec<i64> {
    let series = fake.series();
    assert_eq!(series.len(), 1);
    let mut numbers: Vec<_> = series[0]["seasons"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["monitored"] == true)
        .map(|s| s["seasonNumber"].as_i64().unwrap())
        .collect();
    numbers.sort_unstable();
    numbers
}

/// How many times each kind of search was asked for.
fn searches(fake: &FakeServarr, name: &str) -> usize {
    fake.commands().iter().filter(|c| c["name"] == name).count()
}

async fn unsent(setup: &Setup) -> Vec<(i64, Option<i64>)> {
    sqlx::query_as("SELECT tries, retry_at FROM requests_to_send ORDER BY id").fetch_all(setup.db.read()).await.unwrap()
}

#[tokio::test]
async fn a_request_follows_its_work_merged_into_another_and_stays_in_its_library() {
    let setup = movies().await;
    let made = setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    let mut tx = setup.db.write().await.unwrap();
    crate::work(&mut tx, HEAT_TOO, "movie", None, HEAT_TOO, None, None).await;
    crate::ids(&mut tx, HEAT_TOO, "movie", &[("imdb", "tt9")]).await;
    tx.commit().await.unwrap();
    merge(&setup, HEAT, ("imdb", "tt9"), HEAT_TOO).await;

    let request = setup.catalog.request(made.request).await.unwrap().unwrap();
    assert_eq!(request.work, HEAT_TOO);
    assert_eq!(setup.catalog.libraries_of_work(HEAT_TOO).await.unwrap(), vec![FILMS], "placed again");
    assert_eq!(setup.want_of(HEAT_TOO).await.by, vec![SAM]);
}

#[tokio::test]
async fn a_request_merged_into_one_through_another_connection_is_released_through_its_own() {
    let setup = movies().await;
    // Sam's request goes to the first Radarr; then the library sends to a
    // second, and Sam asks there for another work of the same film (which
    // TMDB's id now names, until the catalog merges them).
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    let mut tx = setup.db.write().await.unwrap();
    crate::work(&mut tx, HEAT_TOO, "movie", None, HEAT_TOO, None, None).await;
    crate::in_library(&mut tx, FILMS, HEAT_TOO, None, HEAT_TOO, "movie").await;
    tx.commit().await.unwrap();
    sql(&setup, "UPDATE work_ids SET work_id = ?1 WHERE work_id = ?2 AND provider = 'tmdb'", &[HEAT_TOO, HEAT]).await;
    let second = crate::second_radarr(&setup).await;
    goes_to(&setup, FILMS, second.1).await;
    let kept = setup.automation.request(&asker(SAM), &ask(HEAT_TOO)).await.unwrap();
    assert_eq!((setup.fake.movies().len(), second.0.movies().len()), (1, 1));

    merge(&setup, HEAT, ("tmdb", "949"), HEAT_TOO).await;
    assert_eq!(sams(&setup).await.id, kept.request, "one request, the second's");
    assert_eq!(setup.want_of(HEAT_TOO).await.by, vec![SAM], "one want");
    assert!(wants_on(&setup, setup.connection).await.is_empty(), "the first's went with the request folded away");

    assert_eq!(setup.catalog.released_connections().await.unwrap(), [setup.connection]);
    setup.automation.read(setup.connection, false).await.unwrap();
    assert!(setup.fake.movies().is_empty(), "added by the request folded away, with no file: taken out");
    assert_eq!(second.0.movies().len(), 1, "the second keeps it");
    assert!(setup.catalog.released_connections().await.unwrap().is_empty());
    assert_ne!(setup.want_of(HEAT_TOO).await.state, "failed", "nor failed by the first's read");
}

#[tokio::test]
async fn a_merged_show_asks_the_other_sonarr_for_the_extra_season() {
    let mut setup = two_shows().await;
    setup.automation.request(&asker(SAM), &seasons(TOO, &[2])).await.unwrap();
    let (second, connection) = next_sonarr(&setup).await;
    let kept = setup.automation.request(&asker(SAM), &seasons(SHOW, &[1])).await.unwrap();
    let old = wants_on(&setup, setup.connection).await.remove(0);
    sql(&setup, "UPDATE wants SET since = 0", &[]).await;

    merge_shows(&setup).await;
    let moved = wants_on(&setup, connection).await.into_iter().find(|w| w.id == old.id).unwrap();
    assert!(moved.since >= setup.now, "nothing that happened there before is about it");
    let request = sams(&setup).await;
    assert_eq!((request.id, request.asked.seasons), (kept.request, [1, 2].into()));
    assert_eq!(wanted_on(&setup, connection).await, [episode(1, 2), episode(2, 1), episode(2, 2)]);
    let late = catalog::WantProgress { state: "failed", note: Some("removed".into()), progress: None, done_at: None };
    assert!(!setup.catalog.set_want_progress(setup.connection, old.id, old.since, &late).await.unwrap());
    setup.automation.read(setup.connection, false).await.unwrap();
    assert!(setup.fake.series().is_empty(), "taken out of the first");

    second.set_down(true);
    assert!(setup.automation.read(connection, false).await.is_err());
    second.set_down(false);
    // What's still to send goes with the request into the next it meets,
    // on the same Sonarr.
    let third = Uuid::from_u128(2000);
    let mut tx = setup.db.write().await.unwrap();
    crate::work(&mut tx, third, "show", None, third, None, None).await;
    crate::ids(&mut tx, third, "show", &[("imdb", "tt9")]).await;
    tx.commit().await.unwrap();
    sql(
        &setup,
        "INSERT INTO requests (id, profile_id, work_id, library_id, connection_id, episodes, seasons, made, seq, title_id)
         SELECT ?1, profile_id, ?2, library_id, connection_id, 'seasons', '[1]', made, seq, title_id
         FROM requests WHERE id = ?3",
        &[Uuid::from_u128(2001), third, kept.request],
    )
    .await;
    merge(&setup, SHOW, ("imdb", "tt9"), third).await;
    sql(&setup, "INSERT INTO work_ids (provider, kind, value, work_id) VALUES ('tvdb', 'show', '81189', ?1)", &[third])
        .await;
    assert_eq!(sams(&setup).await.id, Uuid::from_u128(2001));
    setup.restarted();
    for _ in 0..2 {
        setup.automation.read(connection, false).await.unwrap();
    }
    assert_eq!(monitored(&second), [1, 2]);
    assert_eq!(searches(&second, "SeasonSearch"), 1, "sent once");
}

#[tokio::test]
async fn an_episode_shared_with_a_request_that_stays_on_the_first_sonarr_stays_there() {
    let setup = two_shows().await;
    setup.automation.request(&asker(SAM), &seasons(TOO, &[2])).await.unwrap();
    let alexs = setup.automation.request(&asker(ALEX), &seasons(TOO, &[2])).await.unwrap();
    let (second, connection) = next_sonarr(&setup).await;
    let kept = setup.automation.request(&asker(SAM), &seasons(SHOW, &[1])).await.unwrap();

    merge_shows(&setup).await;
    let both = [episode(2, 1), episode(2, 2)];
    assert_eq!(wanted_on(&setup, setup.connection).await, both, "Alex's are still the first's to get");
    assert_eq!(wanted_by(&setup, alexs.request).await, both);
    assert_eq!(wanted_by(&setup, kept.request).await, [episode(1, 2), episode(2, 1), episode(2, 2)], "and Sam's too");
    for connection in [setup.connection, connection] {
        setup.automation.read(connection, false).await.unwrap();
    }
    assert_eq!(monitored(&setup.fake), [2], "not released: Alex asks for it");
    assert_eq!(monitored(&second), [1, 2]);
    assert!(setup.wants().await.iter().all(|w| w.state != "failed"));
}

#[tokio::test]
async fn coming_episodes_out_since_are_asked_of_the_other_sonarr_by_number() {
    let setup = two_shows().await;
    // The last episode was still to come when Sam asked.
    sql(&setup, "UPDATE works SET date = '2999-01-01' WHERE id = ?1", &[episode_too(2, 2)]).await;
    setup.automation.request(&asker(SAM), &coming(TOO)).await.unwrap();
    sql(&setup, "UPDATE works SET date = '2020-01-01' WHERE id = ?1", &[episode_too(2, 2)]).await;
    let (second, connection) = next_sonarr(&setup).await;
    setup.automation.request(&asker(SAM), &coming(SHOW)).await.unwrap();
    assert!(wanted_on(&setup, connection).await.is_empty());

    merge_shows(&setup).await;
    assert_eq!(wanted_on(&setup, connection).await, [episode(2, 2)]);
    setup.automation.read(connection, false).await.unwrap();
    assert_eq!(searches(&second, "EpisodeSearch"), 1, "looked for: {:?}", second.commands());
    assert_eq!(searches(&second, "SeriesSearch"), 0, "and nothing else");
    assert!(unsent(&setup).await.is_empty());
}

#[tokio::test]
async fn the_request_whose_sonarr_is_left_is_the_one_kept() {
    let setup = two_shows().await;
    // Sam's request of the work that stays went to a Sonarr since removed.
    setup.automation.request(&asker(SAM), &seasons(SHOW, &[1])).await.unwrap();
    let (second, connection) = next_sonarr(&setup).await;
    let kept = setup.automation.request(&asker(SAM), &seasons(TOO, &[2])).await.unwrap();
    setup.connections.close(setup.connection).await;
    assert!(setup.connections.store().delete(setup.connection).await.unwrap());

    merge_shows(&setup).await;
    let request = sams(&setup).await;
    assert_eq!((request.id, request.work, request.connection), (kept.request, SHOW, connection));
    assert_eq!(request.asked.seasons, [1, 2].into());
    assert_eq!(wanted_on(&setup, connection).await, [episode(1, 2), episode(2, 1), episode(2, 2)]);
    setup.automation.read(connection, false).await.unwrap();
    assert_eq!(monitored(&second), [1, 2], "asked for what the removed one was getting");
}

#[tokio::test]
async fn a_show_put_back_in_sonarr_meanwhile_still_gets_the_extra_season() {
    let setup = two_shows().await;
    setup.automation.request(&asker(SAM), &seasons(TOO, &[2])).await.unwrap();
    let (second, connection) = next_sonarr(&setup).await;
    let kept = setup.automation.request(&asker(SAM), &seasons(SHOW, &[1])).await.unwrap();
    merge_shows(&setup).await;
    // Taken out of it and added again by hand: another id there.
    let fulfiller = automation_api::fulfiller_of(setup.connections.get(connection).unwrap().as_ref()).unwrap();
    let before = second.series()[0]["id"].as_i64().unwrap();
    fulfiller.remove(before).await.unwrap();
    let add = automation_api::Add {
        ids: automation_api::TitleIds { tvdb: Some(81189), ..automation_api::TitleIds::default() },
        part: automation_api::Part::Seasons(vec![1]),
        search: false,
        root_folder: None,
    };
    let again = fulfiller.add(&add).await.unwrap().id;
    assert_ne!(again, before);

    setup.automation.read(connection, false).await.unwrap();
    assert_eq!(monitored(&second), [1, 2]);
    let title: Option<i64> = sqlx::query_scalar("SELECT title_id FROM requests WHERE id = ?1")
        .bind(kept.request)
        .fetch_one(setup.db.read())
        .await
        .unwrap();
    assert_eq!(title, Some(again), "the request's from now on");
    // Removed, it gives the show back as it was put there.
    setup.automation.remove_request(SAM, false, kept.request).await.unwrap();
    assert_eq!(monitored(&second), [1]);
}

#[tokio::test]
async fn a_show_taken_out_of_sonarr_isnt_put_back_by_a_merge() {
    let setup = two_shows().await;
    setup.automation.request(&asker(SAM), &seasons(TOO, &[2])).await.unwrap();
    let (second, connection) = next_sonarr(&setup).await;
    setup.automation.request(&asker(SAM), &seasons(SHOW, &[1])).await.unwrap();
    merge_shows(&setup).await;
    let fulfiller = automation_api::fulfiller_of(setup.connections.get(connection).unwrap().as_ref()).unwrap();
    fulfiller.remove(second.series()[0]["id"].as_i64().unwrap()).await.unwrap();
    setup.automation.read(connection, false).await.unwrap();
    assert!(second.series().is_empty());
    assert!(unsent(&setup).await.is_empty(), "nothing to send it to");
}

#[tokio::test]
async fn specials_are_kept_beside_the_whole_show() {
    let setup = two_shows().await;
    specials(&setup).await;
    let fake = FakeServarr::sonarr(crate::KEY, setup.now, vec![series_with_specials(setup.now)]).await;
    let (first, connection) = crate::second_service(&setup, fake, "sonarr").await;
    goes_to(&setup, TV, connection).await;
    setup.automation.request(&asker(SAM), &seasons(TOO, &[0])).await.unwrap();
    let (second, connection) = next_sonarr(&setup).await;
    setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap();
    assert_eq!((monitored(&first), monitored(&second)), (vec![0], vec![1, 2]));

    merge_shows(&setup).await;
    let asked = sams(&setup).await.asked;
    assert!(asked.all && asked.asks_season(0));
    setup.automation.read(connection, false).await.unwrap();
    assert_eq!(monitored(&second), [0, 1, 2]);
    assert!(wanted_on(&setup, connection).await.contains(&episode(0, 1)));
}

#[tokio::test]
async fn specials_can_be_asked_for_after_the_whole_show() {
    let setup = shows().await;
    let aired = day(&setup, -300);
    let mut tx = setup.db.write().await.unwrap();
    crate::work(&mut tx, season_of(0), "season", Some(SHOW), SHOW, Some(0), None).await;
    crate::work(&mut tx, episode(0, 1), "episode", Some(season_of(0)), SHOW, Some(1), Some(&aired)).await;
    tx.commit().await.unwrap();
    let (sonarr, _) = next_sonarr(&setup).await;
    let whole = setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap();
    let widened = setup.automation.request(&asker(SAM), &ask(season_of(0))).await.unwrap();
    assert_eq!(widened.request, whole.request);
    assert_eq!(monitored(&sonarr), [0, 1, 2]);
    assert!(wanted_by(&setup, whole.request).await.contains(&episode(0, 1)));
    assert!(matches!(
        setup.automation.request(&asker(SAM), &ask(season_of(0))).await,
        Err(automation::RequestError::AlreadyHere)
    ));
}

#[tokio::test]
async fn an_episode_both_requests_asked_for_is_wanted_once() {
    for apart in [false, true] {
        let setup = two_shows().await;
        setup.automation.request(&asker(SAM), &seasons(TOO, &[1, 2])).await.unwrap();
        let connection = if apart { next_sonarr(&setup).await.1 } else { setup.connection };
        let kept = setup.automation.request(&asker(SAM), &seasons(SHOW, &[2])).await.unwrap();
        let own: Vec<Uuid> =
            wants_on(&setup, connection).await.into_iter().filter(|w| w.root == SHOW).map(|w| w.id).collect();

        merge_shows(&setup).await;
        let wanted = [episode(1, 1), episode(1, 2), episode(2, 1), episode(2, 2)];
        assert_eq!(wanted_by(&setup, kept.request).await, wanted, "apart: {apart}");
        assert_eq!(wanted_on(&setup, connection).await, wanted, "apart: {apart}");
        assert_eq!(setup.wants().await.len(), 4);
        let left: Vec<Uuid> = wants_on(&setup, connection).await.into_iter().map(|w| w.id).collect();
        assert!(own.iter().all(|id| left.contains(id)), "its own stay");
    }
}

#[tokio::test]
async fn what_sonarr_refuses_is_let_go_and_what_it_answers_unreadably_tried_less_often() {
    let setup = two_shows().await;
    setup.automation.request(&asker(SAM), &seasons(TOO, &[2])).await.unwrap();
    let (second, connection) = next_sonarr(&setup).await;
    let kept = setup.automation.request(&asker(SAM), &seasons(SHOW, &[1])).await.unwrap();
    merge_shows(&setup).await;

    second.set_garbled(true);
    let _ = setup.automation.read(connection, false).await;
    second.set_garbled(false);
    let waiting = unsent(&setup).await;
    assert_eq!((waiting.len(), waiting[0].0), (1, 1));
    assert!(waiting[0].1.is_some_and(|at| at >= setup.now + catalog::RELEASE_RETRY_FIRST_MS), "{waiting:?}");
    setup.automation.read(connection, false).await.unwrap();
    assert_eq!(monitored(&second), [1], "not at the next read");

    // Tried again, it's refused; the next is sent all the same.
    sql(&setup, "UPDATE requests_to_send SET retry_at = 0", &[]).await;
    sql(
        &setup,
        "INSERT INTO requests_to_send (request_id, episodes, seasons) VALUES (?1, 'coming', '[]')",
        &[kept.request],
    )
    .await;
    second.refuse_changes(1, 400);
    setup.automation.read(connection, false).await.unwrap();
    assert!(unsent(&setup).await.is_empty(), "let go, and sent");
    assert_eq!(monitored(&second), [1]);
    assert_eq!(second.series()[0]["monitorNewItems"], "all", "the one after it");
    for (work, failed) in [(episode(1, 2), false), (episode(2, 1), true), (episode(2, 2), true)] {
        assert_eq!(setup.want_of(work).await.state == "failed", failed, "{work}");
    }
    // Failed, the season can be asked for again.
    setup.automation.request(&asker(SAM), &seasons(SHOW, &[2])).await.unwrap();
    assert_eq!(monitored(&second), [1, 2]);

    // The last try of one answered unreadably lets it go too.
    sql(
        &setup,
        "INSERT INTO requests_to_send (request_id, episodes, seasons, tries) VALUES (?1, 'seasons', '[2]', 9)",
        &[kept.request],
    )
    .await;
    second.set_garbled(true);
    let _ = setup.automation.read(connection, false).await;
    assert!(unsent(&setup).await.is_empty());
}

#[tokio::test]
async fn a_request_with_no_wants_moves_with_its_work() {
    let setup = two_shows().await;
    // Everything is out: nothing wanted until something new comes.
    let made = setup.automation.request(&asker(SAM), &coming(TOO)).await.unwrap();
    assert!(wanted_by(&setup, made.request).await.is_empty());
    sql(&setup, "DELETE FROM library_works WHERE work_id = ?1", &[SHOW]).await;
    merge_shows(&setup).await;
    assert_eq!(sams(&setup).await.work, SHOW);
    assert_eq!(setup.catalog.libraries_of_work(SHOW).await.unwrap(), vec![TV]);
}

#[tokio::test]
async fn a_request_whose_work_is_removed_is_released() {
    let setup = movies().await;
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    sql(&setup, "DELETE FROM works WHERE id = ?1", &[HEAT]).await;
    assert!(setup.automation.requests(None).await.unwrap().is_empty());
    setup.automation.read(setup.connection, false).await.unwrap();
    assert!(setup.fake.movies().is_empty(), "taken back, as removing the request would");
}

#[tokio::test]
async fn a_refusal_fails_only_the_wants_the_merge_brought() {
    let setup = two_shows().await;
    setup.automation.request(&asker(SAM), &ask(TOO)).await.unwrap();
    let (second, connection) = next_sonarr(&setup).await;
    setup.automation.request(&asker(SAM), &seasons(SHOW, &[1])).await.unwrap();
    let alexs = setup.automation.request(&asker(ALEX), &seasons(SHOW, &[2])).await.unwrap();
    let own: Vec<Uuid> = wants_on(&setup, connection).await.into_iter().map(|w| w.id).collect();

    merge_shows(&setup).await;
    second.refuse_changes(1, 400);
    setup.automation.read(connection, false).await.unwrap();
    for want in setup.wants().await {
        assert_eq!(want.state == "failed", !own.contains(&want.id), "{want:?}");
    }
    assert_eq!(wanted_by(&setup, alexs.request).await, [episode(2, 1), episode(2, 2)]);
}

#[tokio::test]
async fn a_show_sonarr_fails_at_doesnt_hold_up_the_next() {
    let setup = two_shows().await;
    setup.automation.request(&asker(SAM), &seasons(TOO, &[2])).await.unwrap();
    let (second, connection) = next_sonarr(&setup).await;
    let kept = setup.automation.request(&asker(SAM), &seasons(SHOW, &[1])).await.unwrap();
    merge_shows(&setup).await;
    sql(
        &setup,
        "INSERT INTO requests_to_send (request_id, episodes, seasons) VALUES (?1, 'coming', '[]')",
        &[kept.request],
    )
    .await;
    second.refuse_changes(1, 500);
    setup.automation.read(connection, false).await.unwrap();
    let waiting = unsent(&setup).await;
    assert_eq!((waiting.len(), waiting[0].0), (1, 1), "the first, to try again");
    assert_eq!(second.series()[0]["monitorNewItems"], "all", "the one after it");
}

#[tokio::test]
async fn a_failed_want_gives_way_to_one_on_its_way() {
    let setup = movies().await;
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    let mut tx = setup.db.write().await.unwrap();
    crate::work(&mut tx, HEAT_TOO, "movie", None, HEAT_TOO, None, None).await;
    crate::in_library(&mut tx, FILMS, HEAT_TOO, None, HEAT_TOO, "movie").await;
    tx.commit().await.unwrap();
    sql(&setup, "UPDATE work_ids SET work_id = ?1 WHERE work_id = ?2 AND provider = 'tmdb'", &[HEAT_TOO, HEAT]).await;
    let (second, connection) = crate::second_radarr(&setup).await;
    goes_to(&setup, FILMS, connection).await;
    setup.automation.request(&asker(SAM), &ask(HEAT_TOO)).await.unwrap();
    sql(&setup, "UPDATE wants SET state = 'failed', ended = 0 WHERE work_id = ?1", &[HEAT_TOO]).await;
    let looked = searches(&second, "MoviesSearch");

    merge(&setup, HEAT, ("tmdb", "949"), HEAT_TOO).await;
    let want = setup.want_of(HEAT_TOO).await;
    assert_eq!((want.state.as_str(), want.by), ("wanted", vec![SAM]));
    assert_eq!(wanted_on(&setup, connection).await, [HEAT_TOO]);
    setup.automation.read(connection, false).await.unwrap();
    assert_eq!(searches(&second, "MoviesSearch"), looked + 1, "looked for there again");
}

#[tokio::test]
async fn a_shared_episode_out_since_is_asked_for_whoever_removes_their_request() {
    let setup = two_shows().await;
    sql(&setup, "UPDATE works SET date = '2999-01-01' WHERE id = ?1", &[episode_too(2, 2)]).await;
    for profile in [SAM, ALEX] {
        setup.automation.request(&asker(profile), &coming(TOO)).await.unwrap();
    }
    sql(&setup, "UPDATE works SET date = '2020-01-01' WHERE id = ?1", &[episode_too(2, 2)]).await;
    let (second, connection) = next_sonarr(&setup).await;
    let mut kept = Vec::new();
    for profile in [SAM, ALEX] {
        kept.push((profile, setup.automation.request(&asker(profile), &coming(SHOW)).await.unwrap().request));
    }
    merge_shows(&setup).await;
    assert_eq!(wanted_on(&setup, connection).await, [episode(2, 2)], "one want, theirs both");
    let (profile, request) = kept[0];
    removes(&setup, profile, request).await;
    setup.automation.read(connection, false).await.unwrap();
    assert_eq!(searches(&second, "EpisodeSearch"), 1);
}

#[tokio::test]
async fn a_shared_want_goes_to_the_connection_of_whoever_is_left() {
    let setup = two_shows().await;
    setup.automation.request(&asker(SAM), &seasons(TOO, &[2])).await.unwrap();
    let alexs = setup.automation.request(&asker(ALEX), &seasons(TOO, &[2])).await.unwrap();
    let (_second, connection) = next_sonarr(&setup).await;
    setup.automation.request(&asker(SAM), &seasons(SHOW, &[1])).await.unwrap();
    merge_shows(&setup).await;
    setup.automation.read(setup.connection, false).await.unwrap();
    removes(&setup, ALEX, alexs.request).await;
    assert!(setup.fake.series().is_empty(), "no one asks the first now");
    assert_eq!(wanted_on(&setup, connection).await, [episode(1, 2), episode(2, 1), episode(2, 2)]);
    setup.automation.read(setup.connection, false).await.unwrap();
    assert!(setup.wants().await.iter().all(|w| w.state != "failed" && w.by == [SAM]));
}

#[tokio::test]
async fn requests_of_two_titles_in_one_sonarr_become_one_of_the_title_kept() {
    let setup = two_shows().await;
    // The other work was matched wrongly: its id is another series' there.
    let right = FakeSeries { tmdb: 1397, ..crate::series(setup.now) };
    let wrong = FakeSeries { tvdb: 999, title: "Another Show", ..crate::series(setup.now) };
    let fake = FakeServarr::sonarr(crate::KEY, setup.now, vec![right, wrong]).await;
    let (sonarr, connection) = crate::second_service(&setup, fake, "sonarr").await;
    goes_to(&setup, TV, connection).await;
    setup.automation.request(&asker(SAM), &seasons(TOO, &[2])).await.unwrap();
    setup.automation.request(&asker(SAM), &seasons(SHOW, &[1])).await.unwrap();
    assert_eq!(sonarr.series().len(), 2);
    sql(&setup, "UPDATE wants SET state = 'downloading' WHERE work_id = ?1", &[episode_too(2, 1)]).await;

    merge_shows(&setup).await;
    assert_eq!(setup.want_of(episode(2, 1)).await.state, "wanted", "the wrong one was downloading");
    setup.automation.read(connection, false).await.unwrap();
    assert_eq!(monitored(&sonarr), [1, 2], "the wrong one taken out, and all asked of the right one");
    assert_eq!(sonarr.series()[0]["tvdbId"], 81189);
}

#[tokio::test]
async fn a_request_merged_counts_from_the_first_made() {
    let setup = two_shows().await;
    let first = setup.automation.request(&asker(SAM), &seasons(TOO, &[2])).await.unwrap();
    setup.automation.request(&asker(SAM), &seasons(SHOW, &[1])).await.unwrap();
    sql(&setup, "UPDATE requests SET made = 5 WHERE id = ?1", &[first.request]).await;
    merge_shows(&setup).await;
    assert_eq!(sams(&setup).await.made, 5);
}

#[tokio::test]
async fn what_failed_is_got_again_by_asking_for_the_same_again() {
    // The whole show and its specials: asking for the whole show.
    let setup = shows().await;
    let aired = day(&setup, -300);
    let mut tx = setup.db.write().await.unwrap();
    crate::work(&mut tx, season_of(0), "season", Some(SHOW), SHOW, Some(0), None).await;
    crate::work(&mut tx, episode(0, 1), "episode", Some(season_of(0)), SHOW, Some(1), Some(&aired)).await;
    tx.commit().await.unwrap();
    let (sonarr, _) = next_sonarr(&setup).await;
    setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap();
    setup.automation.request(&asker(SAM), &ask(season_of(0))).await.unwrap();
    sql(&setup, "UPDATE wants SET state = 'failed', ended = 0 WHERE work_id = ?1", &[episode(0, 1)]).await;
    setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap();
    assert_eq!(setup.want_of(episode(0, 1)).await.state, "wanted");
    assert_eq!(searches(&sonarr, "EpisodeSearch"), 1);

    // Coming episodes, one out by now: asking for what's to come.
    let setup = shows().await;
    sql(&setup, "UPDATE works SET date = '2999-01-01' WHERE id = ?1", &[episode(2, 2)]).await;
    setup.automation.request(&asker(SAM), &coming(SHOW)).await.unwrap();
    sql(&setup, "UPDATE works SET date = '2020-01-01' WHERE id = ?1", &[episode(2, 2)]).await;
    setup.automation.request(&asker(SAM), &seasons(SHOW, &[1])).await.unwrap();
    sql(&setup, "UPDATE wants SET state = 'failed', ended = 0", &[]).await;
    sql(&setup, "UPDATE works SET status = 'ended' WHERE id = ?1", &[SHOW]).await;
    setup.automation.request(&asker(SAM), &coming(SHOW)).await.unwrap();
    for work in [episode(1, 2), episode(2, 2)] {
        assert_eq!(setup.want_of(work).await.state, "wanted", "a season asked for besides too");
    }
    assert_eq!(searches(&setup.fake, "EpisodeSearch"), 1);
}

#[tokio::test]
async fn an_episode_left_to_another_sonarr_is_asked_for_here_once_it_comes() {
    let setup = two_shows().await;
    sql(&setup, "UPDATE works SET date = '2999-01-01' WHERE id = ?1", &[episode_too(2, 2)]).await;
    setup.automation.request(&asker(SAM), &coming(TOO)).await.unwrap();
    let alexs = setup.automation.request(&asker(ALEX), &coming(TOO)).await.unwrap();
    sql(&setup, "UPDATE works SET date = '2020-01-01' WHERE id = ?1", &[episode_too(2, 2)]).await;
    let (second, connection) = next_sonarr(&setup).await;
    setup.automation.request(&asker(SAM), &coming(SHOW)).await.unwrap();
    merge_shows(&setup).await;
    for _ in 0..2 {
        setup.automation.read(connection, false).await.unwrap();
    }
    assert_eq!(wanted_on(&setup, setup.connection).await, [episode(2, 2)], "the first's while Alex asks there");
    assert_eq!(searches(&second, "EpisodeSearch"), 0);

    removes(&setup, ALEX, alexs.request).await;
    for _ in 0..2 {
        setup.automation.read(connection, false).await.unwrap();
    }
    assert_eq!(searches(&second, "EpisodeSearch"), 1);
    assert!(unsent(&setup).await.is_empty());
}

#[tokio::test]
async fn a_film_left_to_another_radarr_isnt_looked_for_twice() {
    let setup = movies().await;
    for profile in [SAM, ALEX] {
        setup.automation.request(&asker(profile), &ask(HEAT)).await.unwrap();
    }
    let mut tx = setup.db.write().await.unwrap();
    crate::work(&mut tx, HEAT_TOO, "movie", None, HEAT_TOO, None, None).await;
    crate::in_library(&mut tx, FILMS, HEAT_TOO, None, HEAT_TOO, "movie").await;
    tx.commit().await.unwrap();
    sql(&setup, "UPDATE work_ids SET work_id = ?1 WHERE work_id = ?2 AND provider = 'tmdb'", &[HEAT_TOO, HEAT]).await;
    let (second, connection) = crate::second_radarr(&setup).await;
    goes_to(&setup, FILMS, connection).await;
    setup.automation.request(&asker(SAM), &ask(HEAT_TOO)).await.unwrap();
    sql(&setup, "UPDATE wants SET state = 'failed', ended = 0 WHERE work_id = ?1", &[HEAT_TOO]).await;
    let looked = searches(&second, "MoviesSearch");
    merge(&setup, HEAT, ("tmdb", "949"), HEAT_TOO).await;
    setup.automation.read(connection, false).await.unwrap();
    assert_eq!(wanted_on(&setup, setup.connection).await, [HEAT_TOO], "for both, from the first");
    assert_eq!(searches(&second, "MoviesSearch"), looked);
}

#[tokio::test]
async fn wants_follow_the_request_kept_though_neither_connection_is_left() {
    let setup = two_shows().await;
    setup.automation.request(&asker(SAM), &seasons(TOO, &[2])).await.unwrap();
    let (_second, connection) = next_sonarr(&setup).await;
    setup.automation.request(&asker(SAM), &seasons(SHOW, &[1])).await.unwrap();
    for gone in [setup.connection, connection] {
        setup.connections.close(gone).await;
        assert!(setup.connections.store().delete(gone).await.unwrap());
    }
    merge_shows(&setup).await;
    // Asked again, all of them go where the request goes now.
    let (third, connection) = next_sonarr(&setup).await;
    setup.automation.request(&asker(SAM), &ask(SHOW)).await.unwrap();
    assert_eq!(wanted_on(&setup, connection).await, [episode(1, 2), episode(2, 1), episode(2, 2)]);
    assert_eq!(monitored(&third), [1, 2]);
}

/// What Sam's request wants, as an administrator sees it.
async fn sams_wants(setup: &Setup) -> Vec<(Uuid, String)> {
    crate::states(setup, sams(setup).await.id, &catalog::Access::everything()).await
}

#[tokio::test]
async fn an_episode_that_arrived_for_one_request_and_not_the_other_counts_once() {
    for (here, arrived_for_kept) in [(true, true), (true, false), (false, true), (false, false)] {
        let setup = two_shows().await;
        setup.automation.request(&asker(SAM), &seasons(TOO, &[2])).await.unwrap();
        setup.automation.request(&asker(SAM), &seasons(SHOW, &[2])).await.unwrap();
        let of = |number| if arrived_for_kept { episode(2, number) } else { episode_too(2, number) };
        for number in 1..=2 {
            arrives(&setup, of(number), -5).await;
        }
        if !here {
            // One's file is deleted.
            crate::leaves(&setup, of(1)).await;
        }
        merge_shows(&setup).await;
        let first = if here { "met" } else { "wanted" };
        let counted = [(episode(2, 1), first.to_owned()), (episode(2, 2), "met".to_owned())];
        assert_eq!(sams_wants(&setup).await, counted, "here: {here}, for the kept one: {arrived_for_kept}");
        let kept = setup.wants().await.into_iter().find(|w| w.work == episode(2, 2) && w.by == [SAM]).unwrap();
        assert_eq!(kept.ended, Some(setup.now - 5 * DAY), "when it came, not when they merged");
        let open = wanted_on(&setup, setup.connection).await;
        assert_eq!(open, if here { vec![] } else { vec![episode(2, 1)] }, "asked of Sonarr once, if at all");
    }
}

#[tokio::test]
async fn a_film_that_arrived_for_one_request_and_not_the_other_counts_once() {
    let setup = movies().await;
    setup.automation.request(&asker(SAM), &ask(HEAT)).await.unwrap();
    let mut tx = setup.db.write().await.unwrap();
    crate::work(&mut tx, HEAT_TOO, "movie", None, HEAT_TOO, None, None).await;
    crate::in_library(&mut tx, FILMS, HEAT_TOO, None, HEAT_TOO, "movie").await;
    tx.commit().await.unwrap();
    sql(&setup, "UPDATE work_ids SET work_id = ?1 WHERE work_id = ?2 AND provider = 'tmdb'", &[HEAT_TOO, HEAT]).await;
    setup.automation.request(&asker(SAM), &ask(HEAT_TOO)).await.unwrap();
    arrives(&setup, HEAT, -5).await;
    merge(&setup, HEAT, ("tmdb", "949"), HEAT_TOO).await;
    assert_eq!(sams_wants(&setup).await, [(HEAT_TOO, "met".to_owned())]);
    let ended: Vec<_> = setup.wants().await.into_iter().filter(|w| w.by == [SAM]).map(|w| w.ended).collect();
    assert_eq!(ended, [Some(setup.now - 5 * DAY)], "ready since it came, so it isn't told of again");
}

#[tokio::test]
async fn two_works_of_one_episode_in_a_request_count_once_when_they_merge() {
    let setup = shows().await;
    // Another work of season 2's first episode, listed out of its season.
    let twin = Uuid::from_u128(499);
    let mut tx = setup.db.write().await.unwrap();
    crate::work(&mut tx, twin, "episode", Some(season_of(2)), SHOW, Some(9), Some("2020-01-01")).await;
    crate::ids(&mut tx, episode(2, 1), "episode", &[("tvdb", "7")]).await;
    tx.commit().await.unwrap();
    setup.automation.request(&asker(SAM), &seasons(SHOW, &[2])).await.unwrap();
    assert_eq!(sams_wants(&setup).await.len(), 3);
    merge(&setup, twin, ("tvdb", "7"), episode(2, 1)).await;
    let wanted = [episode(2, 1), episode(2, 2)];
    assert_eq!(sams_wants(&setup).await, wanted.map(|e| (e, "wanted".to_owned())));
    assert_eq!(wanted_on(&setup, setup.connection).await, wanted, "and Sonarr is asked for it once");
}

#[tokio::test]
async fn requests_merged_before_each_counted_once_come_right() {
    let setup = shows().await;
    let sams = setup.automation.request(&asker(SAM), &seasons(SHOW, &[2])).await.unwrap().request;
    let alexs = setup.automation.request(&asker(ALEX), &seasons(SHOW, &[2])).await.unwrap().request;
    // Season 2's episodes wanted twice, as a merge left them: the first here,
    // the second's copy gone since, and one Alex shares.
    arrives(&setup, episode(2, 1), -9).await;
    let mut tx = setup.db.write().await.unwrap();
    for (id, work, state, ended, requests) in [
        (901, episode(2, 1), "met", Some(setup.now), &[sams][..]),
        (902, episode(2, 2), "met", Some(1), &[sams, alexs]),
    ] {
        sqlx::query(
            "INSERT INTO wants (id, work_id, reason, rule_id, library_id, state, since, ended, seq)
             VALUES (?1, ?2, 'request', ?3, ?4, ?5, 0, ?6, 0)",
        )
        .bind(Uuid::from_u128(id))
        .bind(work)
        .bind(setup.connection)
        .bind(TV)
        .bind(state)
        .bind(ended)
        .execute(&mut *tx)
        .await
        .unwrap();
        for request in requests {
            sqlx::query("INSERT INTO want_requests (want_id, request_id) VALUES (?1, ?2)")
                .bind(Uuid::from_u128(id))
                .bind(request)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
    }
    tx.commit().await.unwrap();
    assert_eq!(sams_wants(&setup).await.len(), 4);
    setup.catalog.count_requests_once().await.unwrap();
    let counted = [(episode(2, 1), "met".to_owned()), (episode(2, 2), "wanted".to_owned())];
    assert_eq!(sams_wants(&setup).await, counted);
    let mut kept: Vec<_> = setup.wants().await.into_iter().filter(|w| !w.by.is_empty()).collect();
    kept.sort_by_key(|w| w.work);
    assert_eq!(kept.iter().map(|w| w.ended).collect::<Vec<_>>(), [Some(setup.now - 9 * DAY), None]);
    assert!(kept.iter().all(|w| w.by == [SAM, ALEX]), "still shared: {kept:?}");
}

#[tokio::test]
async fn asking_again_after_a_merge_joins_the_requests_own_want() {
    let setup = two_shows().await;
    // Alex's is the older want; each keeps its own as the works merge.
    setup.automation.request(&asker(ALEX), &seasons(TOO, &[2])).await.unwrap();
    setup.automation.request(&asker(SAM), &seasons(SHOW, &[2])).await.unwrap();
    sql(&setup, "UPDATE wants SET since = 0 WHERE work_id IN (SELECT id FROM works WHERE root_id = ?1)", &[TOO]).await;
    merge_shows(&setup).await;
    setup.automation.request(&asker(SAM), &seasons(SHOW, &[1, 2])).await.unwrap();
    let wanted = [episode(1, 2), episode(2, 1), episode(2, 2)];
    assert_eq!(sams_wants(&setup).await, wanted.map(|e| (e, "wanted".to_owned())));
}
