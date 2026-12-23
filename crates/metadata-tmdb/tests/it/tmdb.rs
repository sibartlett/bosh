//! The TMDB integration against a local stand-in for TMDB.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use context::Context;
use integrations::{Connections, OpenFailed, Registry, Role, SecretKey};
use metadata_api::{MetadataProvider, MovieSearch, TitleList, provider_of};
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

#[tokio::test]
async fn episodes_nobody_has_translated_take_their_english_words() {
    let fake = FakeTmdb::start(KEY, Vec::new()).await;
    let episode = |number, name, overview, french| FakeEpisode {
        overview,
        translations: french,
        ..FakeEpisode::new(number, name, "2026-01-01")
    };
    let seasons = vec![
        FakeSeason { number: 1, episodes: vec![episode(1, "Pilot", "Begins.", &[("fr", "Pilote", "Ça commence.")])] },
        FakeSeason {
            number: 2,
            episodes: vec![
                episode(1, "Collide", "A collision.", &[("fr", "Collision", "Une collision.")]),
                episode(2, "Adrift", "Lost at sea.", &[("fr", "", "")]),
                episode(3, "Ashore", "Found.", &[("fr", "Le Rivage", "")]),
                episode(4, "Episode 4", "", &[("fr", "", "")]),
            ],
        },
    ];
    fake.add_show(FakeShow { seasons, ..FakeShow::new(100, "Seaward", "2025-01-01") });
    let setup = setup(&fake).await;
    let tmdb = setup.provider(setup.add(serde_json::json!({ "api_key": KEY })).await).await;
    let words = |season: &metadata_api::Season| -> Vec<(String, String)> {
        season.episodes.iter().map(|e| (e.title.clone().unwrap(), e.summary.clone().unwrap_or_default())).collect()
    };
    let expected = [
        ("Collision", "Une collision."),
        ("Adrift", "Lost at sea."),
        ("Le Rivage", "Found."),
        // English has no name for it either.
        ("Épisode 4", ""),
    ]
    .map(|(title, summary)| (title.to_owned(), summary.to_owned()));

    let before = fake.paths().len();
    let found = tmdb.seasons("100", &[1, 2], "fr-FR").await.unwrap();
    assert_eq!(words(&found[0]), [("Pilote".to_owned(), "Ça commence.".to_owned())]);
    assert_eq!(words(&found[1]), expected);
    assert_eq!(fake.paths().len() - before, 2, "once more, in English");
    let asked = fake.queries("/3/tv/100").pop().unwrap();
    assert!(asked.contains("language=en-US") && !asked.contains("season%2F1"), "only the season that lacks: {asked}");
    let alone = tmdb.season("100", 2, "fr-FR").await.unwrap().unwrap();
    assert_eq!(words(&alone), expected);

    // Nothing lacking, and a library in English: asked once.
    for (numbers, language) in [(&[1][..], "fr-FR"), (&[1, 2], "en-GB")] {
        let before = fake.paths().len();
        tmdb.seasons("100", numbers, language).await.unwrap();
        assert_eq!(fake.paths().len() - before, 1, "{language}");
    }
}

#[tokio::test]
async fn search_everywhere_finds_movies_and_shows_in_one_request_and_no_people() {
    let fake = FakeTmdb::start(
        KEY,
        vec![
            FakeMovie { overview: "A heist.", popularity: 9.0, ..heat() },
            FakeMovie { popularity: 2.0, ..FakeMovie::new(1, "Heat Wave", "1990-01-01") },
        ],
    )
    .await;
    fake.add_show(FakeShow { popularity: 5.0, ..FakeShow::new(7, "Heat Street", "2016-03-01") });
    fake.add_person(metadata_tmdb::fake::FakePerson {
        id: 3,
        name: "Heat Miser",
        biography: "",
        birthday: "",
        place_of_birth: "",
    });
    let setup = setup(&fake).await;
    let tmdb = setup.provider(setup.add(serde_json::json!({ "api_key": KEY })).await).await;
    let before = fake.paths().len();
    let found = tmdb.search_titles("heat", "en-US").await.unwrap();
    assert_eq!(&fake.paths()[before..], ["/3/search/multi"], "one request");
    let found: Vec<(&str, &str, Option<i32>)> = found.iter().map(|t| (t.kind, t.id.as_str(), t.year)).collect();
    assert_eq!(found, [("movie", "949", Some(1995)), ("show", "7", Some(2016)), ("movie", "1", Some(1990))]);
    let heat = &tmdb.search_titles("heat", "en-US").await.unwrap()[0];
    assert_eq!(heat.overview.as_deref(), Some("A heist."));
    assert_eq!(heat.poster.as_deref(), Some("https://image.tmdb.org/t/p/w780/poster949.jpg"));
    assert!(tmdb.search_titles("  ", "en-US").await.unwrap().is_empty(), "nothing asked");
}

