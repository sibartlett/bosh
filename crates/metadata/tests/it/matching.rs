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
            audience: Some((8.3, 7421)),
            ..FakeMovie::new(949, "Heat", "1995-12-15")
        },
        FakeMovie {
            popularity: 2.0,
            collection: Some((7100, "Heat Wave Collection")),
            ..FakeMovie::new(4000, "Heat Wave", "1990-05-01")
        },
        FakeMovie { imdb: Some("tt0087182"), ..FakeMovie::new(841, "Dune", "1984-12-14") },
        FakeMovie { popularity: 80.0, ..FakeMovie::new(438631, "Dune", "2021-09-15") },
        FakeMovie {
            original_title: "Le Fabuleux Destin d'Amélie Poulain",
            collection: Some((7000, "Amélie Collection")),
            audience: None,
            ..FakeMovie::new(194, "Amélie", "2001-04-25")
        },
        // Wish (2023): Disney's, and smaller films of the same title and
        // year, the short one first in TMDB's order.
        FakeMovie { popularity: 5.0, votes: 3, runtime: 12, ..FakeMovie::new(1_136_496, "Wish", "2023-03-01") },
        FakeMovie { popularity: 4.0, votes: 2400, runtime: 95, ..FakeMovie::new(1_022_796, "Wish", "2023-11-13") },
        FakeMovie { popularity: 0.6, votes: 1, runtime: 80, ..FakeMovie::new(1_257_708, "Wish", "2023-06-01") },
        // Beast (2026) has none of its year: two of the same title from
        // 2024, and one from 2016.
        FakeMovie { popularity: 3.0, votes: 300, runtime: 146, ..FakeMovie::new(1_094_473, "The Beast", "2024-02-01") },
        FakeMovie { popularity: 9.0, votes: 900, runtime: 93, ..FakeMovie::new(1_180_221, "Beast", "2024-05-01") },
        FakeMovie { popularity: 1.0, votes: 50, runtime: 101, ..FakeMovie::new(829_402, "Beast", "2016-08-11") },
        // Mirror Lake (2020): seven namesakes of the same year, the most
        // voted last in TMDB's order, past the runners-up kept.
        FakeMovie { popularity: 1.0, votes: 10, runtime: 90, ..FakeMovie::new(9001, "Mirror Lake", "2020-01-01") },
        FakeMovie { popularity: 1.0, votes: 20, runtime: 90, ..FakeMovie::new(9002, "Mirror Lake", "2020-02-01") },
        FakeMovie { popularity: 1.0, votes: 5, runtime: 60, ..FakeMovie::new(9003, "Mirror Lake", "2020-03-01") },
        FakeMovie { popularity: 1.0, votes: 4, runtime: 60, ..FakeMovie::new(9004, "Mirror Lake", "2020-04-01") },
        FakeMovie { popularity: 1.0, votes: 3, runtime: 60, ..FakeMovie::new(9005, "Mirror Lake", "2020-05-01") },
        FakeMovie { popularity: 1.0, votes: 2, runtime: 60, ..FakeMovie::new(9006, "Mirror Lake", "2020-06-01") },
        FakeMovie { popularity: 1.0, votes: 1000, runtime: 120, ..FakeMovie::new(9007, "Mirror Lake", "2020-07-01") },
    ]
}

/// A catalog with a movie library, and TMDB standing in, without a
/// connection to it yet.
async fn bare() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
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
            episode: None,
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
    // The language it was made in, for "The original language" audio.
    let made_in = s.catalog.work_to_play(&catalog::Access::everything(), work).await.unwrap().unwrap();
    assert_eq!(made_in.original_language.as_deref(), Some("en"));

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

/// A work's audience rating, its votes and the provider they're from.
async fn audience_of(s: &Setup, work: Uuid) -> (Option<f64>, Option<i64>, Option<String>) {
    sqlx::query_as(
        "SELECT audience_rating, audience_votes, json_extract(details, '$.audience_provider') FROM works WHERE id = ?",
    )
    .bind(work)
    .fetch_one(s.db.read())
    .await
    .unwrap()
}

#[tokio::test]
async fn a_match_keeps_the_providers_audience_rating_and_says_whose_it_is() {
    let s = setup().await;
    let heat = s.add("heat", Some(1995), &[]).await;
    // TMDB's 0 from no one is no rating.
    let amelie = s.add("Amélie", Some(2001), &[]).await;
    assert_eq!(s.run().await.matched, 2);
    assert_eq!(audience_of(&s, heat).await, (Some(8.3), Some(7421), Some("tmdb".into())));
    assert_eq!(audience_of(&s, amelie).await, (None, None, None));
    // As a work's page reads them.
    let page = s.catalog.page_facts(heat).await.unwrap().unwrap();
    assert_eq!(
        (page.audience_rating, page.audience_votes, page.audience_provider.as_deref()),
        (Some(8.3), Some(7421), Some("tmdb"))
    );
    let page = s.catalog.page_facts(amelie).await.unwrap().unwrap();
    assert_eq!((page.audience_rating, page.audience_votes, page.audience_provider), (None, None, None));
}

