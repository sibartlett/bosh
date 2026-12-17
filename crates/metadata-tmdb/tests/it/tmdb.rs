//! The TMDB integration against a local stand-in for TMDB.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use context::Context;
use integrations::{Connections, OpenFailed, Registry, Role, SecretKey};
use metadata_api::{MetadataProvider, MovieSearch, provider_of};
use metadata_tmdb::Tmdb;
use metadata_tmdb::fake::{FakeEpisode, FakeMovie, FakeSeason, FakeShow, FakeTmdb};
use uuid::Uuid;

const KEY: &str = "0123456789abcdef0123456789abcdef";

struct Setup {
    _dir: tempfile::TempDir,
    connections: Connections,
}

async fn setup(fake: &FakeTmdb) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let mut registry = Registry::new();
    registry.register(Arc::new(Tmdb::at(fake.api()))).unwrap();
    let connections =
        Connections::new(Context::system(), db, registry, SecretKey::derive(&[3; 32]), dir.path().join("cache"));
    Setup { _dir: dir, connections }
}

impl Setup {
    async fn add(&self, settings: serde_json::Value) -> Uuid {
        let tmdb = self.connections.registry().get("tmdb").unwrap().clone();
        let info =
            self.connections.store().create(tmdb.as_ref(), "TMDB", &[Role::MetadataProvider], settings).await.unwrap();
        info.id
    }

    async fn provider(&self, id: Uuid) -> Arc<dyn MetadataProvider> {
        self.connections.open(id).await.unwrap();
        provider_of(self.connections.get(id).unwrap().as_ref()).unwrap()
    }
}

fn heat() -> FakeMovie {
    FakeMovie {
        imdb: Some("tt0113277"),
        overview: "Obsessive master thief Neil McCauley…",
        runtime: 170,
        genres: &["Crime", "Drama"],
        ..FakeMovie::new(949, "Heat", "1995-12-15")
    }
}

#[tokio::test]
async fn a_movie_is_found_by_id_by_imdb_id_and_by_search() {
    let fake = FakeTmdb::start(KEY, vec![heat(), FakeMovie::new(1, "Heat Wave", "1990-01-01")]).await;
    let setup = setup(&fake).await;
    let tmdb = setup.provider(setup.add(serde_json::json!({ "api_key": KEY })).await).await;
    assert_eq!(tmdb.provider(), "tmdb");

    let movie = tmdb.movie("949", "en-US").await.unwrap().unwrap();
    assert_eq!(movie.title, "Heat");
    assert_eq!(movie.ids, vec![("tmdb", "949".to_owned()), ("imdb", "tt0113277".to_owned())]);
    assert_eq!(movie.year, Some(1995));
    assert_eq!(movie.date.as_deref(), Some("1995-12-15"));
    assert_eq!(movie.runtime, Some(170));
    assert_eq!(movie.genres, vec!["Crime", "Drama"]);
    assert_eq!(movie.countries, vec!["US"]);
    assert_eq!(movie.tagline, None, "empty text is no text");
    assert_eq!(movie.pictures.len(), 2);
    assert!(movie.pictures[0].url.starts_with("https://image.tmdb.org/t/p/w780/poster949"));

    assert_eq!(tmdb.movie("12345", "en-US").await.unwrap(), None, "a 404 is no movie");
    assert_eq!(tmdb.movie("../configuration", "en-US").await.unwrap(), None, "not an id: never asked");
    assert_eq!(tmdb.find_movie("imdb", "tt0113277").await.unwrap().as_deref(), Some("949"));
    assert_eq!(tmdb.find_movie("imdb", "tt9999999").await.unwrap(), None);
    assert_eq!(tmdb.find_movie("tvdb", "81189").await.unwrap(), None, "not a provider TMDB looks up for movies");

    let search = |year| MovieSearch { title: "heat".into(), year, language: "en-US".into() };
    let found = tmdb.search_movies(&search(None)).await.unwrap();
    assert_eq!(found.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["949", "1"]);
    assert_eq!(found[0].year, Some(1995));
    let found = tmdb.search_movies(&search(Some(1990))).await.unwrap();
    assert_eq!(found.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["1"]);
}

#[tokio::test]
async fn a_read_access_token_goes_as_a_bearer_token() {
    let token = "eyJhbGciOiJIUzI1NiJ9.eyJhdWQiOiIxIn0.c2ln";
    let fake = FakeTmdb::start(token, vec![heat()]).await;
    let setup = setup(&fake).await;
    let tmdb = setup.provider(setup.add(serde_json::json!({ "api_key": token })).await).await;
    assert!(tmdb.movie("949", "en-US").await.unwrap().is_some());
}

