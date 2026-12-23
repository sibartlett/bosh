//! Querying works by what apps filter and sort by (`Catalog::query_works`,
//! `query_filters`, `works_like`): each filter in the query itself, within
//! what a profile sees.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use catalog::{Access, Catalog, Rule, WorksQuery, WorksSort};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

const LIBRARY: Uuid = Uuid::from_u128(1000);
const OTHER: Uuid = Uuid::from_u128(1001);
const PERSON: Uuid = Uuid::from_u128(3000);

struct Fixture {
    _dir: tempfile::TempDir,
    db: db::Db,
    catalog: Catalog,
    next: u128,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let catalog = Catalog::new(Context::new(clock, Arc::new(SeededRandom::new(7))), db.clone());
    let mut tx = db.write().await.unwrap();
    for (id, position) in [(LIBRARY, 1), (OTHER, 2)] {
        sqlx::query(
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, 'Movies', 'movies', ?2, 'en', 'US', 0, 0)",
        )
        .bind(id)
        .bind(position)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO people (id, name, sort_name, language, seq) VALUES (?1, 'Keanu Reeves', 'reeves, keanu', 'en', 0)",
    )
    .bind(PERSON)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    Fixture { _dir: dir, db, catalog, next: 1 }
}

/// A movie: its title, year, age rating and the age it's for, genres and
/// audience rating.
struct Movie {
    title: &'static str,
    year: i64,
    rating: &'static str,
    age: i64,
    genres: &'static [&'static str],
    audience: f64,
}

impl Fixture {
    async fn movie(&mut self, movie: Movie, library: Uuid) -> Uuid {
        let id = Uuid::from_u128(self.next);
        self.next += 1;
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, content_rating, min_age,
                                audience_rating, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', ?2, ?3, ?4, ?5, ?6, ?7, 'provider', 0)",
        )
        .bind(id)
        .bind(movie.title)
        .bind(catalog::sort_title(movie.title))
        .bind(movie.year)
        .bind(movie.rating)
        .bind(movie.age)
        .bind(movie.audience)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable)
             VALUES (?1, ?2, ?2, 'movie', 1, 1)",
        )
        .bind(library)
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
        for (position, genre) in movie.genres.iter().enumerate() {
            sqlx::query("INSERT INTO work_tags (work_id, kind, value, position) VALUES (?1, 'genre', ?2, ?3)")
                .bind(id)
                .bind(genre)
                .bind(position as i64)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        id
    }

    async fn sql(&self, sql: &'static str, id: Uuid) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(sql).bind(id).bind(PERSON).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn titles(&self, access: &Access, query: WorksQuery) -> Vec<String> {
        let query = WorksQuery { kinds: vec!["movie".into()], limit: 100, ..query };
        self.catalog.query_works(access, &query).await.unwrap().items.into_iter().map(|w| w.title).collect()
    }
}

async fn movies() -> (Fixture, [Uuid; 4]) {
    let mut f = fixture().await;
    let matrix = Movie {
        title: "The Matrix",
        year: 1999,
        rating: "R",
        age: 17,
        genres: &["Action", "Science Fiction"],
        audience: 8.2,
    };
    let speed = Movie { title: "Speed", year: 1994, rating: "R", age: 17, genres: &["Action"], audience: 7.3 };
    let up = Movie { title: "Up", year: 2009, rating: "PG", age: 0, genres: &["Animation", "Family"], audience: 8.0 };
    let heat = Movie { title: "Heat", year: 1995, rating: "R", age: 17, genres: &["Crime"], audience: 7.9 };
    let ids = [
        f.movie(matrix, LIBRARY).await,
        f.movie(speed, LIBRARY).await,
        f.movie(up, LIBRARY).await,
        f.movie(heat, OTHER).await,
    ];
    for id in &ids[..2] {
        f.sql(
            "INSERT INTO credits (work_id, person_id, role, position, source) VALUES (?1, ?2, 'cast', 0, 'provider')",
            *id,
        )
        .await;
    }
    f.sql("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Favourites')", ids[2]).await;
    f.sql("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'studio', 'Pixar')", ids[2]).await;
    (f, ids)
}

