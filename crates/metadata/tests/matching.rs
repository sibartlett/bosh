//! Matching a movie library's works on TMDB, with a local stand-in for
//! TMDB and a real catalog.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use catalog::{Catalog, FileFacts, Guess, Metadata, NewLibrary, NewLocation, NewPart, Written};
use context::{Context, ManualClock, SeededRandom};
use integrations::{Connections, Registry, Role, SecretKey};
use metadata::{Matched, Matcher, TRY_AGAIN_AFTER};
use metadata_tmdb::Tmdb;
use metadata_tmdb::fake::{FakeMovie, FakeTmdb};
use uuid::Uuid;

const KEY: &str = "0123456789abcdef0123456789abcdef";

struct Setup {
    _dir: tempfile::TempDir,
    db: db::Db,
    clock: Arc<ManualClock>,
    fake: FakeTmdb,
    catalog: Catalog,
    connections: Connections,
    matcher: Arc<Matcher>,
    library: Uuid,
    location: Uuid,
    files: std::cell::Cell<i64>,
}

fn movies() -> Vec<FakeMovie> {
    vec![
        FakeMovie {
            imdb: Some("tt0113277"),
            overview: "A group of professional bank robbers…",
            runtime: 170,
            genres: &["Crime", "Drama"],
            popularity: 30.0,
            ..FakeMovie::new(949, "Heat", "1995-12-15")
        },
        FakeMovie { popularity: 2.0, ..FakeMovie::new(4000, "Heat Wave", "1990-05-01") },
        FakeMovie { imdb: Some("tt0087182"), ..FakeMovie::new(841, "Dune", "1984-12-14") },
        FakeMovie { popularity: 80.0, ..FakeMovie::new(438631, "Dune", "2021-09-15") },
        FakeMovie {
            original_title: "Le Fabuleux Destin d'Amélie Poulain",
            ..FakeMovie::new(194, "Amélie", "2001-04-25")
        },
    ]
}

/// A catalog with a movie library, and TMDB standing in, without a
/// connection to it yet.
async fn bare() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let fake = FakeTmdb::start(KEY, movies()).await;
    let mut registry = Registry::new();
    registry.register(Arc::new(Tmdb::at(fake.api()))).unwrap();
    // The connections' budgets go by the system's clock: a manual one
    // would never let a window pass.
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
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/movies".into() }],
        })
        .await
        .unwrap();
    let matcher = Matcher::new(context, catalog.clone(), connections.clone());
    Setup {
        _dir: dir,
        db,
        clock,
        fake,
        catalog,
        connections,
        matcher,
        library: added.library.id,
        location: added.locations[0].id,
        files: std::cell::Cell::new(0),
    }
}

/// [`bare`], with a TMDB connection open.
async fn setup() -> Setup {
    let s = bare().await;
    s.connect().await;
    s
}

impl Setup {
    async fn connect(&self) {
        let tmdb = self.connections.registry().get("tmdb").unwrap().clone();
        let settings = serde_json::json!({ "api_key": KEY });
        let info =
            self.connections.store().create(tmdb.as_ref(), "TMDB", &[Role::MetadataProvider], settings).await.unwrap();
        self.connections.open(info.id).await.unwrap();
    }

