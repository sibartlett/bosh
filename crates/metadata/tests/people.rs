//! Credits, people, age ratings and matching by hand, with a local
//! stand-in for TMDB and a real catalog.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use catalog::{Catalog, Edit, FileFacts, Guess, NewLibrary, NewLocation, NewPart};
use context::{Context, ManualClock, SeededRandom};
use integrations::{Connections, Registry, Role, SecretKey};
use metadata::Matcher;
use metadata::fix::Fixed;
use metadata_tmdb::Tmdb;
use metadata_tmdb::fake::{FakeMovie, FakePerson, FakeTmdb};
use serde_json::json;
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
}

fn movies() -> Vec<FakeMovie> {
    vec![
        FakeMovie {
            imdb: Some("tt0113277"),
            overview: "A group of professional bank robbers…",
            genres: &["Crime", "Drama"],
            cast: &[(1158, "Al Pacino", "Lt. Vincent Hanna"), (380, "Robert De Niro", "Neil McCauley")],
            crew: &[(638, "Michael Mann", "Director"), (638, "Michael Mann", "Screenplay"), (9, "Grip", "Grip")],
            rating: "R",
            posters: &[("heat-fr.jpg", Some("fr")), ("heat-plain.jpg", None)],
            ..FakeMovie::new(949, "Heat", "1995-12-15")
        },
        FakeMovie {
            cast: &[(380, "Robert De Niro", "Sam")],
            rating: "R",
            ..FakeMovie::new(8195, "Ronin", "1998-09-25")
        },
    ]
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(7)));
    let fake = FakeTmdb::start(KEY, movies()).await;
    fake.add_person(FakePerson {
        id: 380,
        name: "Robert De Niro",
        biography: "An American actor.",
        birthday: "1943-08-17",
        place_of_birth: "New York City",
    });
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
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/movies".into() }],
        })
        .await
        .unwrap();
    let tmdb = connections.registry().get("tmdb").unwrap().clone();
    let info = connections
        .store()
        .create(tmdb.as_ref(), "TMDB", &[Role::MetadataProvider], json!({ "api_key": KEY }))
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
    }
}

impl Setup {
    async fn add(&self, n: i64, title: &str, year: i32) -> Uuid {
        let part = NewPart {
            file: FileFacts {
                path: format!("{title} ({year}).mkv"),
                size: n,
                modified: None,
                version: None,
                fingerprint: Some(vec![u8::try_from(n).unwrap(); 8]),
            },
            position: 0,
        };
        let guess = Guess { kind: "movie", title: title.into(), year: Some(year), ids: Vec::new(), edition: None };
        self.catalog.add_copy(self.location, vec![part], &guess).await.unwrap()
    }

    async fn run(&self) -> metadata::Matched {
        self.matcher.match_library(self.library, || false).await.unwrap()
    }

    async fn person(&self, name: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM people WHERE name = ?1").bind(name).fetch_one(self.db.read()).await.unwrap()
    }
}

#[tokio::test]
async fn a_match_writes_credits_people_and_the_age_rating() {
    let s = setup().await;
    let heat = s.add(1, "Heat", 1995).await;
    let ronin = s.add(2, "Ronin", 1998).await;
    assert_eq!(s.run().await.matched, 2);

    let credits: Vec<(String, String, String)> =
        s.catalog.credits(heat).await.unwrap().into_iter().map(|c| (c.name, c.role, c.character)).collect();
    assert_eq!(
        credits,
        [
            ("Al Pacino".into(), "cast".into(), "Lt. Vincent Hanna".into()),
            ("Robert De Niro".into(), "cast".into(), "Neil McCauley".into()),
            ("Michael Mann".into(), "director".into(), String::new()),
            ("Michael Mann".into(), "writer".into(), String::new()),
        ],
        "a grip isn't among the jobs kept"
    );
    // One person in two works, by their TMDB id.
    let de_niro = s.person("Robert De Niro").await;
    let people: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM people").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(people, 3);
    let works: Vec<Uuid> = s.catalog.person_works(de_niro).await.unwrap().into_iter().map(|w| w.work).collect();
    assert_eq!(works, [ronin, heat], "newest first");

    let facts = s.catalog.work_facts(&[heat]).await.unwrap().remove(&heat).unwrap();
    assert_eq!((facts.content_rating.as_deref(), facts.rating_country.as_deref()), (Some("R"), Some("US")));
    assert_eq!(facts.genres, ["Crime", "Drama"]);

    // Every poster to choose from, by language; TMDB's own first.
    let posters: Vec<(String, Option<String>, bool)> = s
        .catalog
        .artwork_options(heat, &["poster"])
        .await
        .unwrap()
        .into_iter()
        .map(|o| (o.url.unwrap().rsplit('/').next().unwrap().to_owned(), o.language, o.chosen))
        .collect();
    assert_eq!(
        posters,
        [
            ("poster949.jpg".into(), Some("en".into()), true),
            ("heat-fr.jpg".into(), Some("fr".into()), false),
            ("heat-plain.jpg".into(), None, false),
        ]
    );
}

