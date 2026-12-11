//! Matching a show library's shows on TMDB, with a local stand-in for TMDB
//! and a real catalog: the show, then its seasons and episodes.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use catalog::{Catalog, EpisodeGuess, FileFacts, Guess, NewLibrary, NewLocation, NewPart};
use context::{Context, ManualClock, SeededRandom};
use integrations::{Connections, Registry, Role, SecretKey};
use metadata::{Matched, Matcher};
use metadata_tmdb::Tmdb;
use metadata_tmdb::fake::{FakeEpisode, FakeSeason, FakeShow, FakeTmdb};
use uuid::Uuid;

const KEY: &str = "0123456789abcdef0123456789abcdef";

struct Setup {
    _dir: tempfile::TempDir,
    db: db::Db,
    fake: FakeTmdb,
    catalog: Catalog,
    connections: Connections,
    matcher: Arc<Matcher>,
    library: Uuid,
    location: Uuid,
    files: std::cell::Cell<i64>,
}

fn severance() -> FakeShow {
    FakeShow {
        tvdb: Some(371_980),
        imdb: Some("tt11280740"),
        status: "Returning Series",
        overview: "Mark leads a team of office workers…",
        genres: &["Drama", "Mystery"],
        popularity: 50.0,
        votes: 2000,
        cast: &[(1, "Adam Scott", "Mark Scout"), (2, "Britt Lower", "Helly R.")],
        creators: &[(3, "Dan Erickson")],
        rating: "TV-MA",
        seasons: vec![
            FakeSeason { number: 0, episodes: vec![FakeEpisode::new(1, "Main Title", "2022-02-01")] },
            FakeSeason {
                number: 1,
                episodes: vec![
                    FakeEpisode::new(1, "Good News About Hell", "2022-02-18"),
                    FakeEpisode {
                        guests: &[(4, "Yul Vazquez", "Peter Kilmer")],
                        ..FakeEpisode::new(2, "Half Loop", "2022-02-18")
                    },
                    FakeEpisode::new(3, "In Perpetuity", "2022-02-25"),
                ],
            },
            FakeSeason { number: 2, episodes: vec![FakeEpisode::new(1, "Hello, Ms. Cobel", "2025-01-17")] },
        ],
        ..FakeShow::new(95396, "Severance", "2022-02-18")
    }
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock, Arc::new(SeededRandom::new(7)));
    let fake = FakeTmdb::start(KEY, Vec::new()).await;
    fake.add_show(severance());
    let mut registry = Registry::new();
    registry.register(Arc::new(Tmdb::at(fake.api()))).unwrap();
    let connections = Connections::new(
        Context::system(),
        db.clone(),
        registry,
        SecretKey::derive(&[5; 32]),
        dir.path().join("cache"),
    );
    let catalog = Catalog::new(context.clone(), db.clone());
    let added = catalog
        .add_library(NewLibrary {
            name: "Shows".into(),
            kind: "shows".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/shows".into() }],
        })
        .await
        .unwrap();
    let tmdb = connections.registry().get("tmdb").unwrap().clone();
    let info = connections
        .store()
        .create(tmdb.as_ref(), "TMDB", &[Role::MetadataProvider], serde_json::json!({ "api_key": KEY }))
        .await
        .unwrap();
    connections.open(info.id).await.unwrap();
    let matcher = Matcher::new(context, catalog.clone(), connections.clone());
    Setup {
        _dir: dir,
        db,
        fake,
        catalog,
        connections,
        matcher,
        library: added.library.id,
        location: added.locations[0].id,
        files: std::cell::Cell::new(0),
    }
}

