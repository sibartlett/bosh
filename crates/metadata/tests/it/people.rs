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
            titles: &[("fr", "Heat, la traque")],
            ..FakeMovie::new(949, "Heat", "1995-12-15")
        },
        FakeMovie {
            cast: &[(380, "Robert De Niro", "Sam")],
            rating: "R",
            ..FakeMovie::new(8195, "Ronin", "1998-09-25")
        },
        FakeMovie {
            cast: &[(8691, "Zoë Saldaña", "Neytiri"), (65731, "Sam Worthington", "Jake Sully")],
            ..FakeMovie::new(19995, "Avatar", "2009-12-18")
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
        let guess = Guess {
            kind: "movie",
            title: title.into(),
            year: Some(year),
            ids: Vec::new(),
            edition: None,
            episode: None,
        };
        self.catalog.add_copy(self.location, vec![part], &guess).await.unwrap()
    }

    async fn run(&self) -> metadata::Matched {
        self.matcher.match_library(self.library, || false).await.unwrap()
    }

    /// Writes what TMDB says of `work` now, as a refresh does, changed by `change`.
    async fn refresh(&self, work: Uuid, id: &str, change: impl FnOnce(&mut catalog::Metadata)) -> catalog::Written {
        let revision = self.catalog.work_revision(work).await.unwrap().unwrap();
        let movie =
            metadata::provider(&self.connections).await.unwrap().unwrap().movie(id, "en-US").await.unwrap().unwrap();
        let mut found = metadata::metadata(&movie, "US");
        change(&mut found);
        self.catalog.write_metadata(work, revision, "tmdb", &found, false).await.unwrap()
    }

    async fn sql(&self, statement: &'static str, work: Uuid) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(statement).bind(work).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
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
    let works: Vec<Uuid> = s
        .catalog
        .person_works(&catalog::Access::everything(), de_niro)
        .await
        .unwrap()
        .into_iter()
        .map(|w| w.work)
        .collect();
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
async fn credits_are_caught_up_in_the_language_the_works_text_is_in() {
    let s = setup().await;
    let heat = s.add(1, "Heat", 1995).await;
    s.run().await;
    // Heat is in a French library too, whose run catches up its credits.
    let films = s
        .catalog
        .add_library(NewLibrary {
            name: "Films".into(),
            kind: "movies".into(),
            language: "fr".into(),
            country: "FR".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(2), root: "/films".into() }],
        })
        .await
        .unwrap()
        .library
        .id;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
         SELECT ?1, id, id, kind, 1, 1, 0 FROM works WHERE id = ?2",
    )
    .bind(films)
    .bind(heat)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("DELETE FROM credits").execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE works SET credits_refreshed = NULL").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    let matched = s.matcher.match_library(films, || false).await.unwrap();
    assert_eq!(matched.credited, 1, "{matched:?}");
    assert_eq!(s.catalog.credits(heat).await.unwrap().len(), 4);
    let (title, language): (String, String) = sqlx::query_as("SELECT title, language FROM works WHERE id = ?1")
        .bind(heat)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!((title.as_str(), language.as_str()), ("Heat", "en"), "its text stays in English");
    let facts = s.catalog.work_facts(&[heat]).await.unwrap().remove(&heat).unwrap();
    assert_eq!(facts.rating_country.as_deref(), Some("US"), "rated for the English library's country");

    // And in a British library too: it stays rated for the US, as it was.
    let uk = s
        .catalog
        .add_library(NewLibrary {
            name: "UK".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "GB".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(3), root: "/uk".into() }],
        })
        .await
        .unwrap()
        .library
        .id;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
         SELECT ?1, id, id, kind, 1, 1, 0 FROM works WHERE id = ?2",
    )
    .bind(uk)
    .bind(heat)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE works SET credits_refreshed = NULL").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.matcher.match_library(uk, || false).await.unwrap().credited, 1);
    let facts = s.catalog.work_facts(&[heat]).await.unwrap().remove(&heat).unwrap();
    assert_eq!(facts.rating_country.as_deref(), Some("US"));

    // No library holds it in English any more: the French one asks for it
    // in English all the same, so its text stays as it is.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE libraries SET language = 'de' WHERE language = 'en'").execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE works SET credits_refreshed = NULL").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.matcher.match_library(films, || false).await.unwrap().credited, 1);
    let language: String =
        sqlx::query_scalar("SELECT language FROM works WHERE id = ?1").bind(heat).fetch_one(s.db.read()).await.unwrap();
    assert_eq!(language, "en");
}

#[tokio::test]
async fn a_persons_facts_are_fetched_once_their_page_is_opened() {
    let s = setup().await;
    s.add(1, "Ronin", 1998).await;
    s.run().await;
    let de_niro = s.person("Robert De Niro").await;
    let before = s.catalog.person(de_niro).await.unwrap().unwrap();
    assert_eq!(before.biography, None);

    assert!(metadata::people::fetch_person(&s.catalog, &s.connections, de_niro, false).await.unwrap());
    let after = s.catalog.person(de_niro).await.unwrap().unwrap();
    assert_eq!(after.biography.as_deref(), Some("An American actor."));
    assert_eq!(after.born.as_deref(), Some("1943-08-17"));
    assert_eq!(after.birthplace.as_deref(), Some("New York City"));

    let asked = s.fake.requests();
    assert!(!metadata::people::fetch_person(&s.catalog, &s.connections, de_niro, false).await.unwrap());
    assert_eq!(s.fake.requests(), asked, "fetched once");
}