/// The probe has tried `work`'s files, and couldn't read how long they are.
async fn probe_tried(s: &Setup, work: Uuid) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "UPDATE files SET probe_tries = 1 WHERE id IN
           (SELECT p.file_id FROM copies c JOIN copy_parts p ON p.copy_id = c.id WHERE c.work_id = ?1)",
    )
    .bind(work)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// The work's TMDB id, if it has one.
async fn tmdb_of(s: &Setup, work: Uuid) -> Option<String> {
    let facts = s.catalog.work_facts(&[work]).await.unwrap().remove(&work)?;
    facts.ids.into_iter().find(|(p, _)| p == "tmdb").map(|(_, id)| id)
}

#[tokio::test]
async fn namesakes_of_the_same_year_are_taken_by_votes_and_marked_a_close_call() {
    let s = setup().await;
    let wish = s.add("Wish", Some(2023), &[]).await;
    probe_tried(&s, wish).await;
    let matched = s.run().await;
    assert_eq!((matched.matched, matched.waiting), (1, 0), "{matched:?}");
    assert_eq!(tmdb_of(&s, wish).await.as_deref(), Some("1022796"), "Disney's, the most voted");
    assert_eq!(s.catalog.waiting_works(None).await.unwrap().total, 0, "not waiting");

    let calls = s.catalog.close_calls(None).await.unwrap();
    assert_eq!(calls.total, 1);
    let call = &calls.items[0];
    assert_eq!((call.work, call.call.settled.as_str()), (wish, "votes"));
    assert_eq!((call.call.chosen.id.as_str(), call.call.chosen.votes), ("1022796", Some(2400)));
    let mut runners_up: Vec<&str> = call.call.runners_up.iter().map(|c| c.id.as_str()).collect();
    runners_up.sort_unstable();
    assert_eq!(runners_up, ["1136496", "1257708"]);
    assert_eq!(call.path.as_deref(), Some("Wish 1.mkv"));

    assert!(call.copy.is_some(), "a movie's is its copy's");
    assert_eq!(s.catalog.close_call_of(call.id).await.unwrap().map(|of| of.work), Some(wish));

    // The owner says it's right: it's off the list, and stays matched.
    assert_eq!(s.catalog.close_call_right(call.id).await.unwrap(), Some(vec![s.library]));
    assert_eq!(s.catalog.close_call_right(call.id).await.unwrap(), None);
    let by_owner: Vec<bool> = sqlx::query_scalar("SELECT work_by_owner FROM copies WHERE work_id = ?")
        .bind(wish)
        .fetch_all(s.db.read())
        .await
        .unwrap();
    assert_eq!(by_owner, [true], "the owner's choice now");
    assert_eq!(s.catalog.close_calls(None).await.unwrap().total, 0);
    assert_eq!(tmdb_of(&s, wish).await.as_deref(), Some("1022796"));
}

#[tokio::test]
async fn the_runtime_breaks_a_tie_when_the_copy_is_probed() {
    let s = setup().await;
    let wish = s.add("Wish", Some(2023), &[]).await;
    // Its file probed: 13 minutes, the short film's length.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET duration = ?2 WHERE work_id = ?1")
        .bind(wish)
        .bind(13 * 60_000_i64)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.run().await.matched, 1);
    assert_eq!(tmdb_of(&s, wish).await.as_deref(), Some("1136496"));
    let calls = s.catalog.close_calls(None).await.unwrap();
    assert_eq!(calls.items[0].call.settled, "runtime");
    assert_eq!(calls.items[0].call.chosen.runtime, Some(12));
    // Each tied one was asked for its own details alone, for its runtime;
    // the one taken was asked for whole after, once.
    for tied in ["1136496", "1022796", "1257708"] {
        let asked = s.fake.queries(&format!("/3/movie/{tied}"));
        assert_eq!(asked.first().map(String::as_str), Some("language=en-US"), "{tied}: {asked:?}");
        assert!(!s.fake.paths().contains(&format!("/3/movie/{tied}/images")), "{tied}: no logos asked for");
    }
    let taken = s.fake.queries("/3/movie/1136496");
    assert_eq!(taken.len(), 2, "{taken:?}");
    assert!(taken[1].contains("append_to_response=credits"), "{taken:?}");

    // Fixing the match settles the close call.
    let revision = s.catalog.work_revision(wish).await.unwrap().unwrap();
    let found = Metadata { ids: vec![("tmdb".into(), "1022796".into())], title: "Wish".into(), ..Metadata::default() };
    assert_eq!(s.catalog.write_metadata(wish, revision, "tmdb", &found, true).await.unwrap(), Written::Matched);
    assert_eq!(s.catalog.close_calls(None).await.unwrap().total, 0);
}

