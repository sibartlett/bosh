//! Requests' rows (catalog.md#requests-rows): TMDB's lists kept for the
//! day, and More like what you requested, of titles that aren't here only,
//! each row counted after what's here and what can't be requested is left
//! out. The fixture is Home's rows' too (`home_rows`).

#![allow(clippy::unwrap_used)]

use std::{sync::Arc, time::Duration};

use Bind::{Id, Int, MaybeInt, Real, Text};
use catalog::{
    Catalog, Fetched, NewTitle, REQUESTS_LIST_AT_MOST, RequestsRow, RequestsRowKind, RequestsRowTitle,
    TMDB_LISTS_EVERY_MS, TmdbLists,
};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

pub(crate) const LIBRARY: Uuid = Uuid::from_u128(1000);
pub(crate) const OTHER: Uuid = Uuid::from_u128(1001);
const ACCOUNT: Uuid = Uuid::from_u128(2000);
pub(crate) const ALEX: Uuid = Uuid::from_u128(0xa1);
/// 2026-11-18.
const NOW_SECS: u64 = 1_795_000_000;

pub(crate) struct Fixture {
    _dir: tempfile::TempDir,
    pub(crate) db: db::Db,
    pub(crate) catalog: Catalog,
    pub(crate) clock: Arc<ManualClock>,
    pub(crate) context: Context,
}

pub(crate) async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(NOW_SECS));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let catalog = Catalog::new(context.clone(), db.clone());
    let mut tx = db.write().await.unwrap();
    for (id, name, kind, position) in [(LIBRARY, "Movies", "movies", 1), (OTHER, "Shows", "shows", 2)] {
        sqlx::query(
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, ?2, ?3, ?4, 'en', 'US', 0, 0)",
        )
        .bind(id)
        .bind(name)
        .bind(kind)
        .bind(position)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, 'household', 0)")
        .bind(ACCOUNT)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'P', 3, 1, 0)")
        .bind(ALEX)
        .bind(ACCOUNT)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    Fixture { _dir: dir, db, catalog, clock, context }
}

pub(crate) fn title(kind: &str, tmdb: u32, date: &str) -> NewTitle {
    NewTitle {
        kind: kind.into(),
        tmdb: tmdb.to_string(),
        title: format!("Title {tmdb}"),
        date: Some(date.into()),
        year: date.get(..4).and_then(|y| y.parse().ok()),
        overview: None,
        poster_url: None,
        seasons: None,
    }
}

pub(crate) fn titles(kind: &str, ids: impl IntoIterator<Item = u32>, date: &str) -> Vec<NewTitle> {
    ids.into_iter().map(|id| title(kind, id, date)).collect()
}