#[tokio::test]
async fn discovers_lists_are_one_request_each_in_tmdbs_order() {
    let fake = FakeTmdb::start(KEY, vec![heat()]).await;
    fake.add_show(FakeShow::new(7, "Heat Street", "2016-03-01"));
    fake.set_list("trending/all/week", &[("tv", 7), ("movie", 949), ("movie", 949), ("person", 3)], None);
    fake.set_list("movie/upcoming", &[("movie", 12)], Some("2027-01-08"));
    let setup = setup(&fake).await;
    let tmdb = setup.provider(setup.add(serde_json::json!({ "api_key": KEY })).await).await;
    let before = fake.paths().len();
    let trending = tmdb.title_list(TitleList::Trending, 1, "en-US", Some("US")).await.unwrap();
    assert!(!trending.more, "one page");
    let found: Vec<(&str, &str)> = trending.titles.iter().map(|t| (t.kind, t.id.as_str())).collect();
    assert_eq!(found, [("show", "7"), ("movie", "949")], "each once, and no people");
    let upcoming = tmdb.title_list(TitleList::UpcomingMovies, 1, "en-US", Some("US")).await.unwrap();
    assert_eq!((upcoming.titles[0].kind, upcoming.titles[0].date.as_deref()), ("movie", Some("2027-01-08")));
    assert_eq!(&fake.paths()[before..], ["/3/trending/all/week", "/3/movie/upcoming"]);
    assert_eq!(fake.queries("/3/movie/upcoming"), ["language=en-US&region=US"]);
    // Only a country's two letters go as the region.
    tmdb.title_list(TitleList::UpcomingMovies, 1, "en-US", Some("U&S=1")).await.unwrap();
    assert_eq!(fake.queries("/3/movie/upcoming")[1], "language=en-US");
}

#[tokio::test]
async fn discovers_lists_are_asked_for_a_page_at_a_time() {
    let fake = FakeTmdb::start(KEY, vec![]).await;
    let trending: Vec<(&str, u64)> = (1..=45).map(|n| ("movie", n)).collect();
    fake.set_list("trending/all/week", &trending, None);
    let setup = setup(&fake).await;
    let tmdb = setup.provider(setup.add(serde_json::json!({ "api_key": KEY })).await).await;
    let ids = |page: &metadata_api::TitleListPage| page.titles.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    let first = tmdb.title_list(TitleList::Trending, 1, "en-US", None).await.unwrap();
    assert_eq!((first.titles.len(), first.more), (20, true));
    let third = tmdb.title_list(TitleList::Trending, 3, "en-US", None).await.unwrap();
    assert_eq!((ids(&third), third.more), ((41..=45).map(|n| n.to_string()).collect(), false));
    // The first page is asked for as TMDB's own, the rest by number.
    assert_eq!(fake.queries("/3/trending/all/week"), ["language=en-US", "language=en-US&page=3"]);
}

#[tokio::test]
async fn popular_is_whats_popular_in_the_language_asked_for() {
    let fake = FakeTmdb::start(
        KEY,
        vec![heat(), FakeMovie { original_language: "tr", ..FakeMovie::new(80, "Kış Uykusu", "2014-06-13") }],
    )
    .await;
    fake.add_show(FakeShow { original_language: "ko", ..FakeShow::new(8, "Squid Game", "2021-09-17") });
    fake.add_show(FakeShow::new(7, "Heat Street", "2016-03-01"));
    // Talk, news, soap and reality TV aren't Popular's.
    fake.add_show(FakeShow { genres: &["Talk"], ..FakeShow::new(9, "Late Night", "2014-02-17") });
    fake.add_show(FakeShow { genres: &["Comedy", "Reality"], ..FakeShow::new(10, "Bake Off", "2010-08-17") });
    fake.add_show(FakeShow { genres: &["Drama"], ..FakeShow::new(11, "The Wire", "2002-06-02") });
    // TMDB's popular lists are the world's: Bosh asks for those made in
    // its language instead.
    fake.set_list("discover/movie", &[("movie", 80), ("movie", 949)], None);
    fake.set_list("discover/tv", &[("tv", 9), ("tv", 8), ("tv", 7), ("tv", 10), ("tv", 11)], None);
    let setup = setup(&fake).await;
    let tmdb = setup.provider(setup.add(serde_json::json!({ "api_key": KEY })).await).await;
    let movies = tmdb.title_list(TitleList::PopularMovies, 1, "en-US", Some("US")).await.unwrap();
    assert_eq!(movies.titles.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["949"]);
    let shows = tmdb.title_list(TitleList::PopularShows, 1, "en-US", Some("US")).await.unwrap();
    assert_eq!(shows.titles.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["7", "11"]);
    let asked = "language=en-US&sort_by=popularity.desc&include_adult=false&with_original_language=en&region=US";
    assert_eq!(fake.queries("/3/discover/movie"), [asked]);
    let shows_asked = "language=en-US&sort_by=popularity.desc&include_adult=false&with_original_language=en\
                       &without_genres=10763|10764|10766|10767&region=US";
    assert_eq!(fake.queries("/3/discover/tv"), [shows_asked]);
    // Norwegian written either way is TMDB's `no`.
    tmdb.title_list(TitleList::PopularMovies, 1, "nb-NO", Some("NO")).await.unwrap();
    assert!(fake.queries("/3/discover/movie")[1].contains("with_original_language=no&"));
    // As Hebrew's old code, and Cantonese.
    tmdb.title_list(TitleList::PopularMovies, 1, "iw-IL", None).await.unwrap();
    assert!(fake.queries("/3/discover/movie")[2].ends_with("with_original_language=he"));
    tmdb.title_list(TitleList::PopularMovies, 1, "yue-HK", None).await.unwrap();
    assert!(fake.queries("/3/discover/movie")[3].ends_with("with_original_language=cn"));
}