#[tokio::test]
async fn each_filter_keeps_only_the_works_it_names() {
    let (f, [matrix, ..]) = movies().await;
    let all = Access::everything();
    let q = WorksQuery::default;
    let titles = |query| f.titles(&all, query);
    assert_eq!(titles(q()).await, ["Heat", "The Matrix", "Speed", "Up"], "by sort title");
    assert_eq!(titles(WorksQuery { genres: vec![vec!["action".into()]], ..q() }).await, ["The Matrix", "Speed"]);
    assert_eq!(titles(WorksQuery { genres: vec![vec!["Crime".into(), "Family".into()]], ..q() }).await, ["Heat", "Up"]);
    assert_eq!(titles(WorksQuery { studios: vec![vec!["Pixar".into()]], ..q() }).await, ["Up"]);
    assert_eq!(titles(WorksQuery { labels: vec!["Favourites".into()], ..q() }).await, ["Up"]);
    assert_eq!(titles(WorksQuery { years: vec![1994, 1995], ..q() }).await, ["Heat", "Speed"]);
    assert_eq!(titles(WorksQuery { ratings: vec!["PG".into()], ..q() }).await, ["Up"]);
    assert_eq!(titles(WorksQuery { people: vec![vec![PERSON]], ..q() }).await, ["The Matrix", "Speed"]);
    assert_eq!(titles(WorksQuery { libraries: Some(vec![OTHER]), ..q() }).await, ["Heat"]);
    assert_eq!(titles(WorksQuery { name_starts_with: Some("s".into()), ..q() }).await, ["Speed"]);
    assert_eq!(titles(WorksQuery { name_before: Some("n".into()), ..q() }).await, ["Heat", "The Matrix"]);
    assert_eq!(titles(WorksQuery { name_from: Some("n".into()), ..q() }).await, ["Speed", "Up"]);
    assert_eq!(titles(WorksQuery { except: vec![matrix], ..q() }).await, ["Heat", "Speed", "Up"]);
    assert_eq!(titles(WorksQuery { only: Some(vec![matrix]), ..q() }).await, ["The Matrix"]);
    let action = vec![vec!["Action".into()]];
    assert!(
        titles(WorksQuery { only: Some(vec![matrix]), genres: vec![vec!["Family".into()]], ..q() }).await.is_empty()
    );
    assert_eq!(titles(WorksQuery { only: Some(vec![matrix]), genres: action, ..q() }).await, ["The Matrix"]);
    assert_eq!(titles(WorksQuery { search: Some("eed".into()), ..q() }).await, ["Speed"]);
    assert!(titles(WorksQuery { genres: vec![vec!["Western".into()]], ..q() }).await.is_empty());
    // Groups of a kind keep what matches one of each.
    let both = WorksQuery { genres: vec![vec!["Action".into()], vec!["Science Fiction".into()]], ..q() };
    assert_eq!(titles(both).await, ["The Matrix"]);
    // Search finds a word's start in any case, accents too.
    assert_eq!(titles(WorksQuery { search: Some("matr".into()), ..q() }).await, ["The Matrix"]);
    // Several filters keep what all of them keep.
    let both = WorksQuery { genres: vec![vec!["Action".into()]], years: vec![1994], ..q() };
    assert_eq!(titles(both).await, ["Speed"]);
}

#[tokio::test]
async fn sorts_and_pages_are_the_querys() {
    let (f, _) = movies().await;
    let all = Access::everything();
    let sorted = |sort, descending| WorksQuery { sort, descending, ..WorksQuery::default() };
    assert_eq!(f.titles(&all, sorted(WorksSort::Year, false)).await, ["Speed", "Heat", "The Matrix", "Up"]);
    assert_eq!(f.titles(&all, sorted(WorksSort::AudienceRating, true)).await, ["The Matrix", "Up", "Heat", "Speed"]);
    assert_eq!(f.titles(&all, sorted(WorksSort::Name, true)).await, ["Up", "Speed", "The Matrix", "Heat"]);
    let page = WorksQuery { kinds: vec!["movie".into()], offset: 1, limit: 2, ..WorksQuery::default() };
    let page = f.catalog.query_works(&all, &page).await.unwrap();
    assert_eq!(page.total, 4);
    assert_eq!(page.items.iter().map(|w| w.title.as_str()).collect::<Vec<_>>(), ["The Matrix", "Speed"]);
    let past = WorksQuery { kinds: vec!["movie".into()], offset: 10, limit: 2, ..WorksQuery::default() };
    let past = f.catalog.query_works(&all, &past).await.unwrap();
    assert_eq!((past.items.len(), past.total), (0, 4), "past the end, the total still");
}