#[tokio::test]
async fn a_tie_waits_for_the_probe_for_a_while() {
    let s = setup().await;
    let wish = s.add("Wish", Some(2023), &[]).await;
    let matched = s.run().await;
    assert_eq!((matched.held, matched.matched, matched.waiting), (1, 0, 0), "{matched:?}");
    assert_eq!(s.catalog.waiting_works(None).await.unwrap().total, 0, "not left waiting either");
    let asked = s.fake.requests();
    assert_eq!(s.run().await.held, 1);
    assert_eq!(s.fake.requests(), asked, "held, it isn't searched for again");
    // Probed meanwhile: the runtime settles it.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET duration = ?2 WHERE work_id = ?1")
        .bind(wish)
        .bind(13 * 60_000_i64)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.run().await.matched, 1);
    assert_eq!(tmdb_of(&s, wish).await.as_deref(), Some("1136496"));

    // A probe that never comes is waited for only so long.
    let other = s.add("Wish", Some(2023), &[]).await;
    assert_eq!(s.run().await.held, 1);
    s.clock.advance(metadata::WAIT_FOR_PROBE);
    let matched = s.run().await;
    assert_eq!((matched.held, matched.matched), (0, 1), "{matched:?}");
    assert_eq!(tmdb_of(&s, other).await.as_deref(), Some("1022796"), "by votes, then");
}

#[tokio::test]
async fn a_tie_waits_less_while_probing_is_behind() {
    let s = setup().await;
    // The location's first scan is done, and nothing else waits for the
    // probe: the whole wait.
    s.catalog.set_scanned(s.location, 1).await.unwrap();
    let wish = s.add("Wish", Some(2023), &[]).await;
    assert_eq!(s.run().await.held, 1);
    s.clock.advance(metadata::WAIT_FOR_PROBE_BEHIND);
    assert_eq!(s.run().await.held, 1, "still held: probing isn't behind");

    // Its first scan isn't done (a location added): the shorter wait.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE locations SET scanned_at = NULL").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let matched = s.run().await;
    assert_eq!((matched.held, matched.matched), (0, 1), "{matched:?}");
    assert_eq!(tmdb_of(&s, wish).await.as_deref(), Some("1022796"), "by votes, for now");
}

#[tokio::test]
async fn a_close_call_settled_by_votes_is_decided_again_once_the_runtime_comes() {
    let s = setup().await;
    let disneys = s.add("Wish", Some(2023), &[]).await;
    assert_eq!(s.run().await.held, 1);
    // The probe comes after the wait: votes settle it, for now.
    s.clock.advance(metadata::WAIT_FOR_PROBE);
    assert_eq!(s.run().await.matched, 1);
    assert_eq!(tmdb_of(&s, disneys).await.as_deref(), Some("1022796"));
    let calls = s.catalog.close_calls(None).await.unwrap();
    assert_eq!((calls.total, calls.items[0].call.settled.as_str()), (1, "votes"));
    let asked = s.fake.requests();
    assert_eq!(s.run().await, Matched::default(), "not before the probe has read it");
    assert_eq!(s.fake.requests(), asked);

    // Its file is the short film's length: it's that one, as it would have
    // been with the runtime known.
    probed(&s, disneys, 13).await;
    let matched = s.run().await;
    assert_eq!((matched.matched, matched.revisited), (1, 1), "{matched:?}");
    assert_eq!(tmdb_of(&s, disneys).await.as_deref(), Some("1136496"));
    let facts = s.catalog.work_facts(&[disneys]).await.unwrap().remove(&disneys).unwrap();
    assert_eq!(facts.ids, vec![("tmdb".into(), "1136496".into())], "the ids are the new one's alone");
    let calls = s.catalog.close_calls(None).await.unwrap();
    let call = &calls.items[0].call;
    assert_eq!(
        (call.settled.as_str(), call.chosen.id.as_str(), call.chosen.runtime_agrees),
        ("runtime", "1136496", Some(true))
    );
    let ruled_out = call.runners_up.iter().find(|c| c.id == "1022796").unwrap();
    assert_eq!(
        (ruled_out.runtime, ruled_out.runtime_agrees, ruled_out.ruled_out),
        (Some(95), Some(false), true),
        "ruled out by its runtime"
    );

    // Decided once: not again.
    let asked = s.fake.requests();
    assert_eq!(s.run().await, Matched::default());
    assert_eq!(s.fake.requests(), asked);
}