impl Fixture {
    pub(crate) async fn exec(&self, sql: &'static str, binds: &[Bind<'_>]) {
        let mut tx = self.db.write().await.unwrap();
        let mut query = sqlx::query(sql);
        for bind in binds {
            query = match bind {
                Bind::Id(id) => query.bind(**id),
                Bind::Text(text) => query.bind((*text).to_owned()),
                Bind::Int(n) => query.bind(*n),
                Bind::Real(n) => query.bind(*n),
                Bind::MaybeInt(n) => query.bind(*n),
            };
        }
        query.execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    /// A film here in the movies library, TMDB's `tmdb`, rated 8 by 500,
    /// a thriller from A24.
    pub(crate) async fn film(&self, n: u32) -> Uuid {
        let id = self.film_of(n, &["Thriller"], Some((8.0, 500))).await;
        self.exec("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'studio', 'A24')", &[Id(&id)]).await;
        id
    }

    /// A film here in the movies library, TMDB's `n`, from 20`n`, of
    /// `genres`, rated as `rating` has it (a rating and its votes).
    pub(crate) async fn film_of(&self, n: u32, genres: &[&str], rating: Option<(f64, i64)>) -> Uuid {
        let id = Uuid::from_u128(u128::from(n) + 10_000);
        let name = format!("Film {n}");
        let date = format!("20{:02}-01-01", n % 100);
        let (score, votes) = rating.unzip();
        self.exec(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, date, year, origin, seq,
                                audience_rating, audience_votes, added)
             VALUES (?1, 'movie', ?1, 'en', ?2, ?2, ?3, 2000, 'provider', 0, ?4, ?5, ?6)",
            &[Id(&id), Text(&name), Text(&date), Real(score), MaybeInt(votes), Int(self.now_ms())],
        )
        .await;
        self.exec(
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added_seq)
             VALUES (?1, ?2, ?2, 'movie', 1, 1, (SELECT value + 1 FROM catalog_seq WHERE id = 1))",
            &[Id(&LIBRARY), Id(&id)],
        )
        .await;
        self.exec("UPDATE catalog_seq SET value = value + 1 WHERE id = 1", &[]).await;
        let tmdb = n.to_string();
        self.exec(
            "INSERT INTO work_ids (provider, kind, value, work_id) VALUES ('tmdb', 'movie', ?1, ?2)",
            &[Text(&tmdb), Id(&id)],
        )
        .await;
        for genre in genres {
            self.exec("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'genre', ?2)", &[Id(&id), Text(genre)])
                .await;
        }
        id
    }

    pub(crate) async fn films(&self, ns: impl IntoIterator<Item = u32>) -> Vec<Uuid> {
        let mut ids = Vec::new();
        for n in ns {
            ids.push(self.film(n).await);
        }
        ids
    }

    pub(crate) async fn watched(&self, work: Uuid, at: i64) {
        self.exec(
            "INSERT INTO work_states (profile_id, work_id, watched, times_watched, last_watched, seq)
             VALUES (?1, ?2, 1, 1, ?3, 1)",
            &[Id(&ALEX), Id(&work), Int(at)],
        )
        .await;
    }

    /// The clock's time, ms since 1970.
    pub(crate) fn now_ms(&self) -> i64 {
        i64::try_from(context::Clock::now(&*self.clock).duration_since(std::time::UNIX_EPOCH).unwrap().as_millis())
            .unwrap()
    }

    async fn rows(&self, kinds: &[&str]) -> Vec<RequestsRow> {
        self.catalog.requests_rows(ALEX, kinds).await.unwrap()
    }

    /// A row's whole list's TMDB ids, as its See all gives it.
    async fn list(&self, kinds: &[&str], kind: RequestsRowKind) -> Vec<String> {
        listed(&self.catalog.requests_list(ALEX, kinds, kind).await.unwrap())
    }

    /// A request of Alex's for `work`, made at `made`.
    async fn requested(&self, work: Uuid, made: i64) {
        let id = Uuid::from_u128(work.as_u128() + 1_000_000);
        self.exec(
            "INSERT INTO requests (id, profile_id, work_id, library_id, connection_id, episodes, made, seq,
                                   title_id)
             VALUES (?1, ?2, ?3, ?4, ?4, 'all', ?5, 1, 1)",
            &[Id(&id), Id(&ALEX), Id(&work), Id(&LIBRARY), Int(made)],
        )
        .await;
    }
}