#[tokio::test]
async fn a_titles_own_details_give_a_shows_seasons() {
    let fake = FakeTmdb::start(KEY, vec![FakeMovie { overview: "A heist.", ..heat() }]).await;
    let seasons = [0, 1, 2]
        .into_iter()
        .map(|number| FakeSeason { number, episodes: vec![FakeEpisode::new(1, "Pilot", "2001-01-01")] })
        .collect();
    fake.add_show(FakeShow { seasons, ..FakeShow::new(100, "Long Runner", "2001-01-01") });
    let setup = setup(&fake).await;
    let tmdb = setup.provider(setup.add(serde_json::json!({ "api_key": KEY })).await).await;
    let movie = tmdb.title("movie", "949", "en-US").await.unwrap().unwrap();
    assert_eq!((movie.kind, movie.title.as_str(), movie.year), ("movie", "Heat", Some(1995)));
    assert_eq!(movie.overview.as_deref(), Some("A heist."));
    assert_eq!(movie.seasons, None);
    let show = tmdb.title("show", "100", "en-US").await.unwrap().unwrap();
    assert_eq!((show.kind, show.title.as_str()), ("show", "Long Runner"));
    assert_eq!(show.seasons, Some(vec![1, 2]), "specials left out");
    assert_eq!(tmdb.title("movie", "5", "en-US").await.unwrap(), None);
    assert_eq!(tmdb.title("person", "949", "en-US").await.unwrap(), None);
    assert_eq!(tmdb.title("movie", "../x", "en-US").await.unwrap(), None, "not an id: never asked");
}

#[tokio::test]
async fn a_persons_titles_come_with_them_in_one_request() {
    use metadata_tmdb::fake::{FakePart, FakePerson};
    let fake = FakeTmdb::start(KEY, vec![heat()]).await;
    fake.add_person(FakePerson {
        id: 380,
        name: "Robert De Niro",
        biography: "An actor.",
        birthday: "1943-08-17",
        place_of_birth: "New York City",
    });
    fake.add_show(FakeShow::new(7, "A Show", "2016-03-01"));
    fake.set_credits(
        380,
        &[
            ("movie", 949, FakePart::Cast("Neil McCauley")),
            ("movie", 949, FakePart::Cast("Neil McCauley")),
            ("tv", 7, FakePart::Cast("Himself")),
            ("movie", 500, FakePart::Crew("Director")),
            ("movie", 501, FakePart::Crew("Gaffer")),
        ],
    );
    let setup = setup(&fake).await;
    let tmdb = setup.provider(setup.add(serde_json::json!({ "api_key": KEY })).await).await;
    let before = fake.paths().len();
    let (person, titles) = tmdb.person_with_titles("380", "en").await.unwrap().unwrap();
    assert_eq!(&fake.paths()[before..], ["/3/person/380"], "one request");
    assert_eq!(person.name, "Robert De Niro");
    let parts: Vec<(&str, &str, &str, Option<&str>)> =
        titles.iter().map(|t| (t.title.kind, t.title.id.as_str(), t.role, t.character.as_deref())).collect();
    assert_eq!(
        parts,
        [
            ("movie", "949", "cast", Some("Neil McCauley")),
            ("show", "7", "cast", Some("Himself")),
            ("movie", "500", "director", None),
        ],
        "each part once, and only the jobs a work's page shows"
    );
    assert_eq!(tmdb.person_with_titles("9", "en").await.unwrap(), None);
}

#[tokio::test]
async fn a_works_recommendations_come_with_their_titles() {
    let fake = FakeTmdb::start(KEY, vec![heat(), FakeMovie::new(8195, "Ronin", "1998-09-25")]).await;
    fake.set_related("movie", 949, &[8195, 77], &[8195]);
    let setup = setup(&fake).await;
    let tmdb = setup.provider(setup.add(serde_json::json!({ "api_key": KEY })).await).await;
    let related = tmdb.movie("949", "en-US").await.unwrap().unwrap().related.unwrap();
    assert_eq!(related.recommended, ["8195", "77"]);
    let titles: Vec<(&str, &str, Option<i32>)> =
        related.recommended_titles.iter().map(|t| (t.kind, t.title.as_str(), t.year)).collect();
    assert_eq!(titles, [("movie", "Ronin", Some(1998))], "one TMDB gave no title for is passed over");
    let asked = tmdb.related("movie", "949", "en-US").await.unwrap().unwrap();
    assert_eq!(asked.recommended_titles, related.recommended_titles, "asked on its own alike");
}