#[tokio::test]
async fn a_refused_key_or_none_doesnt_open() {
    let fake = FakeTmdb::start(KEY, vec![heat()]).await;
    let setup = setup(&fake).await;
    let wrong = setup.add(serde_json::json!({ "api_key": "ffffffffffffffffffffffffffffffff" })).await;
    let err = setup.connections.open(wrong).await.unwrap_err();
    assert!(matches!(&err, OpenFailed::Open(e) if e.reason.key == "tmdb.key_refused"), "{err:?}");
    assert!(setup.connections.get(wrong).is_none());

    let none = setup.add(serde_json::json!({})).await;
    let err = setup.connections.open(none).await.unwrap_err();
    assert!(matches!(&err, OpenFailed::Open(e) if e.reason.key == "tmdb.no_key"), "{err:?}");
}

#[tokio::test]
async fn tmdb_down_is_a_failure_worth_trying_again() {
    let fake = FakeTmdb::start(KEY, vec![heat()]).await;
    let setup = setup(&fake).await;
    let tmdb = setup.provider(setup.add(serde_json::json!({ "api_key": KEY })).await).await;
    fake.set_down(true);
    let err = tmdb.movie("949", "en-US").await.unwrap_err();
    assert!(matches!(err, metadata_api::ProviderError::Unavailable(_)), "{err:?}");
    assert!(!err.to_string().contains(KEY), "the key is never in an error");
}

/// Logos with none in English: the original language's are asked apart.
const NO_ENGLISH: &[(&str, Option<&str>)] = &[("none.png", None), ("ja.png", Some("ja"))];

#[tokio::test]
async fn original_language_logos_are_asked_apart_and_a_failure_that_may_pass_fails_the_work() {
    let fake = FakeTmdb::start(
        KEY,
        vec![FakeMovie { logos: NO_ENGLISH, original_language: "ja", ..FakeMovie::new(1, "Ran", "1985-06-01") }],
    )
    .await;
    fake.add_show(FakeShow { logos: NO_ENGLISH, original_language: "ja", ..FakeShow::new(2, "Shogun", "2024-02-27") });
    let setup = setup(&fake).await;
    let tmdb = setup.provider(setup.add(serde_json::json!({ "api_key": KEY })).await).await;
    let logos = |pictures: &[metadata_api::Picture]| -> Vec<String> {
        pictures.iter().filter(|p| p.kind == "logo").map(|p| p.url.rsplit('/').next().unwrap().to_owned()).collect()
    };
    assert_eq!(logos(&tmdb.movie("1", "en-US").await.unwrap().unwrap().pictures), ["ja.png", "none.png"]);
    assert_eq!(logos(&tmdb.show("2", "en-US").await.unwrap().unwrap().pictures), ["ja.png", "none.png"]);

    // A refresh keeps what it has and tries again.
    fake.fail_images("movie", "1");
    fake.fail_images("tv", "2");
    let err = tmdb.movie("1", "en-US").await.unwrap_err();
    assert!(matches!(err, metadata_api::ProviderError::Unavailable(_)), "{err:?}");
    let err = tmdb.show("2", "en-US").await.unwrap_err();
    assert!(matches!(err, metadata_api::ProviderError::Unavailable(_)), "{err:?}");
}

#[tokio::test]
async fn unreadable_original_language_logos_are_left_out() {
    let fake = FakeTmdb::start(
        KEY,
        vec![FakeMovie { logos: NO_ENGLISH, original_language: "ja", ..FakeMovie::new(1, "Ran", "1985-06-01") }],
    )
    .await;
    fake.garble_images("movie", "1");
    let setup = setup(&fake).await;
    let tmdb = setup.provider(setup.add(serde_json::json!({ "api_key": KEY })).await).await;
    let movie = tmdb.movie("1", "en-US").await.unwrap().unwrap();
    let logos: Vec<&str> = movie.pictures.iter().filter(|p| p.kind == "logo").map(|p| p.url.as_str()).collect();
    assert_eq!(logos, ["https://image.tmdb.org/t/p/original/none.png"]);
}

#[tokio::test]
async fn a_shows_seasons_come_twenty_a_request() {
    let fake = FakeTmdb::start(KEY, Vec::new()).await;
    let seasons = (1..=25)
        .map(|number| FakeSeason { number, episodes: vec![FakeEpisode::new(1, "Pilot", "2001-01-01")] })
        .collect();
    fake.add_show(FakeShow { seasons, ..FakeShow::new(100, "Long Runner", "2001-01-01") });
    let setup = setup(&fake).await;
    let tmdb = setup.provider(setup.add(serde_json::json!({ "api_key": KEY })).await).await;
    let before = fake.paths().len();
    // 26 isn't one it has: left out of the answer, then asked for on its
    // own, and left out as a season it answers 404 for is.
    let asked: Vec<u32> = (1..=26).rev().collect();
    let found = tmdb.seasons("100", &asked, "en-US").await.unwrap();
    let numbers: Vec<u32> = found.iter().map(|s| s.number).collect();
    assert_eq!(numbers, (1..=25).rev().collect::<Vec<_>>(), "in the order asked");
    assert_eq!(found[0].episodes.len(), 1);
    let paths = &fake.paths()[before..];
    assert_eq!(paths, ["/3/tv/100", "/3/tv/100/season/26", "/3/tv/100"], "two batches, and the one left out");
}
