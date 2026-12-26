//! Whether a request's profile has watched all it asked for
//! (automation.md#the-api): a film, or every episode of the seasons asked
//! for; never a whole show or its coming episodes. And which of its wants are
//! still to air.

#![allow(clippy::unwrap_used)]

use catalog::{Access, EPISODES_PER_WRITE, EpisodeFound, RequestsFilter, SeasonFound, ShowFacts};
use uuid::Uuid;

use crate::tmdb_lists::Bind::{Id, Int, Text};
use crate::tmdb_lists::{ALEX, Fixture, LIBRARY, OTHER, fixture};

const SHOW: Uuid = Uuid::from_u128(60_000);

impl Fixture {
    /// A show with two seasons of two episodes, each season a work.
    async fn seasons(&self) -> Vec<Uuid> {
        self.exec(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'show', ?1, 'en', 'Show', 'Show', 'provider', 0)",
            &[Id(&SHOW)],
        )
        .await;
        let mut episodes = Vec::new();
        for season in 1..=2u128 {
            let id = Uuid::from_u128(SHOW.as_u128() + season * 10);
            self.exec(
                "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", origin, seq)
                 VALUES (?1, 'season', ?2, ?2, 'en', 'Season', 'Season', ?3, 'provider', 0)",
                &[Id(&id), Id(&SHOW), Int(i64::try_from(season).unwrap())],
            )
            .await;
            for number in 1..=2u128 {
                let episode = Uuid::from_u128(id.as_u128() + number);
                self.exec(
                    "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", origin, seq)
                     VALUES (?1, 'episode', ?2, ?3, 'en', 'E', 'E', ?4, 'provider', 0)",
                    &[Id(&episode), Id(&id), Id(&SHOW), Int(i64::try_from(number).unwrap())],
                )
                .await;
                episodes.push(episode);
            }
        }
        self.exec(
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable)
             VALUES (?1, ?2, ?2, 'show', 1, 1)",
            &[Id(&OTHER), Id(&SHOW)],
        )
        .await;
        episodes
    }

    /// A request of Alex's for the show into `library`, asking for
    /// `episodes` (`all`, `coming`, `seasons`) with `seasons`.
    async fn asked(&self, n: u128, library: Uuid, episodes: &str, seasons: &str) -> Uuid {
        let id = Uuid::from_u128(70_000 + n);
        let made = i64::try_from(n).unwrap();
        self.exec(
            "INSERT INTO requests (id, profile_id, work_id, library_id, connection_id, episodes, seasons, made, seq)
             VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6, ?7, 1)",
            &[Id(&id), Id(&ALEX), Id(&SHOW), Id(&library), Text(episodes), Text(seasons), Int(made)],
        )
        .await;
        id
    }

    async fn unwatched(&self) -> Vec<Uuid> {
        let filter = RequestsFilter { unwatched: true, ..RequestsFilter::default() };
        let page = self.catalog.requests_page(Some(ALEX), &Access::everything(), None, 50, filter).await.unwrap();
        page.into_iter().map(|r| r.id).collect()
    }
}