/// A value a query is bound to.
pub(crate) enum Bind<'a> {
    Id(&'a Uuid),
    Text(&'a str),
    Int(i64),
    /// A number, or NULL.
    Real(Option<f64>),
    /// A whole number, or NULL.
    MaybeInt(Option<i64>),
}

fn kinds(rows: &[RequestsRow]) -> Vec<RequestsRowKind> {
    rows.iter().map(|r| r.kind).collect()
}

/// A row's titles' TMDB ids.
fn shown(row: &RequestsRow) -> Vec<String> {
    listed(&row.titles)
}

fn listed(titles: &[RequestsRowTitle]) -> Vec<String> {
    titles.iter().map(|t| t.title.tmdb.clone()).collect()
}

fn ids(ns: impl IntoIterator<Item = u32>) -> Vec<String> {
    ns.into_iter().map(|n| n.to_string()).collect()
}

const BOTH: &[&str] = &["movie", "show"];

/// Ten films here (TMDB's 1 to 10); trending 1, 2 and six films and a show
/// not here; six popular not here; six films coming next month, and one
/// gone by.
async fn server() -> Fixture {
    let f = fixture().await;
    f.films(1..=10).await;
    let mut trending = titles("movie", [1, 101, 2, 102, 103, 104, 105, 106], "2026-01-01");
    trending.push(title("show", 107, "2025-01-01"));
    let mut upcoming = titles("movie", 301..=306, "2026-12-20");
    upcoming.push(title("movie", 307, "2026-11-01"));
    let lists = TmdbLists { trending, popular: titles("movie", 201..=206, "2024-01-01"), upcoming };
    f.catalog.keep_tmdb_lists(&Fetched::Lists(lists)).await.unwrap();
    f
}

#[tokio::test]
async fn the_rows_hold_titles_that_arent_here_in_tmdbs_order() {
    let f = server().await;
    let rows = f.rows(BOTH).await;
    assert_eq!(kinds(&rows), [RequestsRowKind::Trending, RequestsRowKind::Popular, RequestsRowKind::Cinemas]);
    assert_eq!(shown(&rows[0]), ids([101, 102, 103, 104, 105, 106, 107]), "nothing here");
    assert_eq!(shown(&rows[1]), ids(201..=206));
    // Only what's still to come, the soonest first, each with its date.
    assert_eq!(shown(&rows[2]), ids(301..=306));
    assert!(rows[2].titles.iter().all(|t| t.out.as_deref() == Some("2026-12-20")));
    assert!(rows[0].titles.iter().all(|t| t.out.is_none()));
}

#[tokio::test]
async fn kinds_nothing_takes_requests_for_are_left_out() {
    let f = server().await;
    let rows = f.rows(&["movie"]).await;
    assert_eq!(shown(&rows[0]), ids(101..=106), "no shows with only Radarr");
    // With only Sonarr, one show: no row, and no Coming to cinemas.
    assert!(f.rows(&["show"]).await.is_empty());
}

#[tokio::test]
async fn a_title_that_arrives_or_is_requested_leaves_the_rows() {
    let f = server().await;
    f.film(101).await;
    // A work left after a removal has neither a library nor a request.
    let requested = Uuid::from_u128(77_000);
    f.exec(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (?1, 'movie', ?1, 'en', 'Asked', 'Asked', 'provider', 0)",
        &[Id(&requested)],
    )
    .await;
    f.exec(
        "INSERT INTO work_ids (provider, kind, value, work_id) VALUES ('tmdb', 'movie', '102', ?1)",
        &[Id(&requested)],
    )
    .await;
    assert_eq!(shown(&f.rows(BOTH).await[0]), ids(102..=107), "still requestable");
    f.requested(requested, f.now_ms()).await;
    let rows = f.rows(BOTH).await;
    assert_eq!(kinds(&rows)[0], RequestsRowKind::Popular, "five left: too few for a row");
    assert_eq!(f.rows(&["movie"]).await.len(), 2);
}

#[tokio::test]
async fn more_like_what_you_requested_takes_from_each_latest_request_in_turn() {
    let f = server().await;
    let films = f.films(11..=12).await;
    f.exec(
        "INSERT INTO work_related (work_id, list, position, provider, value) VALUES
             (?1, 'recommended', 0, 'tmdb', '401'), (?1, 'recommended', 1, 'tmdb', '402'),
             (?1, 'recommended', 2, 'tmdb', '403'), (?1, 'recommended', 3, 'tmdb', '1')",
        &[Id(&films[0])],
    )
    .await;
    f.exec(
        "INSERT INTO work_related (work_id, list, position, provider, value) VALUES
             (?1, 'recommended', 0, 'tmdb', '411'), (?1, 'recommended', 1, 'tmdb', '401'),
             (?1, 'recommended', 2, 'tmdb', '412'), (?1, 'recommended', 3, 'tmdb', '413')",
        &[Id(&films[1])],
    )
    .await;
    f.catalog.keep_titles(&titles("movie", [401, 402, 403, 411, 412, 413], "2020-01-01")).await.unwrap();
    f.requested(films[0], f.now_ms() - 2000).await;
    f.requested(films[1], f.now_ms() - 1000).await;
    let rows = f.rows(BOTH).await;
    let like = rows.iter().find(|r| r.kind == RequestsRowKind::LikeRequested).unwrap();
    // The latest request's first, each title once; Film 1 is here.
    assert_eq!(shown(like), ids([411, 401, 402, 412, 403, 413]));
    assert_eq!(*kinds(&rows).last().unwrap(), RequestsRowKind::LikeRequested);
}

#[tokio::test]
async fn the_lists_are_fetched_daily_and_kept_while_tmdb_fails() {
    let f = server().await;
    assert!(!f.catalog.tmdb_lists_due().await.unwrap());
    f.clock.advance(Duration::from_millis(u64::try_from(TMDB_LISTS_EVERY_MS).unwrap()));
    assert!(f.catalog.tmdb_lists_due().await.unwrap());
    f.catalog.keep_tmdb_lists(&Fetched::Failed).await.unwrap();
    assert!(!f.catalog.tmdb_lists_due().await.unwrap(), "asked again in an hour");
    let rows = f.rows(BOTH).await;
    assert_eq!(shown(&rows[0])[0], "101", "yesterday's lists stay");
    f.clock.advance(Duration::from_secs(60 * 60));
    assert!(f.catalog.tmdb_lists_due().await.unwrap());
    f.catalog.keep_tmdb_lists(&Fetched::NoTmdb).await.unwrap();
    assert!(f.rows(BOTH).await.is_empty(), "with no TMDB connection, the lists go");
}

#[tokio::test]
async fn a_fresh_server_is_due() {
    let f = fixture().await;
    assert!(f.catalog.tmdb_lists_due().await.unwrap());
    f.catalog.keep_tmdb_lists(&Fetched::Failed).await.unwrap();
    assert!(f.rows(BOTH).await.is_empty());
    assert!(!f.catalog.tmdb_lists_due().await.unwrap(), "TMDB is asked again in an hour");
}

#[tokio::test]
async fn the_lists_titles_are_kept_past_a_week() {
    let f = server().await;
    f.clock.advance(Duration::from_millis(u64::try_from(catalog::TITLES_KEPT_MS * 2).unwrap()));
    f.catalog.forget_stale_titles("movie", "1").await.unwrap();
    assert!(f.catalog.title_not_here("movie", "101").await.unwrap().is_some());
}

#[tokio::test]
async fn a_title_leading_a_row_above_moves_to_the_end_of_the_rows_below() {
    let f = fixture().await;
    let trending = titles("movie", 101..=106, "2026-01-01");
    let mut popular = titles("movie", [101, 102], "2026-01-01");
    popular.extend(titles("movie", 201..=206, "2024-01-01"));
    let lists = TmdbLists { trending, popular, upcoming: Vec::new() };
    f.catalog.keep_tmdb_lists(&Fetched::Lists(lists)).await.unwrap();
    let rows = f.rows(BOTH).await;
    let popular = rows.iter().find(|r| r.kind == RequestsRowKind::Popular).unwrap();
    assert_eq!(shown(popular), ids((201..=206).chain([101, 102])));
}

#[tokio::test]
async fn coming_to_cinemas_stays_soonest_first_though_trending_led_with_its_films() {
    let f = fixture().await;
    let upcoming: Vec<NewTitle> = (1..=6).map(|d| title("movie", 300 + d, &format!("2026-12-{:02}", 19 + d))).collect();
    let lists = TmdbLists {
        // Two of its films lead Trending.
        trending: titles("movie", [303, 304, 101, 102, 103, 104], "2026-01-01"),
        popular: titles("movie", 201..=206, "2024-01-01"),
        upcoming,
    };
    f.catalog.keep_tmdb_lists(&Fetched::Lists(lists)).await.unwrap();
    let rows = f.rows(BOTH).await;
    assert_eq!(kinds(&rows), [RequestsRowKind::Trending, RequestsRowKind::Popular, RequestsRowKind::Cinemas]);
    assert_eq!(shown(&rows[2]), ids(301..=306));
}

#[tokio::test]
async fn coming_to_cinemas_counts_today_in_the_servers_time_zone() {
    let f = fixture().await;
    // It's 11:06 on 2026-11-18 in UTC, and already the 19th on Kiritimati.
    let upcoming = titles("movie", 301..=306, "2026-11-18");
    let lists = TmdbLists { upcoming, ..TmdbLists::default() };
    f.catalog.keep_tmdb_lists(&Fetched::Lists(lists)).await.unwrap();
    assert_eq!(kinds(&f.rows(BOTH).await), [RequestsRowKind::Cinemas], "today, in UTC");
    f.context.set_zone(context::Zone::named("Pacific/Kiritimati").unwrap());
    assert!(f.rows(BOTH).await.is_empty(), "yesterday on Kiritimati");
}

#[tokio::test]
async fn see_all_gives_a_rows_whole_list_by_its_rules() {
    let f = fixture().await;
    f.films([1005, 1050]).await;
    // A hundred and fifty listed: a film here and a show among them.
    let mut trending = titles("movie", 1000..1150, "2026-01-01");
    trending[20] = title("show", 1020, "2025-01-01");
    let popular = titles("movie", [1000, 1001], "2026-01-01")
        .into_iter()
        .chain(titles("movie", 2001..2007, "2024-01-01"))
        .collect();
    let lists = TmdbLists { trending, popular, upcoming: Vec::new() };
    f.catalog.keep_tmdb_lists(&Fetched::Lists(lists)).await.unwrap();
    let trending = f.list(&["movie"], RequestsRowKind::Trending).await;
    assert_eq!(trending.len(), REQUESTS_LIST_AT_MOST, "at most a hundred");
    let expected: Vec<String> =
        ids((1000..1150).filter(|n| ![1005, 1020, 1050].contains(n))).into_iter().take(REQUESTS_LIST_AT_MOST).collect();
    assert_eq!(trending, expected, "nothing here, no shows with only Radarr, in TMDB's order");
    let row = &f.rows(&["movie"]).await[0];
    assert_eq!(shown(row), expected[..20], "the row is the list's first 20");
    // Popular's row moves Trending's first line back; its own list doesn't.
    let popular = f.list(&["movie"], RequestsRowKind::Popular).await;
    assert_eq!(popular, ids([1000, 1001].into_iter().chain(2001..2007)));
    let row = f.rows(&["movie"]).await.into_iter().find(|r| r.kind == RequestsRowKind::Popular).unwrap();
    assert_eq!(shown(&row), ids((2001..2007).chain([1000, 1001])));
    // However few: a list too short for a row is still listed.
    f.films(2001..2004).await;
    assert!(f.rows(&["movie"]).await.iter().all(|r| r.kind != RequestsRowKind::Popular));
    assert_eq!(f.list(&["movie"], RequestsRowKind::Popular).await, ids([1000, 1001, 2004, 2005, 2006]));
    // A kind nothing takes requests for lists nothing.
    assert!(f.list(&["show"], RequestsRowKind::Popular).await.is_empty());
}

#[tokio::test]
async fn see_all_keeps_coming_to_cinemas_soonest_first_with_dates() {
    let f = server().await;
    let titles = f.catalog.requests_list(ALEX, BOTH, RequestsRowKind::Cinemas).await.unwrap();
    assert_eq!(listed(&titles), ids(301..=306), "what's gone by left out");
    assert!(titles.iter().all(|t| t.out.as_deref() == Some("2026-12-20")));
    let trending = f.catalog.requests_list(ALEX, BOTH, RequestsRowKind::Trending).await.unwrap();
    assert!(trending.iter().all(|t| t.out.is_none()));
}

#[tokio::test]
async fn see_all_of_more_like_what_you_requested_gathers_sixty() {
    let f = server().await;
    let films = f.films(11..=15).await;
    // Five requests, each with twenty recommendations of its own.
    for (i, film) in films.iter().enumerate() {
        let from = 500 + u32::try_from(i).unwrap() * 100;
        for (position, tmdb) in (from..from + 20).enumerate() {
            let (position, tmdb) = (i64::try_from(position).unwrap(), tmdb.to_string());
            f.exec(
                "INSERT INTO work_related (work_id, list, position, provider, value)
                 VALUES (?1, 'recommended', ?2, 'tmdb', ?3)",
                &[Id(film), Int(position), Text(&tmdb)],
            )
            .await;
        }
        f.catalog.keep_titles(&titles("movie", from..from + 20, "2020-01-01")).await.unwrap();
        f.requested(*film, f.now_ms() - 10_000 + i64::try_from(i).unwrap()).await;
    }
    let like = f.list(BOTH, RequestsRowKind::LikeRequested).await;
    assert_eq!(like.len(), catalog::LIKE_REQUESTED_AT_MOST);
    // The latest request's first, then each in turn.
    assert_eq!(like[..6], ids([900, 800, 700, 600, 500, 901]));
}

#[tokio::test]
async fn a_list_is_kept_to_two_hundred() {
    let f = fixture().await;
    let lists = TmdbLists { trending: titles("movie", 1000..1300, "2026-01-01"), ..TmdbLists::default() };
    f.catalog.keep_tmdb_lists(&Fetched::Lists(lists)).await.unwrap();
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM tmdb_list_entries WHERE list = 'trending'")
        .fetch_one(f.db.read())
        .await
        .unwrap();
    assert_eq!(kept, 200, "a hundred of each of Popular's kinds, at most, whatever TMDB gives");
    assert_eq!(f.list(BOTH, RequestsRowKind::Trending).await.len(), REQUESTS_LIST_AT_MOST);
}

#[tokio::test]
async fn coming_to_cinemas_is_tmdbs_most_popular_twenty_put_soonest_first() {
    let f = fixture().await;
    // TMDB's most popular 20 come out in January; 20 more come out sooner.
    let mut upcoming = titles("movie", 401..=420, "2027-01-15");
    upcoming.extend(titles("movie", 501..=520, "2026-12-01"));
    upcoming[19].date = Some("2027-01-02".into());
    let lists = TmdbLists { upcoming, ..TmdbLists::default() };
    f.catalog.keep_tmdb_lists(&Fetched::Lists(lists)).await.unwrap();
    let rows = f.rows(BOTH).await;
    let row = rows.iter().find(|r| r.kind == RequestsRowKind::Cinemas).unwrap();
    assert_eq!(shown(row), ids([420].into_iter().chain(401..=419)), "the most popular, the soonest first");
    // See all has them all, the soonest first; on one day, in TMDB's order.
    let list = f.list(BOTH, RequestsRowKind::Cinemas).await;
    assert_eq!(list, ids((501..=520).chain([420]).chain(401..=419)));
}

#[tokio::test]
async fn a_row_says_whether_its_list_holds_more_than_it_shows() {
    let f = fixture().await;
    // Trending 21 not here, Popular exactly 20, Coming to cinemas 6.
    let lists = TmdbLists {
        trending: titles("movie", 1000..1021, "2026-01-01"),
        popular: titles("movie", 2000..2020, "2024-01-01"),
        upcoming: titles("movie", 3000..3006, "2026-12-20"),
    };
    f.catalog.keep_tmdb_lists(&Fetched::Lists(lists)).await.unwrap();
    let more = |rows: &[RequestsRow]| rows.iter().map(|r| (r.kind, r.more)).collect::<Vec<_>>();
    let rows = f.rows(BOTH).await;
    assert_eq!(
        more(&rows),
        [(RequestsRowKind::Trending, true), (RequestsRowKind::Popular, false), (RequestsRowKind::Cinemas, false)]
    );
    assert_eq!(rows[0].titles.len(), 20);
    // One of Trending's arrives: its list is the row's 20, no more.
    f.film(1003).await;
    assert!(!f.rows(BOTH).await[0].more);
}