#[tokio::test]
async fn fixing_the_match_replaces_the_providers_values_and_keeps_the_owners() {
    let s = setup().await;
    let work = s.add(1, "Ronin", 1998).await;
    s.run().await;
    let edits = [("summary".to_owned(), Edit::Set(json!("Our own words.")))];
    s.catalog.edit_work(work, &edits).await.unwrap().unwrap();

    let candidates =
        metadata::fix::candidates(&s.connections, metadata::fix::Wanted::Movie, "Heat", Some(1995), "en-US")
            .await
            .unwrap();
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
async fn a_work_named_alike_that_changed_since_it_was_read_keeps_its_own_match() {
    let s = setup().await;
    let work = s.add(1, "Ronin", 1998).await;
    let alike = s.add(2, "Heat", 1995).await;
    let read = s.catalog.work_revision(alike).await.unwrap().unwrap();
    // Matched meanwhile, as a scan or the matcher may.
    s.run().await;
    let facts = s.catalog.work_facts(&[alike]).await.unwrap();
    let before = facts[&alike].ids.clone();
    let (fixed, went) =
        metadata::fix::rematch_with(&s.catalog, &s.connections, work, &[(alike, read)], "tmdb", "8195").await.unwrap();
    assert_eq!((fixed, went), (Fixed::Matched, 0));
    assert_eq!(s.catalog.work_facts(&[alike]).await.unwrap()[&alike].ids, before, "its own match stays");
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

#[tokio::test]
async fn a_refresh_keeps_the_pictures_fetched_and_drops_those_gone() {
    let s = setup().await;
    let work = s.add(1, "Heat", 1995).await;
    s.run().await;
    s.sql(
        "UPDATE artwork SET blob = 'blob:' || hex(randomblob(32)), width = 780, height = 1170
         WHERE work_id = ?1 AND source = 'provider' AND kind = 'poster'",
        work,
    )
    .await;
    s.refresh(work, "949", |found| found.artwork.retain(|a| !a.url.ends_with("heat-plain.jpg"))).await;
    let posters: Vec<(String, bool, Option<i64>, bool)> = s
        .catalog
        .artwork_options(work, &["poster"])
        .await
        .unwrap()
        .into_iter()
        .map(|o| (o.url.unwrap().rsplit('/').next().unwrap().to_owned(), o.hash.is_some(), o.width, o.chosen))
        .collect();
    assert_eq!(
        posters,
        [("poster949.jpg".into(), true, Some(780), true), ("heat-fr.jpg".into(), true, Some(780), false)],
        "what was fetched stays, chosen as it was; a picture TMDB no longer lists goes"
    );
}

#[tokio::test]
async fn people_are_found_by_each_word_folded_for_case_and_accents() {
    let s = setup().await;
    s.add(1, "Avatar", 2009).await;
    s.add(2, "Ronin", 1998).await;
    s.run().await;
    let found = |query: &'static str| {
        let catalog = s.catalog.clone();
        async move {
            catalog
                .find_people(&catalog::Access::everything(), query, 10)
                .await
                .unwrap()
                .into_iter()
                .map(|p| p.name)
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(found("zoe").await, ["Zoë Saldaña"]);
    assert_eq!(found("SALDANA").await, ["Zoë Saldaña"]);
    assert_eq!(found("Zoë sal").await, ["Zoë Saldaña"]);
    assert!(found("zoe worth").await.is_empty(), "every word, of one name");
    assert!(found("aldana").await.is_empty(), "from the start of a word");
    assert_eq!(found("sam").await, ["Sam Worthington"]);
    assert_eq!(found("de niro").await, ["Robert De Niro"]);
}

#[tokio::test]
async fn a_choice_whose_picture_went_is_listed_and_can_be_given_back() {
    let s = setup().await;
    let work = s.add(1, "Heat", 1995).await;
    s.run().await;
    let options = s.catalog.artwork_options(work, &["poster"]).await.unwrap();
    let french = options.iter().find(|o| o.language.as_deref() == Some("fr")).unwrap().id;
    assert!(s.catalog.choose_artwork(work, "poster", Some(french)).await.unwrap());

    // Another match: Heat's pictures go, the choice stays shown.
    assert_eq!(metadata::fix::rematch(&s.catalog, &s.connections, work, "tmdb", "8195").await.unwrap(), Fixed::Matched);
    let options = s.catalog.artwork_options(work, &["poster"]).await.unwrap();
    let listed: Vec<(&str, Option<&str>, bool, bool)> =
        options.iter().map(|o| (o.source.as_str(), o.language.as_deref(), o.chosen, o.by_owner)).collect();
    assert_eq!(listed, [("owner", Some("fr"), true, true), ("provider", Some("en"), false, false)]);

    assert!(s.catalog.choose_artwork(work, "poster", None).await.unwrap());
    let options = s.catalog.artwork_options(work, &["poster"]).await.unwrap();
    assert!(options.iter().all(|o| !o.by_owner && o.source == "provider"));
    assert!(options[0].chosen);
}

#[tokio::test]
async fn the_way_back_from_an_edit_keeps_a_files_value_and_one_a_refresh_lacks() {
    let s = setup().await;
    let work = s.add(1, "Heat", 1995).await;
    s.run().await;
    // As an NFO beside the file titled it.
    s.sql(
        "UPDATE works SET title = 'Heat (NFO)', field_sources = json_set(field_sources, '$.title', 'local') WHERE id = ?1",
        work,
    )
    .await;
    let edits =
        [("title".to_owned(), Edit::Set(json!("Heat DC"))), ("genres".to_owned(), Edit::Set(json!(["Thriller"])))];
    s.catalog.edit_work(work, &edits).await.unwrap().unwrap();
    s.refresh(work, "949", |found| found.genres.clear()).await;

    let fields = s.catalog.work_fields(work).await.unwrap().unwrap();
    let kept = |field: &str| fields.iter().find(|f| f.field == field).unwrap().replaced.clone().unwrap();
    assert_eq!((kept("title").value, kept("title").source), (json!("Heat (NFO)"), "local".to_owned()), "outranks TMDB");
    assert_eq!(kept("genres").value, json!(["Crime", "Drama"]), "a refresh without genres keeps the way back");

    let reverted = s.catalog.edit_work(work, &[("title".to_owned(), Edit::Revert)]).await.unwrap().unwrap();
    let title = reverted.iter().find(|f| f.field == "title").unwrap();
    assert_eq!((title.value.clone(), title.source.as_str()), (json!("Heat (NFO)"), "local"));
}

#[tokio::test]
async fn a_sort_title_cleared_or_taken_back_follows_the_title() {
    let s = setup().await;
    let work = s.add(1, "Heat", 1995).await;
    s.run().await;
    let sort = || async {
        sqlx::query_scalar::<_, String>("SELECT sort_title FROM works WHERE id = ?1")
            .bind(work)
            .fetch_one(s.db.read())
            .await
            .unwrap()
    };
    s.catalog.edit_work(work, &[("sort_title".to_owned(), Edit::Set(json!("Zzz")))]).await.unwrap().unwrap();
    // Cleared with a new title: it sorts by the new one.
    let edits = [("sort_title".to_owned(), Edit::Set(json!(null))), ("title".to_owned(), Edit::Set(json!("The Heat")))];
    let fields = s.catalog.edit_work(work, &edits).await.unwrap().unwrap();
    assert_eq!(sort().await, "heat");
    assert_ne!(fields.iter().find(|f| f.field == "sort_title").unwrap().source, "owner");
    // And keeps following it.
    s.catalog.edit_work(work, &[("title".to_owned(), Edit::Set(json!("A Heat")))]).await.unwrap().unwrap();
    assert_eq!(sort().await, "heat");

    // Set, then the title changes by a refresh: taken back, it's the title's now.
    s.catalog.edit_work(work, &[("sort_title".to_owned(), Edit::Set(json!("Zzz")))]).await.unwrap().unwrap();
    s.catalog.edit_work(work, &[("title".to_owned(), Edit::Revert)]).await.unwrap().unwrap();
    s.refresh(work, "949", |found| found.title = "Heat Again".into()).await;
    s.catalog.edit_work(work, &[("sort_title".to_owned(), Edit::Revert)]).await.unwrap().unwrap();
    assert_eq!(sort().await, "heat again");
}

#[tokio::test]
async fn a_sort_title_typed_with_capitals_is_shown_so_and_sorts_in_lower_case() {
    let s = setup().await;
    let work = s.add(1, "Heat", 1995).await;
    s.run().await;
    let fields = s.catalog.edit_work(work, &[("sort_title".to_owned(), Edit::Set(json!(" The Zebra ")))]).await;
    let fields = fields.unwrap().unwrap();
    let shown = fields.iter().find(|f| f.field == "sort_title").unwrap();
    assert_eq!((shown.value.clone(), shown.source.as_str()), (json!("The Zebra"), "owner"));
    let sort: String = sqlx::query_scalar("SELECT sort_title FROM works WHERE id = ?1")
        .bind(work)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    // After "heat", as "zebra" would be, not before every lower-case one;
    // its article stays, as the owner typed it.
    assert_eq!(sort, "the zebra");
    // A refresh keeps it.
    s.refresh(work, "949", |found| found.title = "Heat Again".into()).await;
    let fields = s.catalog.work_fields(work).await.unwrap().unwrap();
    assert_eq!(fields.iter().find(|f| f.field == "sort_title").unwrap().value, json!("The Zebra"));
    // Taken back, it shows what the title gives.
    let fields = s.catalog.edit_work(work, &[("sort_title".to_owned(), Edit::Revert)]).await.unwrap().unwrap();
    assert_eq!(fields.iter().find(|f| f.field == "sort_title").unwrap().value, json!("heat again"));
}

#[tokio::test]
async fn a_match_by_hand_into_a_work_not_yet_matched_matches_it() {
    let s = setup().await;
    let work = s.add(1, "Ronin", 1998).await;
    s.run().await;
    // Its file's name gave it TMDB's id; it hasn't been matched yet.
    let part = NewPart {
        file: FileFacts {
            path: "heat {tmdb-949}.mkv".into(),
            size: 2,
            modified: None,
            version: None,
            fingerprint: Some(vec![2; 8]),
        },
        position: 0,
    };
    let guess = Guess {
        kind: "movie",
        title: "heat".into(),
        year: None,
        ids: vec![("tmdb", "949".into())],
        edition: None,
        episode: None,
    };
    let waiting = s.catalog.add_copy(s.location, vec![part], &guess).await.unwrap();

    assert_eq!(
        metadata::fix::rematch(&s.catalog, &s.connections, work, "tmdb", "949").await.unwrap(),
        Fixed::Merged { into: waiting }
    );
    let facts = s.catalog.work_facts(&[waiting]).await.unwrap().remove(&waiting).unwrap();
    assert_eq!(facts.genres, ["Crime", "Drama"]);
    let (title, origin): (String, String) = sqlx::query_as("SELECT title, origin FROM works WHERE id = ?1")
        .bind(waiting)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!((title.as_str(), origin.as_str()), ("Heat", "provider"));
    assert_eq!(s.catalog.credits(waiting).await.unwrap().len(), 4);
    let by_owner: Vec<bool> =
        sqlx::query_scalar("SELECT work_by_owner FROM copies WHERE work_id = ?1 ORDER BY work_by_owner")
            .bind(waiting)
            .fetch_all(s.db.read())
            .await
            .unwrap();
    assert_eq!(by_owner, [false, true], "the copy chosen for it is the owner's choice");
}

/// The works holding a copy, by the copies' work.
async fn works_of_copies(s: &Setup) -> Vec<Uuid> {
    sqlx::query_scalar("SELECT DISTINCT work_id FROM copies ORDER BY work_id").fetch_all(s.db.read()).await.unwrap()
}

#[tokio::test]
async fn a_refresh_doesnt_merge_two_works_matched_to_their_own_entries() {
    let s = setup().await;
    let heat = s.add(1, "Heat", 1995).await;
    let ronin = s.add(2, "Ronin", 1998).await;
    s.run().await;
    // Ronin came to hold Heat's IMDb id, and Heat's credits are asked for
    // again: the refresh finds another holding one of its ids.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE work_ids SET work_id = ?2 WHERE work_id = ?1 AND provider = 'imdb'")
        .bind(heat)
        .bind(ronin)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE works SET credits_refreshed = NULL WHERE id = ?1").bind(heat).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    let ran = s.run().await;
    assert_eq!((ran.merged, ran.credited), (0, 1));
    assert_eq!(works_of_copies(&s).await.len(), 2, "both stay");
    let facts = s.catalog.work_facts(&[heat, ronin]).await.unwrap();
    let tmdb = |work: Uuid| facts[&work].ids.iter().filter(|(p, _)| p == "tmdb").count();
    assert_eq!((tmdb(heat), tmdb(ronin)), (1, 1), "each keeps its own entry");
    assert_eq!(s.catalog.credits(heat).await.unwrap().len(), 4, "its credits are written");
    let asked = s.fake.requests();
    s.run().await;
    assert_eq!(s.fake.requests(), asked, "not asked again");
}

#[tokio::test]
async fn a_refresh_brings_a_work_waiting_with_its_id_to_it() {
    let s = setup().await;
    let heat = s.add(1, "Heat", 1995).await;
    s.run().await;
    // A copy whose name gave Heat's IMDb id, not matched yet.
    let waiting = s.add(2, "Heat Directors Cut", 1995).await;
    s.sql("UPDATE work_ids SET work_id = ?1 WHERE provider = 'imdb'", waiting).await;

    assert_eq!(s.refresh(heat, "949", |_| {}).await, catalog::Written::Merged { into: heat });
    assert_eq!(s.catalog.work_revision(waiting).await.unwrap(), None, "the one waiting went");
    assert_eq!(works_of_copies(&s).await, [heat]);
    let facts = s.catalog.work_facts(&[heat]).await.unwrap().remove(&heat).unwrap();
    assert!(facts.ids.contains(&("imdb".into(), "tt0113277".into())), "{:?}", facts.ids);
    assert_eq!(facts.origin, "provider");

    // One the owner placed stays where they put it.
    let placed = s.add(3, "Heat Extended", 1995).await;
    s.sql("UPDATE copies SET work_by_owner = 1 WHERE work_id = ?1", placed).await;
    s.sql("UPDATE work_ids SET work_id = ?1 WHERE provider = 'imdb'", placed).await;
    assert_eq!(s.refresh(heat, "949", |_| {}).await, catalog::Written::KeptApart);
    assert!(s.catalog.work_revision(placed).await.unwrap().is_some());
}

#[tokio::test]
async fn a_refresh_of_a_work_kept_apart_is_written_without_the_id_the_other_holds() {
    let s = setup().await;
    let heat = s.add(1, "Heat", 1995).await;
    s.run().await;
    // One the provider finds nothing for, which waits.
    let other = s.add(2, "Nothing Like It", 1950).await;
    assert_eq!(s.run().await.waiting, 1);
    s.sql("UPDATE work_ids SET work_id = ?1 WHERE provider = 'imdb'", other).await;
    let (low, high) = if heat < other { (heat, other) } else { (other, heat) };
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO works_apart (work_a, work_b) VALUES (?1, ?2)")
        .bind(low)
        .bind(high)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let written = s.refresh(heat, "949", |found| found.title = "Heat Again".into()).await;
    assert_eq!(written, catalog::Written::KeptApart);
    let facts = s.catalog.work_facts(&[heat, other]).await.unwrap();
    assert!(!facts[&heat].ids.iter().any(|(p, _)| p == "imdb"), "the id stays the other's");
    assert!(facts[&other].ids.iter().any(|(p, _)| p == "imdb"));
    let title: String =
        sqlx::query_scalar("SELECT title FROM works WHERE id = ?1").bind(heat).fetch_one(s.db.read()).await.unwrap();
    assert_eq!(title, "Heat Again", "the rest is written");
    // Its credits are written, so they aren't asked for again.
    assert_eq!(s.catalog.credits(heat).await.unwrap().len(), 4);
    let asked = s.fake.requests();
    s.run().await;
    assert_eq!(s.fake.requests(), asked);
    // A refresh there without credits leaves them.
    s.refresh(heat, "949", |found| found.credits.clear()).await;
    assert_eq!(s.catalog.credits(heat).await.unwrap().len(), 4);
}

#[tokio::test]
async fn a_refresh_chooses_the_providers_best_again_and_tries_a_failed_picture_at_once() {
    let s = setup().await;
    let work = s.add(1, "Heat", 1995).await;
    s.run().await;
    s.sql(
        "UPDATE artwork SET fetch_tries = 3, fetch_retry_at = 9999999999999, fetch_error = 'gone'
         WHERE work_id = ?1 AND kind = 'poster'",
        work,
    )
    .await;
    // TMDB now lists the French poster first.
    s.refresh(work, "949", |found| found.artwork.sort_by_key(|a| a.language.as_deref() != Some("fr"))).await;
    let posters = s.catalog.artwork_options(work, &["poster"]).await.unwrap();
    let chosen: Vec<Option<&str>> = posters.iter().filter(|o| o.chosen).map(|o| o.language.as_deref()).collect();
    assert_eq!(chosen, [Some("fr")]);
    // One fetched stays: it isn't swapped for one that may never come.
    s.sql(
        "UPDATE artwork SET blob = 'blob:' || hex(randomblob(32)) WHERE work_id = ?1 AND kind = 'poster' AND chosen = 1",
        work,
    )
    .await;
    s.refresh(work, "949", |_| {}).await;
    let posters = s.catalog.artwork_options(work, &["poster"]).await.unwrap();
    let chosen: Vec<Option<&str>> = posters.iter().filter(|o| o.chosen).map(|o| o.language.as_deref()).collect();
    assert_eq!(chosen, [Some("fr")]);
    let waiting: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM artwork WHERE work_id = ?1 AND kind = 'poster' AND (fetch_tries > 0 OR fetch_retry_at IS NOT NULL)",
    )
    .bind(work)
    .fetch_one(s.db.read())
    .await
    .unwrap();
    assert_eq!(waiting, 0, "tried again at once");
}

#[tokio::test]
async fn the_providers_new_best_picture_takes_over_once_its_fetched() {
    let s = setup().await;
    let work = s.add(1, "Heat", 1995).await;
    s.run().await;
    let chosen = |s: &Setup| {
        let catalog = s.catalog.clone();
        async move {
            let posters = catalog.artwork_options(work, &["poster"]).await.unwrap();
            posters.iter().filter(|o| o.chosen).map(|o| o.language.clone()).collect::<Vec<_>>()
        }
    };
    let fetch_all = |s: &Setup| {
        let catalog = s.catalog.clone();
        async move {
            let to_fetch = catalog.artwork_to_fetch(&[], 10).await.unwrap();
            for (n, picture) in to_fetch.iter().enumerate() {
                let hash = format!("{n:064x}");
                assert!(catalog.artwork_fetched(picture, &hash, Some(1), Some(1), None).await.unwrap());
            }
            to_fetch.into_iter().map(|p| (p.kind, p.url.rsplit('/').next().unwrap().to_owned())).collect::<Vec<_>>()
        }
    };
    fetch_all(&s).await;
    assert_eq!(chosen(&s).await, [Some("en".to_owned())]);

    // TMDB now lists the French poster first: the English one is shown
    // until the French one is fetched.
    s.refresh(work, "949", |found| found.artwork.sort_by_key(|a| a.language.as_deref() != Some("fr"))).await;
    assert_eq!(chosen(&s).await, [Some("en".to_owned())]);
    assert_eq!(fetch_all(&s).await, [("poster".to_owned(), "heat-fr.jpg".to_owned())]);
    assert_eq!(chosen(&s).await, [Some("fr".to_owned())], "fetched, it takes over");
    assert!(s.catalog.artwork_to_fetch(&[], 10).await.unwrap().is_empty());

    // Back to the English one first, fetched already: it's chosen at once.
    s.refresh(work, "949", |_| {}).await;
    assert_eq!(chosen(&s).await, [Some("en".to_owned())]);

    // The provider no longer lists the one shown (asked in another
    // language): it stays until the new best is fetched, then goes.
    s.refresh(work, "949", |found| found.artwork.retain(|a| a.kind != "poster" || a.language.is_none())).await;
    assert_eq!(chosen(&s).await, [Some("en".to_owned())]);
    // Its blob lost, the best is fetched all the same, beside it.
    let shown: String =
        sqlx::query_scalar("SELECT blob FROM artwork WHERE work_id = ?1 AND kind = 'poster' AND chosen = 1")
            .bind(work)
            .fetch_one(s.db.read())
            .await
            .unwrap();
    s.catalog.blob_missing(shown.trim_start_matches("blob:")).await.unwrap();
    let mut to_fetch: Vec<String> = s
        .catalog
        .artwork_to_fetch(&[], 10)
        .await
        .unwrap()
        .into_iter()
        .map(|p| p.url.rsplit('/').next().unwrap().to_owned())
        .collect();
    to_fetch.sort();
    assert_eq!(to_fetch, ["heat-plain.jpg", "poster949.jpg"]);
    let plain = s.catalog.artwork_to_fetch(&[], 10).await.unwrap().into_iter().find(|p| p.url.ends_with("plain.jpg"));
    assert!(s.catalog.artwork_fetched(&plain.unwrap(), &"f".repeat(64), Some(1), Some(1), None).await.unwrap());
    let posters = s.catalog.artwork_options(work, &["poster"]).await.unwrap();
    assert_eq!(chosen(&s).await, [None]);
    assert_eq!(posters.len(), 1, "{posters:?}");
    s.refresh(work, "949", |_| {}).await;
    fetch_all(&s).await;
    assert_eq!(chosen(&s).await, [Some("en".to_owned())]);

    // The owner's choice stays.
    let french = s
        .catalog
        .artwork_options(work, &["poster"])
        .await
        .unwrap()
        .into_iter()
        .find(|o| o.language.as_deref() == Some("fr"))
        .unwrap();
    assert!(s.catalog.choose_artwork(work, "poster", Some(french.id)).await.unwrap());
    s.refresh(work, "949", |found| found.artwork.sort_by_key(|a| a.language.is_some())).await;
    let to_fetch: Vec<String> = s.catalog.artwork_to_fetch(&[], 10).await.unwrap().into_iter().map(|p| p.url).collect();
    assert!(to_fetch.iter().all(|url| url.ends_with("heat-fr.jpg")), "only the owner's choice: {to_fetch:?}");
    let posters = s.catalog.artwork_options(work, &["poster"]).await.unwrap();
    assert!(posters.iter().any(|o| o.chosen && o.by_owner), "{posters:?}");
}

#[tokio::test]
async fn each_kinds_best_is_ranked_first_and_takes_over_in_its_kind() {
    let s = setup().await;
    let work = s.add(1, "Heat", 1995).await;
    s.run().await;
    let fetch_all = |s: &Setup| {
        let catalog = s.catalog.clone();
        async move {
            let to_fetch = catalog.artwork_to_fetch(&[], 10).await.unwrap();
            for (n, picture) in to_fetch.iter().enumerate() {
                assert!(catalog.artwork_fetched(picture, &format!("{n:064x}"), Some(1), Some(1), None).await.unwrap());
            }
            to_fetch.into_iter().map(|p| p.url.rsplit('/').next().unwrap().to_owned()).collect::<Vec<_>>()
        }
    };
    let shown = |s: &Setup| {
        let db = s.db.clone();
        async move {
            sqlx::query_as::<_, (String, String, i64)>(
                "SELECT kind, url, rank FROM artwork WHERE work_id = ?1 AND chosen = 1 ORDER BY kind",
            )
            .bind(work)
            .fetch_all(db.read())
            .await
            .unwrap()
            .into_iter()
            .map(|(kind, url, rank)| (kind, url.rsplit('/').next().unwrap().to_owned(), rank))
            .collect::<Vec<_>>()
        }
    };
    fetch_all(&s).await;
    assert_eq!(
        shown(&s).await,
        [("backdrop".into(), "backdrop949.jpg".into(), 0), ("poster".into(), "poster949.jpg".into(), 0)],
        "the best of each kind is 0, whatever its place among every kind"
    );

    // TMDB lists a new backdrop first: it's the one fetched, and only it.
    s.refresh(work, "949", |found| {
        let mut new = found.artwork.iter().find(|a| a.kind == "backdrop").unwrap().clone();
        new.url = new.url.replace("backdrop949", "backdrop-new");
        found.artwork.insert(0, new);
    })
    .await;
    assert_eq!(fetch_all(&s).await, ["backdrop-new.jpg"]);
    assert_eq!(
        shown(&s).await,
        [("backdrop".into(), "backdrop-new.jpg".into(), 0), ("poster".into(), "poster949.jpg".into(), 0)],
        "fetched, it takes over"
    );
    assert!(s.catalog.artwork_to_fetch(&[], 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_picture_listed_only_under_another_kind_isnt_listed_in_its_own() {
    let s = setup().await;
    let work = s.add(1, "Heat", 1995).await;
    s.run().await;
    for (n, picture) in s.catalog.artwork_to_fetch(&[], 10).await.unwrap().iter().enumerate() {
        assert!(s.catalog.artwork_fetched(picture, &format!("{n:064x}"), Some(1), Some(1), None).await.unwrap());
    }
    // TMDB lists the poster shown as a backdrop now, and not as a poster.
    s.refresh(work, "949", |found| {
        let poster = found.artwork.iter_mut().find(|a| a.url.ends_with("poster949.jpg")).unwrap();
        poster.kind = "backdrop".into();
    })
    .await;
    let rows: Vec<(String, i64, bool)> = sqlx::query_as(
        "SELECT kind, rank, chosen FROM artwork WHERE work_id = ?1 AND url LIKE '%poster949.jpg' ORDER BY kind",
    )
    .bind(work)
    .fetch_all(s.db.read())
    .await
    .unwrap();
    assert_eq!(
        rows,
        [("backdrop".into(), 0, false), ("poster".into(), i64::MAX, true)],
        "the poster shown is unlisted, kept until the best takes over"
    );
    let posters = s.catalog.artwork_options(work, &["poster"]).await.unwrap();
    assert_eq!(posters.len(), 3, "the others listed stay: {posters:?}");
    let mut to_fetch: Vec<(String, String)> = s
        .catalog
        .artwork_to_fetch(&[], 10)
        .await
        .unwrap()
        .into_iter()
        .map(|p| (p.kind, p.url.rsplit('/').next().unwrap().to_owned()))
        .collect();
    to_fetch.sort();
    assert_eq!(
        to_fetch,
        [("backdrop".into(), "poster949.jpg".into()), ("poster".into(), "heat-fr.jpg".into())],
        "each kind's new best is fetched to take over"
    );
}

#[tokio::test]
async fn a_picture_shown_stays_when_the_provider_lists_none_of_its_kind() {
    let s = setup().await;
    let work = s.add(1, "Heat", 1995).await;
    s.run().await;
    for (n, picture) in s.catalog.artwork_to_fetch(&[], 10).await.unwrap().iter().enumerate() {
        assert!(s.catalog.artwork_fetched(picture, &format!("{n:064x}"), Some(1), Some(1), None).await.unwrap());
    }
    // Asked in a language TMDB has no backdrops in, say.
    s.refresh(work, "949", |found| found.artwork.retain(|a| a.kind != "backdrop")).await;
    let backdrops = s.catalog.artwork_options(work, &["backdrop"]).await.unwrap();
    assert_eq!(backdrops.len(), 1);
    assert!(backdrops[0].chosen, "it's kept, not swapped for nothing");
    assert!(s.catalog.chosen_picture(work, "backdrop").await.unwrap().is_some(), "and still shown");
    assert!(s.catalog.artwork_to_fetch(&[], 10).await.unwrap().is_empty(), "with nothing to fetch");
    // Once the provider lists the kind again, its best is chosen as ever.
    s.refresh(work, "949", |_| {}).await;
    let backdrops = s.catalog.artwork_options(work, &["backdrop"]).await.unwrap();
    assert!(backdrops.iter().any(|o| o.chosen), "{backdrops:?}");
}

#[tokio::test]
async fn a_refresh_leaves_a_picture_that_failed_for_good_to_its_wait() {
    let s = setup().await;
    let work = s.add(1, "Heat", 1995).await;
    s.run().await;
    let waits = |s: &Setup| {
        let db = s.db.clone();
        async move {
            sqlx::query_as::<_, (String, i64, Option<i64>)>(
                "SELECT kind, fetch_tries, fetch_retry_at FROM artwork WHERE work_id = ?1 AND chosen = 1 ORDER BY kind",
            )
            .bind(work)
            .fetch_all(db.read())
            .await
            .unwrap()
        }
    };
    let to_fetch = s.catalog.artwork_to_fetch(&[], 10).await.unwrap();
    for picture in &to_fetch {
        // The poster isn't there (a 404); the backdrop's server is down.
        let for_good = picture.kind == "poster";
        s.catalog.fetch_later(picture, "why", for_good).await.unwrap();
    }
    let before = waits(&s).await;
    s.refresh(work, "949", |_| {}).await;
    let after = waits(&s).await;
    assert_eq!(after[1], before[1], "the poster keeps its wait");
    assert_eq!(after[0], ("backdrop".to_owned(), 0, None), "the backdrop is tried again at once");
}

#[tokio::test]
async fn a_librarys_matched_works_are_fetched_again_in_its_new_language() {
    let s = setup().await;
    let heat = s.add(1, "Heat", 1995).await;
    let ronin = s.add(2, "Ronin", 1998).await;
    s.run().await;
    let title = |s: &Setup, work: Uuid| {
        let db = s.db.clone();
        async move {
            sqlx::query_scalar::<_, String>("SELECT title FROM works WHERE id = ?1")
                .bind(work)
                .fetch_one(db.read())
                .await
                .unwrap()
        }
    };
    assert_eq!(title(&s, heat).await, "Heat");
    let change = catalog::LibraryChange { name: None, language: Some(Some("fr".into())), country: None };
    s.catalog.change_library(s.library, change).await.unwrap().unwrap();

    let refresher = metadata::Refresher::new(s.catalog.clone(), s.connections.clone());
    let mut changes = refresher.changes();
    let mut refreshed = metadata::Refreshed::default();
    refresher.refresh_library(s.library, None, || false, &mut refreshed).await.unwrap();
    assert_eq!(refreshed.refreshed, 2);
    assert_eq!(changes.try_recv().unwrap(), metadata::WorksChange::Library(s.library), "pages showing them refresh");
    assert!(changes.try_recv().is_err(), "once for the run");
    assert_eq!(title(&s, heat).await, "Heat, la traque");
    assert_eq!(title(&s, ronin).await, "Ronin");
    let language: String =
        sqlx::query_scalar("SELECT language FROM works WHERE id = ?1").bind(heat).fetch_one(s.db.read()).await.unwrap();
    assert_eq!(language, "fr", "its text is in the library's language now");

    // A run that stopped goes on from its checkpoint in the same language…
    let checkpoint = refreshed.checkpoint().unwrap();
    let mut again = metadata::Refreshed::default();
    refresher.refresh_library(s.library, Some(&checkpoint), || false, &mut again).await.unwrap();
    assert_eq!(again.refreshed, 0, "every work was done");
    assert!(changes.try_recv().is_err(), "a run that changed nothing says nothing");
    // …and starts again in another.
    let change = catalog::LibraryChange { name: None, language: Some(Some("en".into())), country: None };
    s.catalog.change_library(s.library, change).await.unwrap().unwrap();
    let mut again = metadata::Refreshed::default();
    refresher.refresh_library(s.library, Some(&checkpoint), || false, &mut again).await.unwrap();
    assert_eq!(again.refreshed, 2);
    assert_eq!(title(&s, heat).await, "Heat");
}

#[tokio::test]
async fn people_written_before_their_names_were_folded_are_found_once_credited_again() {
    let s = setup().await;
    let heat = s.add(1, "Heat", 1995).await;
    s.run().await;
    s.sql("UPDATE people SET folded = '' WHERE ?1 IS NOT NULL", heat).await;
    assert!(s.catalog.find_people(&catalog::Access::everything(), "pacino", 10).await.unwrap().is_empty());
    s.refresh(heat, "949", |_| {}).await;
    assert_eq!(s.catalog.find_people(&catalog::Access::everything(), "pacino", 10).await.unwrap()[0].name, "Al Pacino");
}

#[tokio::test]
async fn an_owners_choice_of_a_picture_beside_the_file_goes_with_its_blob() {
    let s = setup().await;
    let work = s.add(1, "Heat", 1995).await;
    s.run().await;
    let hash = "ab".repeat(32);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO artwork (id, work_id, kind, source, blob, rank, chosen) VALUES (randomblob(16), ?1, 'poster', 'local', ?2, 0, 0)",
    )
    .bind(work)
    .bind(format!("blob:{hash}"))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let local =
        s.catalog.artwork_options(work, &["poster"]).await.unwrap().into_iter().find(|o| o.source == "local").unwrap();
    assert!(s.catalog.choose_artwork(work, "poster", Some(local.id)).await.unwrap());

    s.catalog.blob_missing(&hash).await.unwrap();
    let options = s.catalog.artwork_options(work, &["poster"]).await.unwrap();
    assert!(options.iter().all(|o| !o.by_owner), "{options:?}");
    assert_eq!(options.iter().filter(|o| o.chosen).map(|o| o.language.as_deref()).collect::<Vec<_>>(), [Some("en")]);
}

#[tokio::test]
async fn a_persons_own_details_name_them_over_their_credits() {
    let s = setup().await;
    let ronin = s.add(1, "Ronin", 1998).await;
    s.run().await;
    let de_niro = s.person("Robert De Niro").await;
    assert!(metadata::people::fetch_person(&s.catalog, &s.connections, de_niro, false).await.unwrap());
    s.sql("UPDATE people SET name = 'Robert De Niro Jr.' WHERE refreshed IS NOT NULL AND ?1 IS NOT NULL", ronin).await;
    s.refresh(ronin, "8195", |_| {}).await;
    assert_eq!(
        s.catalog.person(de_niro).await.unwrap().unwrap().name,
        "Robert De Niro Jr.",
        "the credit's name doesn't win"
    );
}

#[tokio::test]
async fn a_refresh_with_no_provider_saved_says_so() {
    let s = setup().await;
    let connection = s.connections.store().list().await.unwrap()[0].id;
    s.connections.close(connection).await;
    assert!(s.connections.store().delete(connection).await.unwrap());
    let refresher = metadata::Refresher::new(s.catalog.clone(), s.connections.clone());
    let mut refreshed = metadata::Refreshed::default();
    refresher.refresh_library(s.library, None, || false, &mut refreshed).await.unwrap();
    assert!(refreshed.no_provider, "{refreshed:?}");
}

#[tokio::test]
async fn a_refresh_waiting_for_a_provider_is_woken_when_a_saved_one_opens_and_keeps_its_checkpoint() {
    let s = setup().await;
    let heat = s.add(1, "Heat", 1995).await;
    s.run().await;
    let connection = s.connections.store().list().await.unwrap()[0].id;
    s.connections.close(connection).await;
    let change = catalog::LibraryChange { name: None, language: Some(Some("fr".into())), country: None };
    s.catalog.change_library(s.library, change).await.unwrap().unwrap();

    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(9)));
    let jobs = jobs::Jobs::builder(context, s.db.clone())
        .handler(metadata::Refresher::new(s.catalog.clone(), s.connections.clone()))
        .build();
    let hurrying = tokio::spawn(metadata::refresh::hurry_when_a_provider_opens(
        s.connections.health().changes(),
        s.connections.clone(),
        jobs.clone(),
    ));
    // A run that stopped halfway, in another language: where it got to.
    metadata::refresh::queue(&jobs, s.library).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE jobs SET checkpoint = x'00' WHERE kind = ?1")
        .bind(metadata::REFRESH)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let runner = jobs.clone();
    let running = tokio::spawn(async move { runner.run().await.unwrap() });
    let waiting = async || {
        jobs.list(10)
            .await
            .unwrap()
            .into_iter()
            .find(|j| j.kind == metadata::REFRESH)
            .is_some_and(|j| !j.running && j.not_before > 0)
    };
    for _ in 0..500 {
        if waiting().await {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(waiting().await, "it waits for a provider");
    let checkpoint: Option<Vec<u8>> = sqlx::query_scalar("SELECT checkpoint FROM jobs WHERE kind = ?1")
        .bind(metadata::REFRESH)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(checkpoint, Some(vec![0]), "where it got to is kept");

    // Opened by the health check's retry, say: nothing queues it again.
    s.connections.open(connection).await.unwrap();
    let title = async || -> String {
        sqlx::query_scalar("SELECT title FROM works WHERE id = ?1").bind(heat).fetch_one(s.db.read()).await.unwrap()
    };
    for _ in 0..500 {
        if title().await == "Heat, la traque" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(title().await, "Heat, la traque", "the provider opening wakes it");
    jobs.stop();
    tokio::time::timeout(std::time::Duration::from_secs(15), running).await.unwrap().unwrap();
    hurrying.abort();
}

#[tokio::test]
async fn a_refresh_without_a_provider_waits_until_one_is_added() {
    let s = setup().await;
    let heat = s.add(1, "Heat", 1995).await;
    s.run().await;
    let connection = s.connections.store().list().await.unwrap()[0].id;
    s.connections.close(connection).await;
    let change = catalog::LibraryChange { name: None, language: Some(Some("fr".into())), country: None };
    s.catalog.change_library(s.library, change).await.unwrap().unwrap();

    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(9)));
    let jobs = jobs::Jobs::builder(context, s.db.clone())
        .handler(metadata::Refresher::new(s.catalog.clone(), s.connections.clone()))
        .handler(s.matcher.clone())
        .build();
    let runner = jobs.clone();
    let running = tokio::spawn(async move { runner.run().await.unwrap() });
    // When it last ended, while it waits; `None` while it's due or running.
    let parked = async || {
        let job = jobs.list(10).await.unwrap().into_iter().find(|j| j.kind == metadata::REFRESH)?;
        let due = jobs.due(metadata::REFRESH, std::slice::from_ref(&job.subject)).await.unwrap();
        due.is_empty().then_some(job.queued)
    };
    let until_parked_after = async |before: i64| {
        for _ in 0..500 {
            if parked().await.is_some_and(|at| at > before) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("it didn't run and wait again");
    };
    metadata::refresh::queue(&jobs, s.library).await.unwrap();
    until_parked_after(0).await;
    let first = parked().await.unwrap();

    // Saved but not open: it waits as long as with none saved, as the
    // connection opening wakes it.
    clock.advance(std::time::Duration::from_secs(60 * 60));
    jobs.wake();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(parked().await, Some(first), "not after the hour");

    // The library's language changing again wakes it at once.
    clock.advance(std::time::Duration::from_secs(1));
    metadata::refresh::queue(&jobs, s.library).await.unwrap();
    until_parked_after(first).await;
    s.connections.open(connection).await.unwrap();
    metadata::queue_all(&jobs, jobs::Class::Waiting).await.unwrap();
    let title = async || -> String {
        sqlx::query_scalar("SELECT title FROM works WHERE id = ?1").bind(heat).fetch_one(s.db.read()).await.unwrap()
    };
    for _ in 0..500 {
        if title().await == "Heat, la traque" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(title().await, "Heat, la traque", "adding a provider wakes it");
    jobs.stop();
    tokio::time::timeout(std::time::Duration::from_secs(15), running).await.unwrap().unwrap();
}

#[tokio::test]
async fn a_movie_waiting_for_credits_takes_its_stored_rating_without_asking_the_provider() {
    let s = setup().await;
    s.add(1, "Heat", 1995).await;
    s.run().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "UPDATE works SET credits_refreshed = NULL, content_rating = NULL, rating_country = NULL, min_age = NULL",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let asked = s.fake.requests();
    s.catalog.rate_all().await.unwrap();
    let rated: (String, String, i64) = sqlx::query_as("SELECT content_rating, rating_country, min_age FROM works")
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(rated, ("R".into(), "US".into(), 17));
    assert_eq!(s.fake.requests(), asked);
}
