//! Querying works by what apps filter and sort by (`Catalog::query_works`,
//! `query_filters`, `works_like`): each filter in the query itself, within
//! what a profile sees.

#![allow(clippy::unwrap_used)]

use std::{collections::HashSet, sync::Arc};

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
    let db = db::migrated(&dir.path().join("bosh.db")).await;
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

/// The nearest names to a search first, by any name a title has, as
/// [`catalog::nearest_key`] ranks one; a double file's episode by its second's
/// where the profile may see that.
#[tokio::test]
async fn a_searchs_nearest_names_come_first() {
    let mut f = fixture().await;
    let film = |title, year| Movie { title, year, rating: "PG", age: 0, genres: &[], audience: 7.0 };
    let titles =
        ["Glove", "A Love", "Last Love", "Love's Labour", "Loveless", "Love", "Labour of Love", "Amour", "Love Lane"];
    for (title, year) in titles.into_iter().zip(2001..) {
        f.movie(film(title, year), LIBRARY).await;
    }
    let mut tx = f.db.write().await.unwrap();
    sqlx::raw_sql(
        "UPDATE works SET original_title = 'Love' WHERE title = 'Amour';
         INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", origin, seq) VALUES
             (x'00000000000000000000000000000a01', 'show', NULL, x'00000000000000000000000000000a01', 'en', 'Pairs',
              'pairs', NULL, 'provider', 0),
             (x'00000000000000000000000000000a02', 'season', x'00000000000000000000000000000a01',
              x'00000000000000000000000000000a01', 'en', 'Season 1', 'season 1', 1, 'provider', 0),
             (x'00000000000000000000000000000a03', 'episode', x'00000000000000000000000000000a02',
              x'00000000000000000000000000000a01', 'en', 'Lost Love', 'lost love', 1, 'provider', 0),
             (x'00000000000000000000000000000a04', 'episode', x'00000000000000000000000000000a02',
              x'00000000000000000000000000000a01', 'en', 'Love', 'love', 2, 'provider', 0);
         INSERT INTO copies (id, work_id, origin, added, seq) SELECT id, id, 'scanned', 0, 0 FROM works
             WHERE title = 'Lost Love';
         INSERT INTO copies (id, work_id, origin, added, seq, part_of)
             VALUES (x'00000000000000000000000000000a04', x'00000000000000000000000000000a04', 'scanned', 0, 0,
                     x'00000000000000000000000000000a03');
         INSERT INTO work_tags (work_id, kind, value) VALUES (x'00000000000000000000000000000a04', 'label', 'Gore');",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable)
             SELECT ?1, id, parent_id, root_id, kind, 1, 1 FROM works WHERE root_id = x'00000000000000000000000000000a01'",
    )
    .bind(LIBRARY)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let nearest =
        |term: &str| WorksQuery { search: Some(term.into()), sort: WorksSort::Nearest, ..WorksQuery::default() };
    let all = Access::everything();
    let found = f.titles(&all, nearest("love")).await;
    // "A Love" is under L, so it's the whole of a name of its own.
    let expected =
        ["Amour", "A Love", "Love", "Love Lane", "Love's Labour", "Loveless", "Labour of Love", "Last Love", "Glove"];
    assert_eq!(found, expected);
    // Every word but the last whole, and each title as near as its names are.
    let expected = ["Love Lane", "Labour of Love", "Last Love", "Love's Labour"];
    assert_eq!(f.titles(&all, nearest("love la")).await, expected);
    for term in ["love", "l", "love la", "love's lab", "of love", "lane love", "lov", "ove", "a love", "LÖVE"] {
        let query = WorksQuery { kinds: vec!["movie".into()], limit: 100, ..nearest(&catalog::alike(term)) };
        for work in f.catalog.query_works(&all, &query).await.unwrap().items {
            let other = if work.title == "Amour" { "Love" } else { &work.title };
            let names = [work.title.as_str(), &work.sort_title, other];
            assert_eq!(work.key, catalog::nearest_key("movie", names, term), "{term}: {}", work.title);
        }
    }
    let labour = f.titles(&all, nearest("labour love")).await;
    assert_eq!(labour, ["Labour of Love", "Love's Labour"], "words apart, as near by name");

    // Then as asked, and by name in one sort as in two.
    let by_year = WorksQuery { then: vec![(WorksSort::Year, true)], ..nearest("love") };
    let expected =
        ["Amour", "Love", "A Love", "Love Lane", "Loveless", "Love's Labour", "Labour of Love", "Last Love", "Glove"];
    assert_eq!(f.titles(&all, by_year).await, expected);
    let kinds = || ["movie", "show", "episode"].map(str::to_owned).to_vec();
    let by_name =
        |then: &[(WorksSort, bool)]| WorksQuery { kinds: kinds(), limit: 100, then: then.to_vec(), ..nearest("love") };
    let name = (WorksSort::Name, false);
    let ids = async |access: &Access, query: &WorksQuery| -> Vec<Uuid> {
        f.catalog.query_works(access, query).await.unwrap().items.into_iter().map(|w| w.id).collect()
    };
    let one = ids(&all, &by_name(&[name])).await;
    assert_eq!(one, ids(&all, &by_name(&[name, (WorksSort::Folders, false)])).await);

    // The double file is as near as its second's name, and hidden with it.
    let pair = Uuid::from_u128(0xa03);
    let place = |ids: &[Uuid]| ids.iter().position(|id| *id == pair);
    assert_eq!(place(&one), Some(3), "after the movies that are");
    let hidden = Access::new(None, vec![Rule { hidden: vec!["Gore".into()], ..Rule::default() }]);
    assert_eq!(place(&ids(&hidden, &by_name(&[name])).await), None);

    // Whole in letters with marks of their own, which the index splits at.
    f.movie(film("दंगल की रात", 2010), LIBRARY).await;
    f.movie(film("दंगल", 2011), LIBRARY).await;
    assert_eq!(f.titles(&all, nearest("दंगल")).await, ["दंगल", "दंगल की रात"]);

    // In fullwidth letters, as they're typed and kept.
    f.movie(film("ＳＰＹ ＧＡＭＥ", 2010), LIBRARY).await;
    f.movie(film("ＳＰＹ", 2011), LIBRARY).await;
    f.movie(film("Ａ ＳＰＹ", 2011), LIBRARY).await;
    assert_eq!(f.titles(&all, nearest("ＳＰＹ")).await, ["ＳＰＹ", "ＳＰＹ ＧＡＭＥ", "Ａ ＳＰＹ"]);

    // With nothing searched for, or nothing in it but punctuation, all are alike.
    let blank = WorksQuery { search: None, ..nearest("") };
    assert_eq!(f.titles(&all, blank).await.len(), titles.len() + 5);
    assert_eq!(f.titles(&all, nearest("&")).await, Vec::<String>::new());
}