#[tokio::test]
async fn a_close_call_into_a_work_matched_already_is_kept_for_its_copy_and_left_to_the_owner() {
    let s = setup().await;
    let disneys = s.add("Wish", Some(2023), &[("tmdb", "1022796")]).await;
    assert_eq!(s.run().await.matched, 1, "by the id in its name");
    let other = s.add("Wish", Some(2023), &[]).await;
    assert_ne!(other, disneys);
    assert_eq!(s.run().await.held, 1);
    s.clock.advance(metadata::WAIT_FOR_PROBE);
    assert_eq!(s.run().await.merged, 1, "the same movie by votes, for now");
    let copy: Uuid = sqlx::query_scalar(
        "SELECT p.copy_id FROM copy_parts p JOIN files f ON f.id = p.file_id WHERE f.path = 'Wish 2.mkv'",
    )
    .fetch_one(s.db.read())
    .await
    .unwrap();
    let calls = s.catalog.close_calls(None).await.unwrap();
    assert_eq!(calls.total, 1, "kept, though it went into a work matched already");
    let call = &calls.items[0];
    assert_eq!((call.work, call.copy, call.path.as_deref()), (disneys, Some(copy), Some("Wish 2.mkv")));
    assert_eq!(call.call.settled, "votes");

    // Its runtime is the short film's, but the work's other copy is
    // Disney's for sure: it's not decided again, and waits for the owner.
    probed(&s, disneys, 13).await;
    let matched = s.run().await;
    assert_eq!((matched.matched, matched.revisited), (0, 0), "{matched:?}");
    assert_eq!(tmdb_of(&s, disneys).await.as_deref(), Some("1022796"));
    assert_eq!(s.catalog.close_calls(None).await.unwrap().total, 1);
}

#[tokio::test]
async fn a_close_call_waiting_for_the_runtime_isnt_decided_again_once_another_goes_into_its_work() {
    let s = setup().await;
    let wish = s.add("Wish", Some(2023), &[]).await;
    assert_eq!(s.run().await.held, 1);
    s.clock.advance(metadata::WAIT_FOR_PROBE);
    assert_eq!(s.run().await.matched, 1, "by votes, to decide again");
    let other = s.add("Wish", Some(2023), &[]).await;
    assert_ne!(other, wish);
    assert_eq!(s.run().await.held, 1);
    s.clock.advance(metadata::WAIT_FOR_PROBE);
    assert_eq!(s.run().await.merged, 1);
    assert_eq!(s.catalog.close_calls(None).await.unwrap().total, 2, "one for each copy");

    // Its runtime is the short film's, but the work isn't its copy's alone.
    probed(&s, wish, 13).await;
    let matched = s.run().await;
    assert_eq!((matched.matched, matched.revisited), (0, 0), "{matched:?}");
    assert_eq!(tmdb_of(&s, wish).await.as_deref(), Some("1022796"), "left for the owner");
    let waiting: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM match_close_calls WHERE revisit = 1")
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(waiting, 0, "none waits to be decided again");
}

#[tokio::test]
async fn a_close_call_the_runtime_agrees_with_stays_and_says_so() {
    let s = setup().await;
    let wish = s.add("Wish", Some(2023), &[]).await;
    assert_eq!(s.run().await.held, 1);
    s.clock.advance(metadata::WAIT_FOR_PROBE);
    assert_eq!(s.run().await.matched, 1);
    probed(&s, wish, 94).await;
    let matched = s.run().await;
    assert_eq!((matched.matched, matched.revisited), (0, 1), "{matched:?}");
    assert_eq!(tmdb_of(&s, wish).await.as_deref(), Some("1022796"));
    let calls = s.catalog.close_calls(None).await.unwrap();
    assert_eq!(calls.items[0].call.settled, "runtime", "settled by its runtime now");

    // One the owner says is right before the probe comes isn't decided again.
    let other = s.add("Beast", Some(2026), &[]).await;
    assert_eq!(s.run().await.held, 1);
    s.clock.advance(metadata::WAIT_FOR_PROBE);
    assert_eq!(s.run().await.matched, 1);
    assert_eq!(tmdb_of(&s, other).await.as_deref(), Some("1180221"));
    let call = s.catalog.close_calls(None).await.unwrap().items.into_iter().find(|c| c.work == other).unwrap();
    assert!(s.catalog.close_call_right(call.id).await.unwrap().is_some());
    probed(&s, other, 146).await;
    assert_eq!(s.run().await, Matched::default());
    assert_eq!(tmdb_of(&s, other).await.as_deref(), Some("1180221"), "the owner's say stays");
}