impl Setup {
    /// A copy of the episode a file's name describes, as a scan adds it.
    async fn add(
        &self,
        folder: &str,
        show: &str,
        year: Option<i32>,
        ids: &[(&'static str, &str)],
        episode: EpisodeGuess,
    ) {
        let n = self.files.get() + 1;
        self.files.set(n);
        let part = NewPart {
            file: FileFacts {
                path: format!("{folder}/episode {n}.mkv"),
                size: n,
                modified: None,
                version: None,
                fingerprint: Some(vec![u8::try_from(n).unwrap(); 8]),
            },
            position: 0,
        };
        let guess = Guess {
            kind: "episode",
            title: show.into(),
            year,
            ids: ids.iter().map(|(p, v)| (*p, (*v).to_owned())).collect(),
            edition: None,
            episode: Some(EpisodeGuess { show_folder: folder.into(), ..episode }),
        };
        self.catalog.add_copy(self.location, vec![part], &guess).await.unwrap();
    }

    async fn numbered(&self, folder: &str, show: &str, season: i64, number: i64) {
        let episode = EpisodeGuess { season: Some(season), numbers: vec![number], ..EpisodeGuess::default() };
        self.add(folder, show, None, &[], episode).await;
    }

    async fn run(&self) -> Matched {
        self.matcher.match_library(self.library, || false).await.unwrap()
    }

    /// Every episode, as "Show | Season | E<n> Title: copies".
    async fn episodes(&self) -> Vec<String> {
        let rows: Vec<(String, String, Option<i64>, String, i64)> = sqlx::query_as(
            r#"SELECT sh.title, se.title, e."index", e.title, (SELECT COUNT(*) FROM copies c WHERE c.work_id = e.id)
               FROM works e JOIN works se ON se.id = e.parent_id JOIN works sh ON sh.id = e.root_id
               WHERE e.kind = 'episode' ORDER BY sh.title, sh.id, se."index", e."index", e.title"#,
        )
        .fetch_all(self.db.read())
        .await
        .unwrap();
        rows.into_iter()
            .map(|(show, season, index, title, copies)| {
                let number = index.map_or("-".to_owned(), |n| format!("E{n}"));
                format!("{show} | {season} | {number} {title}: {copies}")
            })
            .collect()
    }

    async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(self.db.read()).await.unwrap()
    }
}

#[tokio::test]
async fn a_show_found_by_search_takes_its_seasons_and_episodes() {
    let s = setup().await;
    s.numbered("Severance", "Severance", 1, 2).await;
    s.numbered("Severance", "Severance", 1, 1).await;
    let matched = s.run().await;
    assert_eq!(matched.matched, 1, "{matched:?}");
    // Its three seasons in one request, beside the show's own.
    let paths = s.fake.paths();
    assert!(!paths.iter().any(|p| p.contains("/season/")), "{paths:?}");
    assert_eq!(paths.iter().filter(|p| p.ends_with("/tv/95396")).count(), 2, "{paths:?}");
    assert_eq!(
        s.episodes().await,
        [
            "Severance | Specials | E1 Main Title: 0",
            "Severance | Season 1 | E1 Good News About Hell: 1",
            "Severance | Season 1 | E2 Half Loop: 1",
            "Severance | Season 1 | E3 In Perpetuity: 0",
            "Severance | Season 2 | E1 Hello, Ms. Cobel: 0",
        ],
        "the episodes the files don't have are listed too"
    );
    let (status, order, rating): (Option<String>, Option<String>, Option<String>) =
        sqlx::query_as("SELECT status, episode_order, content_rating FROM works WHERE kind = 'show'")
            .fetch_one(s.db.read())
            .await
            .unwrap();
    assert_eq!(
        (status.as_deref(), order.as_deref(), rating.as_deref()),
        (Some("continuing"), Some("aired"), Some("TV-MA"))
    );
    // Its ids, its creator, an episode's guest, a season's poster and an
    // episode's still.
    assert_eq!(
        s.count("SELECT COUNT(*) FROM work_ids i JOIN works w ON w.id = i.work_id WHERE w.kind = 'show'").await,
        3
    );
    assert_eq!(s.count("SELECT COUNT(*) FROM credits WHERE role = 'creator'").await, 1);
    assert_eq!(s.count("SELECT COUNT(*) FROM credits WHERE role = 'guest'").await, 1);
    assert_eq!(
        s.count("SELECT COUNT(*) FROM artwork a JOIN works w ON w.id = a.work_id WHERE w.kind = 'season' AND a.kind = 'poster'")
            .await,
        3
    );
    assert_eq!(
        s.count("SELECT COUNT(*) FROM artwork a JOIN works w ON w.id = a.work_id WHERE w.kind = 'episode' AND a.kind = 'thumb'")
            .await,
        5
    );
    // Absolute numbers for every episode after the specials.
    assert_eq!(s.count(r#"SELECT COUNT(*) FROM episode_numbers WHERE "order" = 'absolute'"#).await, 4);
    // Its age goes to its episodes.
    assert_eq!(s.count("SELECT COUNT(DISTINCT min_age) FROM works WHERE min_age IS NOT NULL").await, 1);
    assert_eq!(s.count("SELECT COUNT(*) FROM works WHERE min_age IS NULL").await, 0);
}

#[tokio::test]
async fn ids_from_a_folder_are_looked_up_without_searching() {
    for ids in [vec![("tmdb", "95396")], vec![("tvdb", "371980")], vec![("imdb", "tt11280740")]] {
        let s = setup().await;
        let episode = EpisodeGuess { season: Some(1), numbers: vec![1], ..EpisodeGuess::default() };
        s.add("Sev", "Sev", None, &ids, episode).await;
        let matched = s.run().await;
        assert_eq!(matched.matched, 1, "{ids:?}");
        assert!(!s.fake.paths().iter().any(|p| p.contains("search")), "{ids:?}: {:?}", s.fake.paths());
        assert_eq!(s.count("SELECT COUNT(*) FROM works WHERE kind = 'show' AND title = 'Severance'").await, 1);
    }
}

#[tokio::test]
async fn absolute_and_dated_episodes_move_to_their_seasons() {
    let s = setup().await;
    let absolute = EpisodeGuess { numbers: vec![4], absolute: true, ..EpisodeGuess::default() };
    s.add("Severance", "Severance", None, &[], absolute).await;
    let dated = EpisodeGuess { date: Some("2022-02-25".into()), ..EpisodeGuess::default() };
    s.add("Severance", "Severance", None, &[], dated).await;
    s.run().await;
    assert_eq!(
        s.episodes().await,
        [
            "Severance | Specials | E1 Main Title: 0",
            "Severance | Season 1 | E1 Good News About Hell: 0",
            "Severance | Season 1 | E2 Half Loop: 0",
            "Severance | Season 1 | E3 In Perpetuity: 1",
            "Severance | Season 2 | E1 Hello, Ms. Cobel: 1",
        ]
    );
    // The season made for the date's year went, empty.
    assert_eq!(s.count("SELECT COUNT(*) FROM works WHERE kind = 'season'").await, 3);
}

#[tokio::test]
async fn shows_found_alike_become_one_with_their_seasons() {
    let s = setup().await;
    s.numbered("Severance", "Severance", 1, 1).await;
    s.numbered("Other drive/Severance (2022)", "Severance", 1, 2).await;
    s.run().await;
    assert_eq!(s.count("SELECT COUNT(*) FROM works WHERE kind = 'show'").await, 1);
    assert_eq!(s.count("SELECT COUNT(*) FROM works WHERE kind = 'season'").await, 3);
    assert_eq!(
        s.episodes().await[1..3],
        ["Severance | Season 1 | E1 Good News About Hell: 1", "Severance | Season 1 | E2 Half Loop: 1"]
    );
}

#[tokio::test]
async fn a_new_episode_after_the_match_is_filled_in() {
    let s = setup().await;
    s.numbered("Severance", "Severance", 1, 1).await;
    s.run().await;
    // A season the provider didn't list before.
    let mut show = severance();
    show.seasons.push(FakeSeason { number: 3, episodes: vec![FakeEpisode::new(1, "Season Three", "2027-01-01")] });
    s.fake.add_show(show);
    s.numbered("Severance", "Severance", 3, 1).await;
    let matched = s.run().await;
    assert_eq!(matched.credited, 1, "{matched:?}");
    assert!(s.episodes().await.contains(&"Severance | Season 3 | E1 Season Three: 1".to_owned()));
    // Nothing new: not asked again.
    let asked = s.fake.requests();
    s.run().await;
    assert_eq!(s.fake.requests(), asked);
}

#[tokio::test]
async fn a_show_matched_before_its_original_language_was_kept_is_asked_for_once_more() {
    let s = setup().await;
    s.numbered("Severance", "Severance", 1, 1).await;
    s.run().await;
    let made_in = "SELECT json_extract(details, '$.original_language') FROM works WHERE kind = 'show'";
    let original = || async { sqlx::query_scalar::<_, Option<String>>(made_in).fetch_one(s.db.read()).await.unwrap() };
    assert_eq!(original().await.as_deref(), Some("en"));
    let db = s.db.clone();
    let sql = |sql: &'static str| {
        let db = db.clone();
        async move {
            let mut tx = db.write().await.unwrap();
            sqlx::query(sql).execute(&mut *tx).await.unwrap();
            tx.commit().await.unwrap();
        }
    };
    // As an older server left it: asked for once more.
    sql("UPDATE works SET details = '{}' WHERE kind = 'show'").await;
    let matched = s.run().await;
    assert_eq!(matched.credited, 1, "{matched:?}");
    assert_eq!(original().await.as_deref(), Some("en"));
    // Once: not asked again.
    let asked = s.fake.requests();
    s.run().await;
    assert_eq!(s.fake.requests(), asked);
    // Held only by a library of another language: asked for all the
    // same, in its text's language, which stays as it is.
    sql("UPDATE works SET details = '{}' WHERE kind = 'show'").await;
    sql("UPDATE libraries SET language = 'de'").await;
    assert_eq!(s.run().await.credited, 1);
    assert_eq!(original().await.as_deref(), Some("en"));
    let language = "SELECT language FROM works WHERE kind = 'show'";
    assert_eq!(sqlx::query_scalar::<_, String>(language).fetch_one(s.db.read()).await.unwrap(), "en");
    // Not by a library of another language where one of its own holds it,
    // as that one asks.
    let asked = s.fake.requests();
    s.run().await;
    assert_eq!(s.fake.requests(), asked, "once");
    // A new episode is filled all the same.
    let mut show = severance();
    show.seasons.push(FakeSeason { number: 3, episodes: vec![FakeEpisode::new(1, "Season Three", "2027-01-01")] });
    s.fake.add_show(show);
    s.numbered("Severance", "Severance", 3, 1).await;
    assert_eq!(s.run().await.credited, 1);
}

#[tokio::test]
async fn a_long_daily_show_is_written_in_parts_whole() {
    let s = setup().await;
    let count = catalog::EPISODES_PER_WRITE * 2 + 7;
    let episodes = (1..=count)
        .map(|n| {
            let number = u32::try_from(n).unwrap();
            let name: &'static str = Box::leak(format!("Day {n}").into_boxed_str());
            let date: &'static str =
                Box::leak(format!("2025-{:02}-{:02}", (n - 1) / 28 % 12 + 1, (n - 1) % 28 + 1).into_boxed_str());
            FakeEpisode::new(number, name, date)
        })
        .collect();
    s.fake.add_show(FakeShow {
        seasons: vec![FakeSeason { number: 1, episodes }],
        ..FakeShow::new(500, "The Daily Report", "2025-01-01")
    });
    let last = i64::try_from(count).unwrap();
    s.numbered("The Daily Report", "The Daily Report", 1, 1).await;
    s.numbered("The Daily Report", "The Daily Report", 1, last).await;
    assert_eq!(s.run().await.matched, 1);
    let written = s.count("SELECT COUNT(*) FROM works WHERE kind = 'episode'").await;
    assert_eq!(written, last, "every episode, past each part");
    let with_copies = s
        .count(
            r#"SELECT COUNT(*) FROM works e WHERE e.kind = 'episode'
             AND EXISTS (SELECT 1 FROM copies c WHERE c.work_id = e.id)"#,
        )
        .await;
    assert_eq!(with_copies, 2, "the files' episodes keep their copies");
    let reachable =
        s.count("SELECT reachable FROM library_works lw JOIN works w ON w.id = lw.work_id WHERE w.kind = 'show'").await;
    assert_eq!(reachable, 2, "the show counts both, its rows written at the end");
}

#[tokio::test]
async fn a_show_the_provider_cant_tell_waits_with_its_episodes() {
    let s = setup().await;
    s.numbered("Nothing Like It", "Nothing Like It", 1, 3).await;
    let matched = s.run().await;
    assert_eq!(matched.waiting, 1);
    assert_eq!(s.episodes().await, ["Nothing Like It | Season 1 | E3 Episode 3: 1"], "listed from its files");
}

impl Setup {
    /// The library's country made `country`, as a library set to it.
    async fn in_country(&self, country: &str) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query("UPDATE libraries SET country = ?2, country_follows = 0 WHERE id = ?1")
            .bind(self.library)
            .bind(country)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    async fn show(&self, title: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM works WHERE kind = 'show' AND title = ?1")
            .bind(title)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }

    /// A show's rating, its country, and the ages of it and every season
    /// and episode under it.
    async fn rated(&self, show: Uuid) -> (Option<String>, Option<String>, Vec<Option<i64>>) {
        let (rating, country): (Option<String>, Option<String>) =
            sqlx::query_as("SELECT content_rating, rating_country FROM works WHERE id = ?1")
                .bind(show)
                .fetch_one(self.db.read())
                .await
                .unwrap();
        let ages: Vec<Option<i64>> = sqlx::query_scalar("SELECT DISTINCT min_age FROM works WHERE root_id = ?1")
            .bind(show)
            .fetch_all(self.db.read())
            .await
            .unwrap();
        (rating, country, ages)
    }

    async fn sql(&self, sql: &'static str, work: Uuid) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(sql).bind(work).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }
}

fn bluey() -> FakeShow {
    FakeShow {
        rating: "TV-Y",
        ratings: &[("CA", "C")],
        ..FakeShow::new(82728, "Bluey", "2018-10-01").with_season(1, 2)
    }
}

#[tokio::test]
async fn a_show_without_a_rating_in_the_librarys_country_takes_the_uss_read_as_the_uss() {
    let s = setup().await;
    s.in_country("CA").await;
    s.numbered("Severance", "Severance", 1, 1).await;
    s.run().await;
    let show = s.show("Severance").await;
    assert_eq!(
        s.rated(show).await,
        (Some("TV-MA".into()), Some("US".into()), vec![Some(17)]),
        "the US's TV-MA, read by the US's table, for the show and its episodes"
    );
}

#[tokio::test]
async fn a_show_rated_in_the_librarys_country_keeps_that_rating() {
    let s = setup().await;
    s.in_country("CA").await;
    s.fake.add_show(bluey());
    s.numbered("Bluey", "Bluey", 1, 1).await;
    s.run().await;
    let show = s.show("Bluey").await;
    assert_eq!(s.rated(show).await, (Some("C".into()), Some("CA".into()), vec![Some(0)]));

    // A refresh that no longer lists Canada's doesn't put the US's in its
    // place; one that does list it takes it.
    let refresh = |rating: (&str, &str)| catalog::Metadata {
        ids: vec![("tmdb".into(), "82728".into())],
        title: "Bluey".into(),
        content_rating: Some((rating.0.into(), rating.1.into())),
        content_ratings: vec![(rating.0.into(), rating.1.into())],
        rating_wanted: Some("CA".into()),
        ..catalog::Metadata::default()
    };
    let revision = s.catalog.work_revision(show).await.unwrap().unwrap();
    s.catalog.write_metadata(show, revision, "tmdb", &refresh(("US", "TV-MA")), false).await.unwrap();
    assert_eq!(s.rated(show).await, (Some("C".into()), Some("CA".into()), vec![Some(0)]));
    let revision = s.catalog.work_revision(show).await.unwrap().unwrap();
    s.catalog.write_metadata(show, revision, "tmdb", &refresh(("CA", "PG")), false).await.unwrap();
    assert_eq!(s.rated(show).await, (Some("PG".into()), Some("CA".into()), vec![Some(8)]), "Canada's PG on TV");

    // The owner's rating keeps Canada's to go back to, through a refresh
    // that offers only the US's.
    s.catalog.edit_work(show, &[("content_rating".into(), catalog::Edit::Set("G".into()))]).await.unwrap();
    let revision = s.catalog.work_revision(show).await.unwrap().unwrap();
    s.catalog.write_metadata(show, revision, "tmdb", &refresh(("US", "TV-MA")), false).await.unwrap();
    s.catalog.edit_work(show, &[("content_rating".into(), catalog::Edit::Revert)]).await.unwrap();
    assert_eq!(s.rated(show).await, (Some("PG".into()), Some("CA".into()), vec![Some(8)]));
}

#[tokio::test]
async fn shows_matched_before_get_their_rating_from_what_the_match_kept() {
    let s = setup().await;
    s.in_country("CA").await;
    s.fake.add_show(bluey());
    s.numbered("Severance", "Severance", 1, 1).await;
    s.numbered("Bluey", "Bluey", 1, 1).await;
    s.run().await;
    let (severance, bluey) = (s.show("Severance").await, s.show("Bluey").await);
    // As matched before: Severance left unrated, the providers' ratings
    // kept. Bluey's refresh is locked.
    s.sql(
        "UPDATE works SET content_rating = NULL, rating_country = NULL, min_age = NULL WHERE root_id = ?1",
        severance,
    )
    .await;
    s.sql("UPDATE works SET content_rating = NULL, rating_country = NULL, min_age = NULL WHERE root_id = ?1", bluey)
        .await;
    s.sql("UPDATE works SET refresh_locked = 1 WHERE id = ?1", bluey).await;
    let before = s.catalog.change_number().await.unwrap();

    assert_eq!(s.catalog.fill_ratings().await.unwrap(), 1);
    assert_eq!(s.rated(severance).await, (Some("TV-MA".into()), Some("US".into()), vec![Some(17)]));
    assert_eq!(s.rated(bluey).await, (None, None, vec![None]), "its refresh is locked");
    assert!(s.catalog.change_number().await.unwrap() > before, "told as a change");
    assert_eq!(s.catalog.fill_ratings().await.unwrap(), 0, "once");

    // Rated "NR" in the library's country, with the US's rating kept: the
    // US's is taken.
    s.sql("UPDATE works SET content_rating = 'NR', rating_country = 'CA', min_age = NULL WHERE id = ?1", severance)
        .await;
    assert_eq!(s.catalog.fill_ratings().await.unwrap(), 1);
    assert_eq!(s.rated(severance).await, (Some("TV-MA".into()), Some("US".into()), vec![Some(17)]));
}

#[tokio::test]
async fn a_rating_the_owner_set_or_cleared_isnt_filled_or_replaced() {
    let s = setup().await;
    s.in_country("CA").await;
    s.numbered("Severance", "Severance", 1, 1).await;
    s.run().await;
    let show = s.show("Severance").await;
    s.catalog.edit_work(show, &[("content_rating".into(), catalog::Edit::Set("14+".into()))]).await.unwrap();
    let rated = s.rated(show).await;
    assert_eq!(rated.0.as_deref(), Some("14+"));
    assert_eq!(rated.1, None, "typed by hand: read as the server's country's, not the US's TV-MA's");
    assert_eq!(s.catalog.fill_ratings().await.unwrap(), 0);
    let revision = s.catalog.work_revision(show).await.unwrap().unwrap();
    let found = catalog::Metadata {
        ids: vec![("tmdb".into(), "95396".into())],
        title: "Severance".into(),
        content_rating: Some(("US".into(), "TV-MA".into())),
        content_ratings: vec![("US".into(), "TV-MA".into())],
        rating_wanted: Some("CA".into()),
        ..catalog::Metadata::default()
    };
    s.catalog.write_metadata(show, revision, "tmdb", &found, false).await.unwrap();
    assert_eq!(s.rated(show).await, rated, "a refresh keeps the owner's");

    // Cleared by the owner: left unrated.
    s.catalog.edit_work(show, &[("content_rating".into(), catalog::Edit::Set(serde_json::Value::Null))]).await.unwrap();
    assert_eq!(s.rated(show).await.0, None);
    assert_eq!(s.catalog.fill_ratings().await.unwrap(), 0);
    assert_eq!(s.rated(show).await.0, None);
}

#[tokio::test]
async fn a_match_fix_failing_at_its_seasons_leaves_the_show_as_it_was() {
    let s = setup().await;
    s.numbered("Severance", "Severance", 1, 1).await;
    assert_eq!(s.run().await.matched, 1);
    let show: Uuid =
        sqlx::query_scalar("SELECT id FROM works WHERE kind = 'show'").fetch_one(s.db.read()).await.unwrap();
    let revision = s.catalog.work_revision(show).await.unwrap().unwrap();
    // The show is written first, then its seasons, which are refused.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "CREATE TRIGGER no_seasons BEFORE DELETE ON work_ids WHEN OLD.kind IN ('season', 'episode')
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let (fixed, told) =
        metadata::fix::rematch_telling(&s.catalog, &s.connections, show, &[], "tmdb", "95396", || "told").await;
    assert!(fixed.is_err(), "{fixed:?}");
    // One write: the show isn't left matched with the seasons it had.
    assert_eq!(s.catalog.work_revision(show).await.unwrap(), Some(revision), "the show is as it was");
    assert_eq!(told, Some("told"), "what was told is given back, to be checked");
}