#[tokio::test]
async fn a_profiles_limits_hold_in_every_filter_and_in_the_filters_listed() {
    let (f, [matrix, _, up, _]) = movies().await;
    // An age limit of 12 in the first library only.
    let kids = Access::new(Some(vec![LIBRARY]), vec![Rule { age: Some(12), ..Rule::default() }]);
    assert_eq!(f.titles(&kids, WorksQuery::default()).await, ["Up"]);
    for query in [
        WorksQuery { genres: vec![vec!["Action".into()]], ..WorksQuery::default() },
        WorksQuery { people: vec![vec![PERSON]], ..WorksQuery::default() },
        WorksQuery { ratings: vec!["R".into()], ..WorksQuery::default() },
        WorksQuery { libraries: Some(vec![OTHER]), ..WorksQuery::default() },
        WorksQuery { search: Some("matrix".into()), ..WorksQuery::default() },
    ] {
        assert!(f.titles(&kids, query.clone()).await.is_empty(), "{query:?}");
    }
    let filters = f.catalog.query_filters(&kids, &["movie".into()], None).await.unwrap();
    assert_eq!(filters.genres, ["Animation", "Family"]);
    assert_eq!(filters.ratings, ["PG"]);
    assert_eq!(filters.years, [2009]);
    let filters = f.catalog.query_filters(&Access::everything(), &["movie".into()], Some(&[LIBRARY])).await.unwrap();
    assert_eq!(filters.genres, ["Action", "Animation", "Family", "Science Fiction"]);
    assert_eq!(filters.labels, ["Favourites"]);
    assert_eq!(f.catalog.tag_names(&kids, "genre").await.unwrap(), ["Animation", "Family"]);
    let tags = async |access: &Access, kinds: &[&str], library| {
        let kinds: Vec<String> = kinds.iter().map(|k| (*k).to_owned()).collect();
        f.catalog.tag_names_of(access, "genre", Some(&kinds), library).await.unwrap()
    };
    let all = Access::everything();
    assert_eq!(tags(&all, &["movie"], None).await, ["Action", "Animation", "Crime", "Family", "Science Fiction"]);
    assert_eq!(tags(&all, &["movie"], Some(OTHER)).await, ["Crime"]);
    assert!(tags(&all, &["show", "episode"], None).await.is_empty());
    assert_eq!(tags(&kids, &["movie", "show"], None).await, ["Animation", "Family"]);
    assert!(tags(&kids, &["movie"], Some(OTHER)).await.is_empty(), "a library it isn't given");

    // More like it: by the same person and genre, and none of what's
    // hidden, nor for what's hidden.
    let like = f.catalog.works_like(&Access::everything(), matrix, 10, catalog::BoxSetFilms::First).await.unwrap();
    assert_eq!(like.first().map(|w| w.title.as_str()), Some("Speed"));
    assert!(like.iter().all(|w| w.title != "Heat"), "another library's");
    assert!(f.catalog.works_like(&kids, matrix, 10, catalog::BoxSetFilms::First).await.unwrap().is_empty());
    assert!(
        f.catalog.works_like(&kids, up, 10, catalog::BoxSetFilms::First).await.unwrap().is_empty(),
        "nothing like it the profile sees"
    );

    // A genre is written as a work it sees has it, whatever others do.
    f.sql("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'genre', 'ANIMATION')", matrix).await;
    assert_eq!(tags(&kids, &["movie"], None).await, ["Animation", "Family"]);
    assert_eq!(f.catalog.tag_names(&kids, "genre").await.unwrap(), ["Animation", "Family"]);
}

#[tokio::test]
async fn search_finds_capitals_and_accents_beyond_ascii() {
    let mut f = fixture().await;
    let film = |title| Movie { title, year: 2001, rating: "PG", age: 0, genres: &[], audience: 7.0 };
    f.movie(film("Ärger im Revier"), LIBRARY).await;
    f.movie(film("Первый канал"), LIBRARY).await;
    let search = |term: &str| WorksQuery { search: Some(term.to_lowercase()), ..WorksQuery::default() };
    let all = Access::everything();
    assert_eq!(f.titles(&all, search("ärger")).await, ["Ärger im Revier"]);
    assert_eq!(f.titles(&all, search("arger revier")).await, ["Ärger im Revier"], "without accents, words apart");
    assert_eq!(f.titles(&all, search("первый")).await, ["Первый канал"]);
}