#[tokio::test]
async fn a_seasons_request_is_watched_once_every_episode_it_asked_for_is() {
    let f = fixture().await;
    let episodes = f.seasons().await;
    let first = f.asked(1, OTHER, "seasons", "[1]").await;
    let whole = f.asked(2, LIBRARY, "all", "[]").await;
    let catalog = &f.catalog;
    let watched = |request: Uuid| async move {
        let watched = catalog.requests_watched(&[(request, ALEX)], &Access::everything()).await?;
        Ok::<_, catalog::CatalogError>(watched.into_iter().map(|(_, p)| p).collect::<Vec<_>>())
    };
    assert!(watched(first).await.unwrap().is_empty());
    f.watched(episodes[0], f.now_ms()).await;
    assert!(watched(first).await.unwrap().is_empty(), "one of two");
    f.watched(episodes[1], f.now_ms()).await;
    assert_eq!(watched(first).await.unwrap(), [ALEX], "season 1 is all it asked for");
    for episode in &episodes[2..] {
        f.watched(*episode, f.now_ms()).await;
    }
    assert!(watched(whole).await.unwrap().is_empty(), "never a whole show");
    assert_eq!(f.unwatched().await, [whole]);
    f.exec("UPDATE requests SET episodes = 'coming', seasons = '[1]' WHERE id = ?1", &[Id(&whole)]).await;
    assert!(watched(whole).await.unwrap().is_empty(), "nor its coming episodes, its seasons watched or not");
    f.exec("UPDATE requests SET episodes = 'seasons', seasons = '[1, 2]' WHERE id = ?1", &[Id(&whole)]).await;
    assert_eq!(watched(whole).await.unwrap(), [ALEX]);
    assert!(f.unwatched().await.is_empty());
}

#[tokio::test]
async fn a_want_is_still_to_air_until_its_day_and_while_it_has_none() {
    let f = fixture().await;
    let episodes = f.seasons().await;
    let mut wants = Vec::new();
    for (n, (episode, date)) in (0..).zip(episodes.iter().zip(["2001-05-01", "", "2999-05-01"])) {
        let want = Uuid::from_u128(80_000 + n);
        f.exec("UPDATE works SET date = nullif(?2, '') WHERE id = ?1", &[Id(episode), Text(date)]).await;
        f.exec(
            "INSERT INTO wants (id, work_id, reason, library_id, state, since, seq)
             VALUES (?1, ?2, 'request', ?3, 'wanted', 0, 0)",
            &[Id(&want), Id(episode), Id(&OTHER)],
        )
        .await;
        wants.push(want);
    }
    let listed = f.catalog.wants_of(&wants).await.unwrap();
    let to_air: Vec<bool> = wants.iter().map(|want| listed[want].to_air).collect();
    assert_eq!(to_air, [false, true, true], "out, without a date, and years away");
}

#[tokio::test]
async fn a_show_hasnt_ended_until_all_its_episodes_are_written() {
    let f = fixture().await;
    f.seasons().await;
    f.exec("UPDATE works SET status = 'continuing' WHERE id = ?1", &[Id(&SHOW)]).await;
    let last = i64::try_from(EPISODES_PER_WRITE).unwrap() + 1;
    let episodes = (1..=last).map(|number| EpisodeFound { number, ..EpisodeFound::default() }).collect();
    let seasons = [SeasonFound { number: 3, episodes, ..SeasonFound::default() }];
    let ended = ShowFacts { status: Some("ended".into()) };
    let status = async || {
        sqlx::query_scalar::<_, String>("SELECT status FROM works WHERE id = ?1")
            .bind(SHOW)
            .fetch_one(f.db.read())
            .await
            .unwrap()
    };
    // Each write is cut short after its first part.
    f.exec(
        "CREATE TRIGGER cut_short BEFORE INSERT ON works WHEN NEW.kind = 'episode' AND NEW.\"index\" = 201
         BEGIN SELECT RAISE(ABORT, 'cut short'); END",
        &[],
    )
    .await;
    f.catalog.write_seasons(SHOW, "tmdb", &ended, &seasons).await.unwrap_err();
    assert_eq!(status().await, "continuing", "a request for it still waits for the rest");
    f.exec("UPDATE works SET status = 'canceled' WHERE id = ?1", &[Id(&SHOW)]).await;
    let renewed = ShowFacts { status: Some("continuing".into()) };
    f.catalog.write_seasons(SHOW, "tmdb", &renewed, &seasons).await.unwrap_err();
    assert_eq!(status().await, "continuing", "one that goes on says so at once");
    f.exec("DROP TRIGGER cut_short", &[]).await;
    assert!(f.catalog.write_seasons(SHOW, "tmdb", &ended, &seasons).await.unwrap());
    assert_eq!(status().await, "ended");
}