#[tokio::test]
async fn works_matched_before_credits_are_asked_for_once() {
    let s = setup().await;
    let heat = s.add(1, "Heat", 1995).await;
    s.run().await;
    // As a server matched it before credits were kept.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM credits").execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE works SET credits_refreshed = NULL").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    let matched = s.run().await;
    assert_eq!(matched.credited, 1, "{matched:?}");
    assert_eq!(s.catalog.credits(heat).await.unwrap().len(), 4);
    let asked = s.fake.requests();
    assert_eq!(s.run().await.credited, 0);
    assert_eq!(s.fake.requests(), asked, "asked once");
}

#[tokio::test]
async fn a_persons_facts_are_fetched_once_their_page_is_opened() {
    let s = setup().await;
    s.add(1, "Ronin", 1998).await;
    s.run().await;
    let de_niro = s.person("Robert De Niro").await;
    let before = s.catalog.person(de_niro).await.unwrap().unwrap();
    assert_eq!(before.biography, None);

    assert!(metadata::people::fetch_person(&s.catalog, &s.connections, de_niro).await.unwrap());
    let after = s.catalog.person(de_niro).await.unwrap().unwrap();
    assert_eq!(after.biography.as_deref(), Some("An American actor."));
    assert_eq!(after.born.as_deref(), Some("1943-08-17"));
    assert_eq!(after.birthplace.as_deref(), Some("New York City"));

    let asked = s.fake.requests();
    assert!(!metadata::people::fetch_person(&s.catalog, &s.connections, de_niro).await.unwrap());
    assert_eq!(s.fake.requests(), asked, "fetched once");
}

#[tokio::test]
async fn fixing_the_match_replaces_the_providers_values_and_keeps_the_owners() {
    let s = setup().await;
    let work = s.add(1, "Ronin", 1998).await;
    s.run().await;
    let edits = [("summary".to_owned(), Edit::Set(json!("Our own words.")))];
    s.catalog.edit_work(work, &edits).await.unwrap().unwrap();

    let candidates = metadata::fix::candidates(&s.connections, "Heat", Some(1995), "en-US").await.unwrap();
    assert_eq!(candidates[0].id, "949");
    assert_eq!((candidates[0].score, candidates[0].same_title, candidates[0].years_off), (100, true, Some(0)));

    assert_eq!(
        metadata::fix::rematch(&s.catalog, &s.connections, work, "imdb", "tt0113277").await.unwrap(),
        Fixed::Matched
    );
    let facts = s.catalog.work_facts(&[work]).await.unwrap().remove(&work).unwrap();
    assert_eq!(facts.ids, [("imdb".to_owned(), "tt0113277".to_owned()), ("tmdb".to_owned(), "949".to_owned())]);
    assert_eq!(facts.summary.as_deref(), Some("Our own words."), "the owner's edit stays");
    let fields = s.catalog.work_fields(work).await.unwrap().unwrap();
    let summary = fields.iter().find(|f| f.field == "summary").unwrap();
    assert_eq!(
        summary.replaced.as_ref().map(|r| r.value.clone()),
        Some(json!("A group of professional bank robbers…")),
        "the way back is the new match's"
    );
    let title = fields.iter().find(|f| f.field == "title").unwrap();
    assert_eq!(title.value, json!("Heat"));
    assert_eq!(s.catalog.credits(work).await.unwrap().len(), 4, "the new match's credits");
    let manual: bool = sqlx::query_scalar("SELECT work_by_owner FROM copies WHERE work_id = ?1")
        .bind(work)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert!(manual, "never second-guessed after");

    assert_eq!(metadata::fix::rematch(&s.catalog, &s.connections, work, "tmdb", "1").await.unwrap(), Fixed::NotFound);
}