#[tokio::test]
async fn a_close_call_no_runtime_agrees_with_stays_with_what_was_learned() {
    let s = setup().await;
    let beast = s.add("Beast", Some(2026), &[]).await;
    let placed = s.add("Wish", Some(2023), &[]).await;
    assert_eq!(s.run().await.held, 2);
    s.clock.advance(metadata::WAIT_FOR_PROBE);
    assert_eq!(s.run().await.matched, 2);
    // A copy the owner placed in the other: its choice stays.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET work_by_owner = 1 WHERE work_id = ?1").bind(placed).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    probed(&s, placed, 13).await;
    // Longer than any of them: the runtime takes none.
    probed(&s, beast, 200).await;
    let matched = s.run().await;
    assert_eq!((matched.matched, matched.revisited), (0, 1), "{matched:?}");
    assert_eq!(tmdb_of(&s, beast).await.as_deref(), Some("1180221"), "it stays");
    assert_eq!(tmdb_of(&s, placed).await.as_deref(), Some("1022796"), "the owner's placing stays");
    let calls = s.catalog.close_calls(None).await.unwrap();
    let call = &calls.items.iter().find(|c| c.work == beast).unwrap().call;
    assert_eq!(call.settled, "votes");
    assert_eq!((call.chosen.runtime, call.chosen.runtime_agrees), (Some(93), Some(false)), "what was learned is kept");
    assert!(call.runners_up.iter().all(|c| !c.ruled_out), "the votes still settled it: none is said to be ruled out");
    let asked = s.fake.requests();
    assert_eq!(s.run().await, Matched::default(), "and it isn't decided again");
    assert_eq!(s.fake.requests(), asked);
}

#[tokio::test]
async fn a_match_past_the_runners_up_kept_is_ruled_out_by_the_runtime_all_the_same() {
    let s = setup().await;
    let lake = s.add("Mirror Lake", Some(2020), &[]).await;
    assert_eq!(s.run().await.held, 1);
    s.clock.advance(metadata::WAIT_FOR_PROBE);
    assert_eq!(s.run().await.matched, 1);
    assert_eq!(tmdb_of(&s, lake).await.as_deref(), Some("9007"), "by votes, for now");
    // Two namesakes have the copy's runtime, and the one matched hasn't:
    // the most voted of the two is taken over it, though it's past the
    // runtimes asked for first and the runners-up kept.
    probed(&s, lake, 90).await;
    let matched = s.run().await;
    assert_eq!((matched.matched, matched.revisited), (1, 1), "{matched:?}");
    assert_eq!(tmdb_of(&s, lake).await.as_deref(), Some("9002"));
    let calls = s.catalog.close_calls(None).await.unwrap();
    assert_eq!(calls.items[0].call.settled, "votes", "of those whose runtime agrees");
}

/// Gives the work's copies a duration, as the probe would.
async fn probed(s: &Setup, work: Uuid, minutes: i64) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET duration = ?2 WHERE work_id = ?1")
        .bind(work)
        .bind(minutes * 60_000)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn the_title_alone_takes_one_a_few_years_off_as_a_close_call() {
    let s = setup().await;
    let beast = s.add("Beast", Some(2026), &[]).await;
    probe_tried(&s, beast).await;
    let matched = s.run().await;
    assert_eq!((matched.matched, matched.waiting), (1, 0), "{matched:?}");
    assert_eq!(tmdb_of(&s, beast).await.as_deref(), Some("1180221"), "of the two from 2024, the most voted");
    let calls = s.catalog.close_calls(None).await.unwrap();
    let call = &calls.items[0].call;
    assert_eq!(call.settled, "votes");
    let off: Vec<(&str, Option<i64>)> = call.chosen.reasons.iter().map(|r| (r.kind.as_str(), r.years_off)).collect();
    assert_eq!(off, [("title_same", None), ("year_off", Some(2))], "it says how far off its year is");
    let mut runners_up: Vec<&str> = call.runners_up.iter().map(|c| c.id.as_str()).collect();
    runners_up.sort_unstable();
    assert_eq!(runners_up, ["1094473", "829402"], "the others of the same title");
}

#[tokio::test]
async fn the_title_alone_goes_by_the_runtime_where_the_copy_is_probed() {
    let s = setup().await;
    let beast = s.add("Beast", Some(2026), &[]).await;
    probed(&s, beast, 145).await;
    assert_eq!(s.run().await.matched, 1);
    assert_eq!(tmdb_of(&s, beast).await.as_deref(), Some("1094473"), "The Beast's 146 minutes");
    assert_eq!(s.catalog.close_calls(None).await.unwrap().items[0].call.settled, "runtime");

    // One far off is taken when its runtime agrees.
    let older = s.add("Beast", Some(2006), &[]).await;
    probed(&s, older, 100).await;
    assert_eq!(s.run().await.matched, 1);
    assert_eq!(tmdb_of(&s, older).await.as_deref(), Some("829402"), "ten years off, but 101 minutes");
}

#[tokio::test]
async fn the_title_alone_doesnt_take_one_far_off_or_without_a_year() {
    let s = setup().await;
    let far = s.add("Beast", Some(2008), &[]).await;
    let none = s.add("Beast", None, &[]).await;
    probe_tried(&s, far).await;
    probe_tried(&s, none).await;
    let matched = s.run().await;
    assert_eq!((matched.matched, matched.waiting), (0, 2), "{matched:?}");
    assert_eq!(s.catalog.close_calls(None).await.unwrap().total, 0);
}