    /// A copy of the work a file's name describes, as a scan adds it.
    async fn add(&self, title: &str, year: Option<i32>, ids: &[(&'static str, &str)]) -> Uuid {
        let n = self.files.get() + 1;
        self.files.set(n);
        let part = NewPart {
            file: FileFacts {
                path: format!("{title} {n}.mkv"),
                size: n,
                modified: None,
                version: None,
                fingerprint: Some(vec![u8::try_from(n).unwrap(); 8]),
            },
            position: 0,
        };
        let guess = Guess {
            kind: "movie",
            title: title.into(),
            year,
            ids: ids.iter().map(|(p, v)| (*p, (*v).to_owned())).collect(),
            edition: None,
        };
        self.catalog.add_copy(self.location, vec![part], &guess).await.unwrap()
    }

    async fn run(&self) -> Matched {
        self.matcher.match_library(self.library, || false).await.unwrap()
    }

    /// The library's works: title, year and origin, by title.
    async fn works(&self) -> Vec<(String, Option<i64>, String)> {
        let page =
            self.catalog.library_works(&catalog::Access::everything(), self.library, None, 100, false).await.unwrap();
        let ids: Vec<Uuid> = page.items.iter().map(|w| w.id).collect();
        let facts = self.catalog.work_facts(&ids).await.unwrap();
        page.items.into_iter().map(|w| (w.title, w.year, facts[&w.id].origin.clone())).collect()
    }
}

#[tokio::test]
async fn a_movie_is_matched_by_its_title_and_year() {
    let s = setup().await;
    let work = s.add("heat", Some(1995), &[]).await;
    let matched = s.run().await;
    assert_eq!((matched.matched, matched.waiting), (1, 0), "{matched:?}");

    let facts = s.catalog.work_facts(&[work]).await.unwrap().remove(&work).unwrap();
    assert_eq!(facts.origin, "provider");
    assert_eq!(facts.original_title.as_deref(), Some("Heat"));
    assert_eq!(facts.summary.as_deref(), Some("A group of professional bank robbers…"));
    assert_eq!(facts.ids, vec![("imdb".into(), "tt0113277".into()), ("tmdb".into(), "949".into())]);
    assert_eq!(s.works().await, vec![("Heat".into(), Some(1995), "provider".into())]);

    let row = sqlx::query_as::<_, (String, String, Option<i64>, Option<String>, String)>(
        "SELECT sort_title, field_sources, runtime, date, (SELECT group_concat(value, ',') FROM work_tags
             WHERE work_id = works.id AND kind = 'genre') FROM works WHERE id = ?",
    )
    .bind(work)
    .fetch_one(s.db.read())
    .await
    .unwrap();
    assert_eq!(row, ("heat".into(), "{}".into(), Some(170 * 60_000), Some("1995-12-15".into()), "Crime,Drama".into()));
    let artwork: Vec<(String, String, bool)> =
        sqlx::query_as("SELECT kind, url, chosen FROM artwork WHERE work_id = ? ORDER BY kind DESC, rank")
            .bind(work)
            .fetch_all(s.db.read())
            .await
            .unwrap();
    assert_eq!(artwork.len(), 2);
    assert_eq!(artwork[0].0, "poster");
    assert!(artwork[0].2, "the provider's poster is the one shown, while there's no other");

    let asked = s.fake.requests();
    assert_eq!(s.run().await, Matched::default(), "nothing left to match");
    assert_eq!(s.fake.requests(), asked, "and nothing asked");
}

#[tokio::test]
async fn a_run_that_changes_a_librarys_works_says_so() {
    let s = setup().await;
    let mut changes = s.matcher.changes();
    s.add("heat", Some(1995), &[]).await;
    let matched = s.run().await;
    assert_eq!(matched.libraries.into_iter().collect::<Vec<_>>(), [s.library]);
    assert_eq!(changes.try_recv().unwrap(), metadata::WorksChange::Library(s.library));
    // Nothing left to match: nothing to say.
    assert!(s.run().await.libraries.is_empty());
    assert!(changes.try_recv().is_err());
}

#[tokio::test]
async fn ids_in_names_are_taken_without_searching() {
    let s = setup().await;
    s.add("Something Else Entirely", None, &[("tmdb", "949")]).await;
    s.add("Whatever", Some(1999), &[("imdb", "tt0087182")]).await;
    let matched = s.run().await;
    assert_eq!(matched.matched, 2, "{matched:?}");
    assert!(!s.fake.paths().iter().any(|p| p.contains("search")), "{:?}", s.fake.paths());
    let mut works = s.works().await;
    works.sort();
    assert_eq!(
        works,
        vec![("Dune".into(), Some(1984), "provider".into()), ("Heat".into(), Some(1995), "provider".into())]
    );
}

#[tokio::test]
async fn an_id_tmdb_doesnt_know_waits_for_the_owner() {
    let s = setup().await;
    s.add("Heat", Some(1995), &[("tmdb", "999999")]).await;
    let matched = s.run().await;
    assert_eq!((matched.matched, matched.waiting), (0, 1), "{matched:?}");
    assert_eq!(s.works().await, vec![("Heat".into(), Some(1995), "unidentified".into())], "never searched past");
}

#[tokio::test]
async fn namesakes_without_a_year_wait_and_are_tried_again_later() {
    let s = setup().await;
    let dune = s.add("Dune", None, &[]).await;
    let matched = s.run().await;
    assert_eq!((matched.matched, matched.waiting), (0, 1), "{matched:?}");
    assert_eq!(s.works().await, vec![("Dune".into(), None, "unidentified".into())]);
    let candidates: String = sqlx::query_scalar("SELECT candidates FROM match_attempts WHERE work_id = ?")
        .bind(dune)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let candidates: serde_json::Value = serde_json::from_str(&candidates).unwrap();
    let ids: Vec<&str> = candidates.as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&"841") && ids.contains(&"438631"), "{ids:?}");

    let asked = s.fake.requests();
    assert_eq!(s.run().await, Matched::default());
    assert_eq!(s.fake.requests(), asked, "not asked again at once");
    s.clock.advance(TRY_AGAIN_AFTER + Duration::from_secs(1));
    assert_eq!(s.run().await.waiting, 1, "asked again a week later");
    assert!(s.fake.requests() > asked);
}