#[tokio::test]
async fn a_match_by_hand_to_a_work_there_already_merges_into_it() {
    let s = setup().await;
    let heat = s.add(1, "Heat", 1995).await;
    let other = s.add(2, "Ronin", 1998).await;
    s.run().await;
    assert_eq!(
        metadata::fix::rematch(&s.catalog, &s.connections, other, "tmdb", "949").await.unwrap(),
        Fixed::Merged { into: heat }
    );
    assert!(s.catalog.work_revision(other).await.unwrap().is_none());
}

#[tokio::test]
async fn edits_stay_through_a_refresh_and_go_back_on_revert() {
    let s = setup().await;
    let work = s.add(1, "Heat", 1995).await;
    s.run().await;
    let edits = [
        ("title".to_owned(), Edit::Set(json!("Heat (Director's Cut)"))),
        ("genres".to_owned(), Edit::Set(json!(["Thriller"]))),
        ("date".to_owned(), Edit::Set(json!("1996-01-01"))),
    ];
    let fields = s.catalog.edit_work(work, &edits).await.unwrap().unwrap();
    let title = fields.iter().find(|f| f.field == "title").unwrap();
    assert_eq!((title.source.as_str(), title.replaced.as_ref().unwrap().value.clone()), ("owner", json!("Heat")));
    let facts = s.catalog.work_facts(&[work]).await.unwrap().remove(&work).unwrap();
    assert_eq!(facts.genres, ["Thriller"]);

    // A refresh keeps them.
    let revision = s.catalog.work_revision(work).await.unwrap().unwrap();
    let movie =
        metadata::provider(&s.connections).await.unwrap().unwrap().movie("949", "en-US").await.unwrap().unwrap();
    s.catalog.write_metadata(work, revision, "tmdb", &metadata::metadata(&movie, "US"), false).await.unwrap();
    let fields = s.catalog.work_fields(work).await.unwrap().unwrap();
    assert_eq!(fields.iter().find(|f| f.field == "title").unwrap().value, json!("Heat (Director's Cut)"));
    let year: i64 =
        sqlx::query_scalar("SELECT year FROM works WHERE id = ?1").bind(work).fetch_one(s.db.read()).await.unwrap();
    assert_eq!(year, 1996, "the date's year");

    let reverted = s.catalog.edit_work(work, &[("title".to_owned(), Edit::Revert)]).await.unwrap().unwrap();
    let title = reverted.iter().find(|f| f.field == "title").unwrap();
    assert_eq!(
        (title.value.clone(), title.source.as_str(), title.replaced.is_none()),
        (json!("Heat"), "provider", true)
    );
    assert!(s.catalog.edit_work(work, &[("runtime".to_owned(), Edit::Revert)]).await.is_err(), "not a field to edit");
}

#[tokio::test]
async fn a_chosen_picture_stays_chosen_until_the_choice_is_cleared() {
    let s = setup().await;
    let work = s.add(1, "Heat", 1995).await;
    s.run().await;
    let options = s.catalog.artwork_options(work, &["poster"]).await.unwrap();
    let french = options.iter().find(|o| o.language.as_deref() == Some("fr")).unwrap().id;
    assert!(s.catalog.choose_artwork(work, "poster", Some(french)).await.unwrap());
    let chosen = |options: Vec<catalog::ArtworkOption>| {
        options.into_iter().filter(|o| o.chosen).map(|o| (o.language, o.by_owner)).collect::<Vec<_>>()
    };
    assert_eq!(chosen(s.catalog.artwork_options(work, &["poster"]).await.unwrap()), [(Some("fr".into()), true)]);

    // A refresh replaces the provider's pictures; the choice stays.
    let revision = s.catalog.work_revision(work).await.unwrap().unwrap();
    let movie =
        metadata::provider(&s.connections).await.unwrap().unwrap().movie("949", "en-US").await.unwrap().unwrap();
    s.catalog.write_metadata(work, revision, "tmdb", &metadata::metadata(&movie, "US"), false).await.unwrap();
    assert_eq!(chosen(s.catalog.artwork_options(work, &["poster"]).await.unwrap()), [(Some("fr".into()), true)]);

    assert!(s.catalog.choose_artwork(work, "poster", None).await.unwrap());
    assert_eq!(chosen(s.catalog.artwork_options(work, &["poster"]).await.unwrap()), [(Some("en".into()), false)]);
    assert!(!s.catalog.choose_artwork(work, "poster", Some(Uuid::from_u128(9))).await.unwrap());
}