#[tokio::test]
async fn the_title_alone_waits_for_the_probe() {
    let s = setup().await;
    s.add("Beast", Some(2026), &[]).await;
    assert_eq!(s.run().await.held, 1);
}

#[tokio::test]
async fn a_clear_lead_isnt_a_close_call() {
    let s = setup().await;
    s.add("heat", Some(1995), &[]).await;
    assert_eq!(s.run().await.matched, 1);
    assert_eq!(s.catalog.close_calls(None).await.unwrap().total, 0);
}

#[tokio::test]
async fn works_waiting_are_decided_again_with_the_rules_of_the_day() {
    let s = setup().await;
    let wish = s.add("Wish", Some(2023), &[]).await;
    probe_tried(&s, wish).await;
    // As the old rules left it: waiting, tried a moment ago.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO match_attempts (work_id, tried, provider) VALUES (?1, ?2, 'tmdb')")
        .bind(wish)
        .bind(1_795_000_000_000_i64)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.run().await, Matched::default(), "not asked again at once");
    s.clock.advance(TRY_AGAIN_AFTER + Duration::from_secs(1));
    assert_eq!(s.run().await.matched, 1, "the weekly try decides it again");
    assert_eq!(tmdb_of(&s, wish).await.as_deref(), Some("1022796"));
    assert_eq!(s.catalog.close_calls(None).await.unwrap().total, 1);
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
    probe_tried(&s, dune).await;
    let matched = s.run().await;
    assert_eq!((matched.matched, matched.waiting), (0, 1), "{matched:?}");
    assert_eq!(s.works().await, vec![("Dune".into(), None, "unidentified".into())]);
    assert_eq!(s.catalog.close_calls(None).await.unwrap().total, 0, "nor taken as a close call");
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
    probe_tried(&s, dune).await;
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

#[tokio::test]
async fn a_box_sets_parts_and_pictures_are_read_once_its_film_is_matched() {
    let s = setup().await;
    s.fake.add_collection_part(7000, 7001, "Amélie Again", "2009-01-01");
    let amelie = s.add("Amélie", Some(2001), &[]).await;
    let matched = s.run().await;
    assert_eq!(matched.box_sets, 1, "{matched:?}");
    let sets = s.catalog.box_sets_seen(&catalog::Access::everything(), false, 1, None).await.unwrap();
    assert_eq!(sets.len(), 1);
    let set = &sets[0];
    assert_eq!(set.set.name, "Amélie Collection", "as TMDB names it");
    assert_eq!(set.set.summary.as_deref(), Some("All of Amélie Collection."));
    assert_eq!(
        set.parts,
        vec![
            catalog::BoxSetPart::Here(amelie),
            catalog::BoxSetPart::Missing { id: "7001".into(), title: "Amélie Again".into(), year: Some(2009) },
        ]
    );
    // Its poster with the films' posters, its backdrop next; nothing of
    // the film it doesn't have.
    let tiers: Vec<(String, i64)> = sqlx::query_as(
        "SELECT kind, fetch_tier FROM artwork WHERE box_set_id IS NOT NULL AND chosen = 1 ORDER BY fetch_tier",
    )
    .fetch_all(s.db.read())
    .await
    .unwrap();
    assert_eq!(tiers, [("poster".into(), 0), ("backdrop".into(), 1)]);
    let asked = s.fake.requests();
    s.run().await;
    assert_eq!(s.fake.requests(), asked, "read once until its films change");
}

/// A library refresh queued as if it had stopped after `last`, the library's
/// last film: its run has only the box sets, all to be read again.
async fn refresh_of_box_sets(s: &Setup, last: Uuid, class: jobs::Class) -> jobs::Jobs {
    let context = Context::new(s.clock.clone(), Arc::new(SeededRandom::new(3)));
    let refresher = metadata::Refresher::new(s.catalog.clone(), s.connections.clone());
    let jobs = jobs::Jobs::builder(context, s.db.clone()).handler(refresher).build();
    jobs.queue(metadata::REFRESH, &s.library.to_string(), class, false).await.unwrap();
    let stopped = metadata::Refreshed { last: Some(last), asked_in: "en-US US".into(), ..Default::default() };
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE box_sets SET stale = 1").execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE jobs SET checkpoint = ?1").bind(stopped.checkpoint()).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    jobs
}