#[tokio::test]
async fn a_new_language_or_country_looks_up_whats_waiting_again_at_once() {
    let s = setup().await;
    let dune = s.add("Dune", None, &[]).await;
    assert_eq!(s.run().await.waiting, 1);
    let asked = s.fake.requests();
    assert_eq!(s.run().await, Matched::default(), "not asked again at once");
    let candidates = || async {
        sqlx::query_scalar::<_, String>("SELECT candidates FROM match_attempts WHERE work_id = ?")
            .bind(dune)
            .fetch_one(s.db.read())
            .await
            .unwrap()
    };
    let found = candidates().await;
    assert_ne!(found, "[]");

    let french = catalog::LibraryChange { language: Some(Some("fr".into())), ..Default::default() };
    s.catalog.change_library(s.library, french.clone()).await.unwrap().unwrap();
    assert_eq!(candidates().await, found, "the candidates found stay to choose from meanwhile");
    assert_eq!(s.run().await.waiting, 1, "asked again in French");
    assert!(s.fake.requests() > asked);

    // The same language again changes nothing, so it isn't asked again.
    let asked = s.fake.requests();
    s.catalog.change_library(s.library, french).await.unwrap().unwrap();
    assert_eq!(s.run().await, Matched::default());
    assert_eq!(s.fake.requests(), asked);

    // A library that follows the server's country moves with it.
    let following = catalog::LibraryChange { country: Some(None), ..Default::default() };
    let (library, _) = s.catalog.change_library(s.library, following).await.unwrap().unwrap();
    let to = if library.country == "GB" { "IE" } else { "GB" };
    let changed = s.catalog.set_defaults(None, Some(to)).await.unwrap();
    assert_eq!(changed.country_followed, [s.library]);
    assert_eq!(s.run().await.waiting, 1, "asked again for the new country");
}

#[tokio::test]
async fn the_same_movie_twice_is_one_work() {
    let s = setup().await;
    let named = s.add("Heat Directors Cut", None, &[("tmdb", "949")]).await;
    let searched = s.add("Heat", Some(1995), &[]).await;
    assert_ne!(named, searched);
    let matched = s.run().await;
    // Which is written first decides whether the second merges or finds
    // the first already matched.
    assert_eq!(matched.matched + matched.merged + matched.stale, 2, "{matched:?}");
    assert!(matched.matched + matched.merged >= 1, "{matched:?}");
    assert_eq!(matched.waiting, 0, "{matched:?}");
    let page = s.catalog.library_works(&catalog::Access::everything(), s.library, None, 10, false).await.unwrap();
    assert_eq!(page.items.len(), 1, "{:?}", page.items);
    assert_eq!(page.items[0].title, "Heat");
    assert_eq!(page.items[0].copies, 2, "both copies, in one work");
}