/// A step of a query's plan: its id, its parent's, one unused and what it does.
type Step = (i64, i64, i64, String);

/// Explains the SQLx queries in `file` with `containing` in them, on a new
/// database, before SQLite has statistics.
async fn plans(file: &str, containing: &str) -> Vec<Vec<Step>> {
    let source = std::fs::read_to_string(format!("{}/src/{file}.rs", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let queries = source
        .split(r##"r#""##)
        .skip(1)
        .filter_map(|text| text.split_once(r##""#"##))
        .map(|(sql, _)| sql)
        .filter(|sql| sql.contains(containing));
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let mut plans = Vec::new();
    for query in queries {
        let explained = sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {query}"));
        plans.push(sqlx::query_as(explained).fetch_all(db.read()).await.unwrap());
    }
    plans
}

/// The plan of the one query in `file` with `containing` in it.
async fn plan(file: &str, containing: &str) -> Vec<Step> {
    let mut plans = plans(file, containing).await;
    assert_eq!(plans.len(), 1, "{file}: {containing}");
    plans.remove(0)
}

/// Seasons sorted by when they were watched read each season's episodes by
/// their parent. A database that has gathered no statistics yet, as this
/// one, took the index on the kind instead: every episode there is, once
/// for each season, 40 seconds on a large one.
#[tokio::test]
async fn a_seasons_episodes_are_read_by_their_season_without_statistics() {
    let plan = plan("queried", "season_watch AS MATERIALIZED").await;
    let within = plan.iter().find(|step| step.3 == "MATERIALIZE season_watch").unwrap().0;
    let steps: Vec<&str> = plan.iter().filter(|step| step.1 == within).map(|step| step.3.as_str()).collect();
    let episodes = steps.iter().find(|step| step.starts_with("SEARCH w ")).unwrap();
    assert!(episodes.contains("(parent_id=?"), "{steps:#?}");
}

/// How many steps of `plan` seek to a show's episodes in a library: those
/// that look for its saved watch state, and the others.
fn seeks(plan: &[Step]) -> (usize, usize) {
    let mut lookup = HashSet::new();
    let (mut in_lookup, mut elsewhere) = (0, 0);
    // A step comes after its parent.
    for (id, parent, _, does) in plan {
        let inside = does == "MATERIALIZE watch_lookup" || lookup.contains(parent);
        if inside {
            lookup.insert(id);
        }
        if does.contains("library_works_by_root (library_id=? AND root_id=? AND kind=?)") {
            *(if inside { &mut in_lookup } else { &mut elsewhere }) += 1;
        }
    }
    (in_lookup, elsewhere)
}

/// Without the library key SQLite can scan every episode for every show
/// before it finds one that plays for a restricted profile. The filter's
/// query looks for saved watch states too, which seek by the same index.
#[tokio::test]
async fn availability_and_show_cards_seek_to_the_requested_shows_without_statistics() {
    let available = plan("filtered", "WITH watch_shows").await;
    assert_eq!(seeks(&available).1, 1, "{available:#?}");
    let recount = plan("browse", "FILTER (WHERE v.copies > 0)").await;
    assert_eq!(seeks(&recount), (0, 1), "{recount:#?}");
    // Which shows are counted again without limits, from the index alone.
    let several = plan("browse", "HAVING COUNT(*) > 1").await;
    let seek = "SEARCH v USING COVERING INDEX library_works_by_work (work_id=? AND copies>?)";
    assert!(several.iter().any(|step| step.3 == seek), "{several:#?}");
}

#[tokio::test]
async fn the_daily_watch_check_seeks_to_each_show_in_the_batch() {
    let steps = plan("watch_state", "FROM show_watch k WHERE k.profile_id = ?1").await;
    let seek = "SEARCH k USING PRIMARY KEY (profile_id=? AND show_id=?)";
    assert!(steps.iter().any(|step| step.3 == seek), "{steps:#?}");
}

/// A watch state saved for other libraries is used if none of those that
/// differ has an episode of the show. Without the index named SQLite read
/// the whole of each library for each show.
#[tokio::test]
async fn saved_watch_states_seek_to_their_shows_episodes_without_statistics() {
    let mut found = 0;
    for file in ["filtered", "queried", "rules/matching", "watch_state"] {
        for plan in plans(file, "watch_shows AS (").await {
            assert_eq!(seeks(&plan).0, 1, "{file}: {plan:#?}");
            found += 1;
        }
    }
    assert_eq!(found, 6, "every query with the lookup");
}

/// Both queries visit one show at a time. A seek on the library alone
/// reads all its works for each show until SQLite gathers statistics.
#[tokio::test]
async fn home_and_metadata_seek_to_each_shows_episodes_without_statistics() {
    for (file, query) in [("shows", "COALESCE(s.refreshed, 0)"), ("browse", "PARTITION BY lw.root_id")] {
        let steps = plan(file, query).await;
        assert_eq!(seeks(&steps), (0, 1), "{file}: {steps:#?}");
    }
}