/// `kind`'s runs, the oldest first, once there are `count`.
async fn runs_of(jobs: &jobs::Jobs, kind: &str, count: usize) -> Vec<jobs::Run> {
    let filter = jobs::RunFilter { kind: Some(kind.into()), ..Default::default() };
    for _ in 0..1_000 {
        let mut runs = jobs.runs(&filter, 10).await.unwrap();
        if runs.len() >= count {
            runs.sort_by_key(|r| r.id);
            return runs;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{kind} never ran {count} times");
}

/// A refresh that stopped after the library's last film goes on to the box
/// sets alone: its run says they were read again, not that nothing was.
#[tokio::test]
async fn a_refresh_that_only_read_box_sets_again_says_so() {
    let s = setup().await;
    let amelie = s.add("Amélie", Some(2001), &[]).await;
    s.run().await;
    let jobs = refresh_of_box_sets(&s, amelie, jobs::Class::Upkeep).await;
    let runs = runs_of(&jobs, metadata::REFRESH, 1).await;
    let said: Vec<_> = runs.iter().map(|r| (r.outcome, r.done, r.summary.as_deref())).collect();
    assert_eq!(said, [(jobs::Outcome::Finished, 0, Some("1 box set read again"))], "{runs:?}");
}

/// One asked to stop between two box sets is kept as stopped, with the one
/// it read, and goes on to the other.
#[tokio::test]
async fn a_refresh_stopped_at_its_box_sets_is_kept_as_stopped_and_goes_on() {
    let s = setup().await;
    let films = [s.add("Amélie", Some(2001), &[]).await, s.add("Heat Wave", Some(1990), &[]).await];
    assert_eq!(s.run().await.box_sets, 2);
    let mut held = s.fake.hold("collection/");
    // Idle work, which stops as soon as something plays.
    let jobs = refresh_of_box_sets(&s, films.into_iter().max().unwrap(), jobs::Class::Idle).await;
    jobs.quiet_hours(true);
    held.asked().await;
    jobs.playing(true);
    held.go();
    let run = runs_of(&jobs, metadata::REFRESH, 1).await.remove(0);
    assert_eq!((run.outcome, run.stopped_for), (jobs::Outcome::Stopped, Some(jobs::StopWhy::Playback)), "{run:?}");
    assert_eq!((run.done, run.summary.as_deref()), (0, Some("1 box set read again")));

    jobs.playing(false);
    s.clock.advance(Duration::from_secs(120));
    jobs.wake();
    let run = runs_of(&jobs, metadata::REFRESH, 2).await.remove(1);
    assert_eq!((run.outcome, run.summary.as_deref()), (jobs::Outcome::Finished, Some("1 box set read again")));
    let left: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM box_sets WHERE stale > 0").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(left, 0, "each read once");
}

/// Matching reads box sets the same way, and stops the same way.
#[tokio::test]
async fn matching_stopped_at_its_box_sets_says_it_stopped() {
    let s = setup().await;
    s.add("Amélie", Some(2001), &[]).await;
    s.add("Heat Wave", Some(1990), &[]).await;
    let box_sets_asked = || s.fake.paths().iter().filter(|p| p.contains("/collection/")).count();
    let matched = s.matcher.match_library(s.library, || box_sets_asked() > 0).await.unwrap();
    assert_eq!((matched.matched, matched.box_sets, matched.stopped), (2, 1, true), "{matched:?}");
    let matched = s.run().await;
    assert_eq!((matched.box_sets, matched.stopped), (1, false), "{matched:?}");
}

#[tokio::test]
async fn pictures_are_queued_as_each_batch_is_matched() {
    // Fetching pictures is queued once a batch is written, not only when
    // the whole run ends: a run that fails after it leaves it queued.
    let s = setup().await;
    s.add("Heat", Some(1995), &[("tmdb", "949")]).await;
    s.add("Heat Wave", Some(1990), &[("tmdb", "4000")]).await;
    s.fake.fail("4000");
    let context = Context::new(s.clock.clone(), Arc::new(SeededRandom::new(3)));
    let jobs = jobs::Jobs::builder(context, s.db.clone()).handler(s.matcher.clone()).build();
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    let mut queued = jobs.changes(metadata::FETCH);
    metadata::queue(&jobs, s.library, jobs::Class::New).await.unwrap();
    let change = tokio::time::timeout(Duration::from_secs(60), queued.recv()).await.unwrap().unwrap();
    assert_eq!(change.subject, "");
    let works = s.works().await;
    assert!(works.iter().any(|(title, _, origin)| title == "Heat" && origin == "provider"), "{works:?}");
}

/// What `work` is related to, as kept: (list, position, TMDB id).
async fn related_of(s: &Setup, work: Uuid) -> Vec<(String, i64, String)> {
    sqlx::query_as("SELECT list, position, value FROM work_related WHERE work_id = ? ORDER BY list, position")
        .bind(work)
        .fetch_all(s.db.read())
        .await
        .unwrap()
}

async fn like(s: &Setup, work: Uuid) -> Vec<String> {
    let like =
        s.catalog.works_like(&catalog::Access::everything(), work, 20, catalog::BoxSetFilms::First).await.unwrap();
    like.into_iter().map(|w| w.title).collect()
}

#[tokio::test]
async fn tmdbs_related_titles_come_with_a_match_and_are_asked_for_where_an_answer_left_them_out() {
    let s = setup().await;
    s.fake.set_related("movie", 949, &[841, 1], &[194]);
    let heat = s.add("heat", Some(1995), &[]).await;
    s.add("dune", Some(1984), &[]).await;
    s.run().await;
    let kept = |list: &str, position, id: &str| (list.to_owned(), position, id.to_owned());
    assert_eq!(
        related_of(&s, heat).await,
        [kept("recommended", 0, "841"), kept("recommended", 1, "1"), kept("similar", 0, "194")],
        "appended to the call that matched it, in TMDB's order",
    );
    assert!(s.fake.paths().iter().all(|path| !path.contains("recommendations")), "no call of their own");
    assert_eq!(like(&s, heat).await, ["Dune"], "of those TMDB relates it to, the one here");

    // Left out of the answer: the next run asks for them, a call
    // a work, and once only.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM work_related").execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE works SET related_fetched = NULL").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.fake.set_related("movie", 949, &[194, 841], &[]);
    let asked = s.fake.requests();
    let matched = s.run().await;
    assert_eq!(matched.related, 2, "{matched:?}");
    assert_eq!(s.fake.requests() - asked, 2);
    assert_eq!(related_of(&s, heat).await, [kept("recommended", 0, "194"), kept("recommended", 1, "841")]);
    let asked = s.fake.requests();
    assert_eq!(s.run().await.related, 0);
    assert_eq!(s.fake.requests(), asked, "nothing asked again");

    // A title TMDB relates it to that's added later takes its place,
    // without asking for Heat's again.
    s.add("Amélie", Some(2001), &[]).await;
    s.run().await;
    assert_eq!(like(&s, heat).await, ["Amélie", "Dune"]);
    let heats = s.fake.paths().iter().filter(|path| *path == "/3/movie/949").count();
    assert_eq!(heats, 2, "once when matched, once for its lists");
}

#[tokio::test]
async fn the_backfill_keeps_lists_written_meanwhile_and_a_failure_ends_only_it() {
    let s = setup().await;
    let heat = s.add("heat", Some(1995), &[]).await;
    s.run().await;
    let forget = || async {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query("DELETE FROM work_related").execute(&mut *tx).await.unwrap();
        sqlx::query("UPDATE works SET related_fetched = NULL").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    forget().await;

    // Asked about as 949, then matched to another film meanwhile: what
    // that match wrote stays.
    let asked = s.catalog.works_without_related(s.library, "tmdb", None, 10).await.unwrap();
    assert_eq!(asked.len(), 1);
    let found = catalog::Related { recommended: vec!["841".into()], similar: Vec::new(), titles: Vec::new() };
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE work_ids SET value = '4000' WHERE work_id = ?1 AND provider = 'tmdb'")
        .bind(heat)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.catalog.write_related_asked("tmdb", &[(asked[0].clone(), found.clone())]).await.unwrap(), 0);
    assert!(related_of(&s, heat).await.is_empty(), "not another film's lists");
    // Already written by a match meanwhile: kept too.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE work_ids SET value = '949' WHERE work_id = ?1 AND provider = 'tmdb'")
        .bind(heat)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE works SET related_fetched = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.catalog.write_related_asked("tmdb", &[(asked[0].clone(), found)]).await.unwrap(), 0);

    // TMDB failing ends the backfill, not the run; the next asks again.
    forget().await;
    s.fake.fail("949");
    let matched = s.matcher.match_library(s.library, || false).await.unwrap();
    assert_eq!(matched.related, 0, "{matched:?}");
    assert_eq!(s.catalog.works_without_related(s.library, "tmdb", None, 10).await.unwrap().len(), 1);
}

#[tokio::test]
async fn opening_one_title_leaves_the_rest_of_the_library_waiting() {
    let s = setup().await;
    let heat = s.add("Heat", Some(1995), &[("tmdb", "949")]).await;
    s.add("Heat Wave", Some(1990), &[("tmdb", "4000")]).await;
    let context = Context::new(s.clock.clone(), Arc::new(SeededRandom::new(3)));
    let jobs = jobs::Jobs::builder(context, s.db.clone()).handler(s.matcher.clone()).build();
    let mut changed = s.matcher.changes();
    jobs.queue(metadata::MATCH, &format!("{}/{heat}", s.library), jobs::Class::Waiting, false).await.unwrap();
    tokio::spawn(async move { jobs.run().await.unwrap() });
    tokio::time::timeout(Duration::from_secs(30), changed.recv()).await.unwrap().unwrap();
    let works = s.works().await;
    assert!(works.iter().any(|(title, _, origin)| title == "Heat" && origin == "provider"), "{works:?}");
    assert!(works.iter().any(|(title, _, origin)| title == "Heat Wave" && origin == "unidentified"), "{works:?}");
}