#[tokio::test]
async fn a_title_in_another_language_matches_its_original() {
    let s = setup().await;
    s.add("Le Fabuleux Destin d'Amélie Poulain", Some(2001), &[]).await;
    assert_eq!(s.run().await.matched, 1);
    assert_eq!(s.works().await, vec![("Amélie".into(), Some(2001), "provider".into())]);
}

#[tokio::test]
async fn without_tmdb_nothing_is_asked_until_it_is_added() {
    let s = bare().await;
    s.add("Heat", Some(1995), &[]).await;
    let matched = s.run().await;
    assert!(matched.no_provider);
    assert_eq!(s.fake.requests(), 0);
    s.connect().await;
    assert_eq!(s.run().await.matched, 1, "matched once TMDB is there");
}

#[tokio::test]
async fn tmdb_down_leaves_works_to_try_again() {
    let s = setup().await;
    s.add("Heat", Some(1995), &[]).await;
    s.fake.set_down(true);
    assert!(s.matcher.match_library(s.library, || false).await.is_err());
    assert_eq!(s.works().await, vec![("Heat".into(), Some(1995), "unidentified".into())]);
    s.fake.set_down(false);
    assert_eq!(s.run().await.matched, 1, "not left waiting for a week");
}

#[tokio::test]
async fn the_owners_and_local_values_are_kept() {
    let s = setup().await;
    let work = s.add("Heat", Some(1995), &[]).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        r#"UPDATE works SET summary = 'Mine', field_sources = '{"title":"local","year":"generated","summary":"owner"}'
           WHERE id = ?"#,
    )
    .bind(work)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.run().await.matched, 1);
    let (summary, sources): (String, String) = sqlx::query_as("SELECT summary, field_sources FROM works WHERE id = ?")
        .bind(work)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(summary, "Mine");
    // An NFO's title is kept; the year read from the file's name isn't.
    assert_eq!(sources, r#"{"summary":"owner","title":"local"}"#);
}

#[tokio::test]
async fn a_stale_result_is_dropped() {
    let s = setup().await;
    let work = s.add("Heat", Some(1995), &[]).await;
    let found = Metadata { ids: vec![("tmdb".into(), "949".into())], title: "Heat".into(), ..Metadata::default() };
    let read = s.catalog.unmatched_works(s.library, "movie", 0, None, 10).await.unwrap().remove(0);
    assert_eq!(read.id, work);
    let mut changed = read.clone();
    changed.revision += 1;
    assert_eq!(s.catalog.write_match(&changed, "tmdb", &found).await.unwrap(), Written::Stale);

    // A scan gives it an id from a new file's name meanwhile: that's
    // looked up instead.
    assert_eq!(s.add("Heat", Some(1995), &[("imdb", "tt0113277")]).await, work);
    assert_eq!(s.catalog.write_match(&read, "tmdb", &found).await.unwrap(), Written::Stale);
    assert!(!s.catalog.match_failed(&read, "tmdb", Some(&[])).await.unwrap());

    let read = s.catalog.unmatched_works(s.library, "movie", 0, None, 10).await.unwrap().remove(0);
    assert_eq!(s.catalog.write_match(&read, "tmdb", &found).await.unwrap(), Written::Matched);
    assert_eq!(s.catalog.write_match(&read, "tmdb", &found).await.unwrap(), Written::Stale, "matched already");
}

#[tokio::test]
async fn answers_that_cant_be_read_hold_up_only_their_works() {
    let s = setup().await;
    s.add("Bogus One", None, &[("tmdb", "424242")]).await;
    s.add("Bogus Two", None, &[("tmdb", "434343")]).await;
    s.fake.garble("424242");
    s.fake.garble("434343");
    // Every answer in the run unreadable: each work waits, and the run
    // doesn't fail on them, to fail again on every retry.
    let matched = s.run().await;
    assert_eq!((matched.matched, matched.waiting), (0, 2), "{matched:?}");
    s.add("Heat", Some(1995), &[]).await;
    let next = s.run().await;
    assert_eq!(next.matched, 1, "the next work isn't held up: {next:?}");
}
