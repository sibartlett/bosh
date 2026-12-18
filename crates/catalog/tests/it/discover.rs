//! Discover (catalog.md#discover): the lists worked out for the day, TMDB's
//! matched to works here by their ids first, the profile's Access and what
//! it watched applied on every visit, and the thresholds counted after.

#![allow(clippy::unwrap_used)]

use std::{sync::Arc, time::Duration};

use Bind::{Id, Int, MaybeInt, Real, Text};
use catalog::{
    Access, Catalog, DISCOVER_EVERY_MS, DiscoverEntry, DiscoverKind, DiscoverLists, DiscoverRow, Fetched, NewTitle,
};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

const LIBRARY: Uuid = Uuid::from_u128(1000);
const OTHER: Uuid = Uuid::from_u128(1001);
const ACCOUNT: Uuid = Uuid::from_u128(2000);
const ALEX: Uuid = Uuid::from_u128(0xa1);
/// 2026-11-18.
const NOW_SECS: u64 = 1_795_000_000;

struct Fixture {
    _dir: tempfile::TempDir,
    db: db::Db,
    catalog: Catalog,
    clock: Arc<ManualClock>,
    context: Context,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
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

fn title(kind: &str, tmdb: u32, date: &str) -> NewTitle {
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

fn titles(kind: &str, ids: impl IntoIterator<Item = u32>, date: &str) -> Vec<NewTitle> {
    ids.into_iter().map(|id| title(kind, id, date)).collect()
}

impl Fixture {
    async fn exec(&self, sql: &'static str, binds: &[Bind<'_>]) {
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
    async fn film(&self, n: u32) -> Uuid {
        let id = self.film_of(n, &["Thriller"], Some((8.0, 500))).await;
        self.exec("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'studio', 'A24')", &[Id(&id)]).await;
        id
    }

    /// A film here in the movies library, TMDB's `n`, from 20`n`, of
    /// `genres`, rated as `rating` has it (a rating and its votes).
    async fn film_of(&self, n: u32, genres: &[&str], rating: Option<(f64, i64)>) -> Uuid {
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

    async fn films(&self, ns: impl IntoIterator<Item = u32>) -> Vec<Uuid> {
        let mut ids = Vec::new();
        for n in ns {
            ids.push(self.film(n).await);
        }
        ids
    }

    async fn watched(&self, work: Uuid, at: i64) {
        self.exec(
            "INSERT INTO work_states (profile_id, work_id, watched, times_watched, last_watched, seq)
             VALUES (?1, ?2, 1, 1, ?3, 1)",
            &[Id(&ALEX), Id(&work), Int(at)],
        )
        .await;
    }

    /// The clock's time, ms since 1970.
    fn now_ms(&self) -> i64 {
        i64::try_from(context::Clock::now(&*self.clock).duration_since(std::time::UNIX_EPOCH).unwrap().as_millis())
            .unwrap()
    }

    async fn rows(&self, access: &Access, beyond: bool) -> Vec<DiscoverRow> {
        self.catalog.discover(access, ALEX, beyond).await.unwrap()
    }
}

/// A value a query is bound to.
enum Bind<'a> {
    Id(&'a Uuid),
    Text(&'a str),
    Int(i64),
    /// A number, or NULL.
    Real(Option<f64>),
    /// A whole number, or NULL.
    MaybeInt(Option<i64>),
}

fn kinds(rows: &[DiscoverRow]) -> Vec<DiscoverKind> {
    rows.iter().map(|r| r.kind).collect()
}

/// A row's titles: a work's id, or a title's TMDB id.
fn shown(row: &DiscoverRow) -> Vec<String> {
    row.entries
        .iter()
        .map(|e| match e {
            DiscoverEntry::Work(id) => id.to_string(),
            DiscoverEntry::NotHere(t) => format!("tmdb:{}", t.tmdb),
        })
        .collect()
}

/// Ten films here (TMDB's 1 to 10); trending 1, 2, 3 and five not here;
/// six popular not here; six films coming next month, and one gone by.
async fn server() -> (Fixture, Vec<Uuid>) {
    let f = fixture().await;
    let films = f.films(1..=10).await;
    let mut trending = titles("movie", [1, 101, 2, 102, 3], "2026-01-01");
    trending.extend(titles("show", [103, 104, 105], "2025-01-01"));
    let mut upcoming = titles("movie", 301..=306, "2026-12-20");
    upcoming.push(title("movie", 307, "2026-11-01"));
    let lists = DiscoverLists { trending, popular: titles("movie", 201..=206, "2024-01-01"), upcoming };
    f.catalog.work_out_discover(Fetched::Lists(lists), true).await.unwrap();
    (f, films)
}

#[tokio::test]
async fn tmdbs_rows_mix_whats_here_with_what_isnt_in_its_order() {
    let (f, films) = server().await;
    let rows = f.rows(&Access::everything(), true).await;
    assert_eq!(
        kinds(&rows),
        [
            DiscoverKind::Trending,
            DiscoverKind::ComingSoon,
            DiscoverKind::HighlyRated,
            DiscoverKind::Popular,
            DiscoverKind::Genre,
            DiscoverKind::Studio,
        ]
    );
    assert_eq!(
        shown(&rows[0]),
        [
            films[0].to_string(),
            "tmdb:101".into(),
            films[1].to_string(),
            "tmdb:102".into(),
            films[2].to_string(),
            "tmdb:103".into(),
            "tmdb:104".into(),
            "tmdb:105".into(),
        ]
    );
    // Only what's still to come, the soonest first.
    assert_eq!(shown(&rows[1]), (301..=306).map(|n| format!("tmdb:{n}")).collect::<Vec<_>>());
    assert_eq!(rows[4].name.as_deref(), Some("Thriller"));
    assert_eq!(rows[5].name.as_deref(), Some("A24"));
    assert_eq!(rows[5].entries.len(), 10);
}

#[tokio::test]
async fn with_requests_off_only_whats_here_shows_and_the_libraries_lead() {
    let (f, _) = server().await;
    let rows = f.rows(&Access::everything(), false).await;
    // Trending cut to what's here holds three: too few for a row.
    assert_eq!(kinds(&rows), [DiscoverKind::HighlyRated, DiscoverKind::Genre, DiscoverKind::Studio]);
    assert!(rows.iter().flat_map(|r| &r.entries).all(|e| matches!(e, DiscoverEntry::Work(_))));
}

#[tokio::test]
async fn too_few_rows_after_access_and_watching_leave_discover_empty() {
    let (f, films) = server().await;
    let none = Access::new(Some(Vec::new()), Vec::new());
    assert!(f.rows(&none, false).await.is_empty(), "no library seen: nothing here");
    // Coming soon and Popular are full of titles that aren't here, but
    // Trending has five: two rows are too few.
    assert!(f.rows(&none, true).await.is_empty());

    // Five seen leave five highly rated: too few, and two rows are left.
    for film in &films[..5] {
        f.watched(*film, f.now_ms() - 90 * 24 * 60 * 60 * 1000).await;
    }
    assert!(f.rows(&Access::everything(), false).await.is_empty());
}

#[tokio::test]
async fn a_title_that_arrives_is_its_work_at_once() {
    let (f, _) = server().await;
    let arrived = f.film(101).await;
    let rows = f.rows(&Access::everything(), true).await;
    assert_eq!(shown(&rows[0])[1], arrived.to_string());
    // A profile that doesn't see it doesn't see it in the row either.
    let other = Access::new(Some(vec![OTHER]), Vec::new());
    let rows = f.rows(&other, true).await;
    assert!(rows.iter().flat_map(|r| &r.entries).all(|e| matches!(e, DiscoverEntry::NotHere(_))));
}

#[tokio::test]
async fn because_you_watched_follows_tmdbs_recommendations_then_more_like_this() {
    let (f, films) = server().await;
    f.watched(films[0], f.now_ms() - 1000).await;
    f.exec(
        "INSERT INTO work_related (work_id, list, position, provider, value) VALUES
             (?1, 'recommended', 0, 'tmdb', '401'), (?1, 'recommended', 1, 'tmdb', '5')",
        &[Id(&films[0])],
    )
    .await;
    f.catalog.keep_titles(&[title("movie", 401, "2020-01-01")]).await.unwrap();
    let rows = f.rows(&Access::everything(), true).await;
    let because = rows.iter().find(|r| r.kind == DiscoverKind::BecauseYouWatched).unwrap();
    assert_eq!(because.name.as_deref(), Some("Film 1"));
    assert_eq!(because.work, Some(films[0]));
    let titles = shown(because);
    assert_eq!(titles[..2], ["tmdb:401".to_owned(), films[4].to_string()]);
    assert!(!titles.contains(&films[0].to_string()), "never the work itself");
    assert_eq!(kinds(&rows)[1], DiscoverKind::BecauseYouWatched);
    // Requests off: only what's here, and still first.
    let rows = f.rows(&Access::everything(), false).await;
    assert_eq!(kinds(&rows)[0], DiscoverKind::BecauseYouWatched);
    assert!(!shown(&rows[0]).contains(&"tmdb:401".to_owned()));
}

#[tokio::test]
async fn coming_soon_has_the_next_episodes_of_shows_followed() {
    let (f, _) = server().await;
    let show = Uuid::from_u128(50_000);
    let episode = Uuid::from_u128(50_001);
    f.exec(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (?1, 'show', ?1, 'en', 'Show', 'Show', 'provider', 0)",
        &[Id(&show)],
    )
    .await;
    f.exec(
        "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, date, origin, seq)
         VALUES (?1, 'episode', ?2, ?2, 'en', 'Next', 'Next', '2026-12-01', 'provider', 0)",
        &[Id(&episode), Id(&show)],
    )
    .await;
    f.exec(
        "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable)
         VALUES (?1, ?2, ?2, 'show', 1, 1)",
        &[Id(&OTHER), Id(&show)],
    )
    .await;
    let rows = f.rows(&Access::everything(), true).await;
    let coming = rows.iter().find(|r| r.kind == DiscoverKind::ComingSoon).unwrap();
    assert!(!shown(coming).contains(&show.to_string()), "not followed");
    // In My List, it's followed.
    let listed = f.now_ms();
    f.exec(
        "INSERT INTO work_states (profile_id, work_id, listed, seq) VALUES (?1, ?2, ?3, 1)",
        &[Id(&ALEX), Id(&show), Int(listed)],
    )
    .await;
    let rows = f.rows(&Access::everything(), true).await;
    let coming = rows.iter().find(|r| r.kind == DiscoverKind::ComingSoon).unwrap();
    assert_eq!(shown(coming)[0], show.to_string(), "its episode is the soonest");
}

#[tokio::test]
async fn coming_soon_counts_today_in_the_servers_time_zone() {
    let (f, _) = server().await;
    let show = Uuid::from_u128(50_000);
    // It's 11:06 on 2026-11-18 in UTC, and already the 19th on Kiritimati.
    f.exec(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (?1, 'show', ?1, 'en', 'Show', 'Show', 'provider', 0)",
        &[Id(&show)],
    )
    .await;
    f.exec(
        "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, date, origin, seq)
         VALUES (?1, 'episode', ?2, ?2, 'en', 'Today', 'Today', '2026-11-18', 'provider', 0)",
        &[Id(&Uuid::from_u128(50_001)), Id(&show)],
    )
    .await;
    f.exec(
        "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable)
         VALUES (?1, ?2, ?2, 'show', 1, 1)",
        &[Id(&OTHER), Id(&show)],
    )
    .await;
    f.exec("INSERT INTO work_states (profile_id, work_id, listed, seq) VALUES (?1, ?2, 1, 1)", &[Id(&ALEX), Id(&show)])
        .await;
    let coming = |rows: Vec<DiscoverRow>| {
        rows.into_iter().find(|r| r.kind == DiscoverKind::ComingSoon).map(|r| shown(&r)).unwrap_or_default()
    };
    assert!(coming(f.rows(&Access::everything(), true).await).contains(&show.to_string()), "today, in UTC");
    f.context.set_zone(context::Zone::named("Pacific/Kiritimati").unwrap());
    let shown = coming(f.rows(&Access::everything(), true).await);
    assert!(!shown.contains(&show.to_string()), "yesterday on Kiritimati: {shown:?}");
}

#[tokio::test]
async fn the_lists_are_worked_out_daily_and_kept_while_tmdb_fails() {
    let (f, films) = server().await;
    let due = f.catalog.discover_due().await.unwrap();
    assert!(!due.work_out && !due.fetch);
    f.clock.advance(Duration::from_millis(u64::try_from(DISCOVER_EVERY_MS).unwrap()));
    let due = f.catalog.discover_due().await.unwrap();
    assert!(due.work_out && due.fetch);
    f.catalog.work_out_discover(Fetched::Failed, true).await.unwrap();
    let due = f.catalog.discover_due().await.unwrap();
    assert!(!due.work_out && !due.fetch, "asked again in an hour");
    let rows = f.rows(&Access::everything(), true).await;
    assert_eq!(shown(&rows[0])[0], films[0].to_string(), "yesterday's lists stay");
    f.clock.advance(Duration::from_secs(60 * 60));
    assert!(f.catalog.discover_due().await.unwrap().fetch);
    f.catalog.work_out_discover(Fetched::NoTmdb, false).await.unwrap();
    let rows = f.rows(&Access::everything(), true).await;
    assert!(!kinds(&rows).contains(&DiscoverKind::Trending), "with no TMDB connection, TMDB's lists go");
}

#[tokio::test]
async fn works_whose_library_went_leave_the_rows_at_once() {
    let (f, films) = server().await;
    assert!(!f.rows(&Access::everything(), true).await.is_empty());
    f.exec("DELETE FROM library_works", &[]).await;
    let rows = f.rows(&Access::everything(), true).await;
    let works: Vec<String> = films.iter().map(ToString::to_string).collect();
    assert!(rows.iter().flat_map(shown).all(|w| !works.contains(&w)), "{rows:?}");
}

#[tokio::test]
async fn a_fresh_server_is_due() {
    let f = fixture().await;
    let due = f.catalog.discover_due().await.unwrap();
    assert!(due.work_out && due.fetch);
    f.catalog.work_out_discover(Fetched::Failed, true).await.unwrap();
    assert!(f.rows(&Access::everything(), true).await.is_empty());
    let due = f.catalog.discover_due().await.unwrap();
    assert!(!due.work_out && !due.fetch, "TMDB is asked again in an hour");
    f.films(1..=6).await;
    f.clock.advance(Duration::from_secs(60 * 60));
    let due = f.catalog.discover_due().await.unwrap();
    assert!(due.work_out, "films arriving work the libraries' lists out again within the hour");
}

#[tokio::test]
async fn titles_discover_lists_are_kept_past_a_week() {
    let (f, _) = server().await;
    f.clock.advance(Duration::from_millis(u64::try_from(catalog::TITLES_KEPT_MS * 2).unwrap()));
    f.catalog.forget_stale_titles("movie", "1").await.unwrap();
    assert!(f.catalog.title_not_here("movie", "101").await.unwrap().is_some());
}

impl Fixture {
    /// The genres of the two genre lists worked out.
    async fn genres(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT name FROM discover_lists WHERE list IN ('genre_1', 'genre_2') ORDER BY list")
            .fetch_all(self.db.read())
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn the_second_genre_is_the_common_one_sharing_least_with_the_first() {
    let f = fixture().await;
    // Ten comedies, eight of them family films too; six horror films, and
    // four westerns, which share nothing but are too few for a row.
    for n in 1..=10 {
        let genres: &[&str] = if n <= 8 { &["Comedy", "Family"] } else { &["Comedy"] };
        f.film_of(n, genres, None).await;
    }
    for n in 11..=16 {
        f.film_of(n, &["Horror"], None).await;
    }
    for n in 17..=20 {
        f.film_of(n, &["Western"], None).await;
    }
    f.catalog.work_out_discover(Fetched::NoTmdb, true).await.unwrap();
    assert_eq!(f.genres().await, ["Comedy", "Horror"], "not Family, the next most common");

    // Seven dramas sharing nothing either: on a tie, the more common.
    for n in 21..=27 {
        f.film_of(n, &["Drama"], None).await;
    }
    f.catalog.work_out_discover(Fetched::NotAsked, true).await.unwrap();
    assert_eq!(f.genres().await, ["Comedy", "Drama"]);
}

#[tokio::test]
async fn with_no_other_genre_full_enough_the_second_is_the_next() {
    let f = fixture().await;
    for n in 1..=8 {
        f.film_of(n, &["Comedy", "Family"], None).await;
    }
    for n in 9..=11 {
        f.film_of(n, &["Western"], None).await;
    }
    f.catalog.work_out_discover(Fetched::NoTmdb, true).await.unwrap();
    // Westerns share nothing, but three can't fill a row.
    assert_eq!(f.genres().await, ["Comedy", "Family"]);
}

#[tokio::test]
async fn a_genre_row_leads_with_the_best_rated_with_enough_votes_and_the_unrated_last() {
    let f = fixture().await;
    // Newest first would be 8, 7, … 1.
    let ratings = [
        Some((6.0, 900)),
        None,
        Some((9.0, 50)),
        Some((7.5, 10)),
        Some((7.5, 300)),
        None,
        Some((8.0, 2)),
        None,
        Some((5.0, 100)),
    ];
    let mut films = Vec::new();
    for (n, rating) in (1..).zip(ratings) {
        films.push(f.film_of(n, &["Comedy"], rating).await);
    }
    f.catalog.work_out_discover(Fetched::NoTmdb, true).await.unwrap();
    let list: Vec<Uuid> =
        sqlx::query_scalar("SELECT work_id FROM discover_entries WHERE list = 'genre_1' ORDER BY position")
            .fetch_all(f.db.read())
            .await
            .unwrap();
    // Those with Top Rated's 100 votes first: 7.5 by 300, 6.0 by 900, and
    // 5.0 by exactly 100. Then those with fewer: 9.0 by 50, 8.0 by 2, 7.5
    // by 10; and last the unrated, newest first.
    let expected: Vec<Uuid> = [5, 1, 9, 3, 7, 4, 8, 6, 2].into_iter().map(|n| films[n - 1]).collect();
    assert_eq!(list, expected);
}

#[tokio::test]
async fn a_title_leading_a_row_above_moves_to_the_end_of_the_rows_below() {
    let (f, films) = server().await;
    // Highly rated, Thriller and A24 hold the same ten films.
    let rows = f.rows(&Access::everything(), false).await;
    assert_eq!(kinds(&rows), [DiscoverKind::HighlyRated, DiscoverKind::Genre, DiscoverKind::Studio]);
    let led: Vec<String> = shown(&rows[0])[..6].to_vec();
    let thriller = shown(&rows[1]);
    assert_eq!(thriller.len(), 10, "every title stays");
    assert!(thriller[..4].iter().all(|t| !led.contains(t)), "the four not led with above lead: {thriller:?}");
    let mut moved = thriller[4..].to_vec();
    moved.sort();
    let mut led = led;
    led.sort();
    assert_eq!(moved, led, "those led with above follow");
    let mut all: Vec<String> = films.iter().map(ToString::to_string).collect();
    all.sort();
    let mut a24 = shown(&rows[2]);
    assert_eq!(a24.len(), 10);
    a24.sort();
    assert_eq!(a24, all);
}

#[tokio::test]
async fn titles_that_arent_here_move_back_too() {
    let f = fixture().await;
    f.films(1..=6).await;
    let trending = titles("movie", 101..=106, "2026-01-01");
    let mut popular = titles("movie", [101, 102], "2026-01-01");
    popular.extend(titles("movie", 201..=206, "2024-01-01"));
    let lists = DiscoverLists { trending, popular, upcoming: Vec::new() };
    f.catalog.work_out_discover(Fetched::Lists(lists), true).await.unwrap();
    let rows = f.rows(&Access::everything(), true).await;
    let popular = rows.iter().find(|r| r.kind == DiscoverKind::Popular).unwrap();
    let expected: Vec<String> = (201..=206).chain([101, 102]).map(|n| format!("tmdb:{n}")).collect();
    assert_eq!(shown(popular), expected);
}

#[tokio::test]
async fn coming_soon_stays_soonest_first_though_trending_led_with_its_films() {
    let f = fixture().await;
    f.films(1..=6).await;
    let upcoming: Vec<NewTitle> = (1..=6).map(|d| title("movie", 300 + d, &format!("2026-12-{:02}", 19 + d))).collect();
    let lists = DiscoverLists {
        // Two of its films lead Trending, with four here.
        trending: titles("movie", [303, 304, 1, 2, 3, 4], "2026-01-01"),
        popular: titles("movie", 201..=206, "2024-01-01"),
        upcoming,
    };
    f.catalog.work_out_discover(Fetched::Lists(lists), true).await.unwrap();
    let rows = f.rows(&Access::everything(), true).await;
    assert_eq!(kinds(&rows)[..2], [DiscoverKind::Trending, DiscoverKind::ComingSoon]);
    assert_eq!(shown(&rows[1]), (301..=306).map(|n| format!("tmdb:{n}")).collect::<Vec<_>>());
}

#[tokio::test]
async fn genres_shared_are_counted_whatever_their_case() {
    let f = fixture().await;
    // Sixteen comedies, eight of them family films spelled "family"; four
    // more family films, spelled "Family", on either side of those, so
    // the count of all family films comes back spelled "Family"; and six
    // horror films, sharing nothing.
    for n in [1, 2, 21, 22] {
        f.film_of(n, &["Family"], None).await;
    }
    for n in 5..=12 {
        f.film_of(n, &["Comedy", "family"], None).await;
    }
    for n in 13..=20 {
        f.film_of(n, &["Comedy"], None).await;
    }
    for n in 30..=35 {
        f.film_of(n, &["Horror"], None).await;
    }
    f.catalog.work_out_discover(Fetched::NoTmdb, true).await.unwrap();
    assert_eq!(f.genres().await, ["Comedy", "Horror"]);
}

#[tokio::test]
async fn the_second_genre_shares_the_least_as_a_share_of_its_own_titles() {
    let f = fixture().await;
    // Thirty comedies. Ten of the twenty-five dramas are comedies too (40%),
    // and nine of the ten family films (90%): Family shares fewer titles,
    // but nearly all of its own.
    for n in 1..=10 {
        f.film_of(n, &["Comedy", "Drama"], None).await;
    }
    for n in 11..=19 {
        f.film_of(n, &["Comedy", "Family"], None).await;
    }
    for n in 20..=30 {
        f.film_of(n, &["Comedy"], None).await;
    }
    for n in 31..=45 {
        f.film_of(n, &["Drama"], None).await;
    }
    f.film_of(46, &["Family"], None).await;
    f.catalog.work_out_discover(Fetched::NoTmdb, true).await.unwrap();
    assert_eq!(f.genres().await, ["Comedy", "Drama"]);
}

#[tokio::test]
async fn on_equal_shares_the_more_common_genre_is_second() {
    let f = fixture().await;
    // Twenty-six comedies; two of ten dramas and four of twenty family
    // films are comedies: a fifth of each.
    for n in 1..=2 {
        f.film_of(n, &["Comedy", "Drama"], None).await;
    }
    for n in 3..=6 {
        f.film_of(n, &["Comedy", "Family"], None).await;
    }
    for n in 7..=26 {
        f.film_of(n, &["Comedy"], None).await;
    }
    for n in 27..=34 {
        f.film_of(n, &["Drama"], None).await;
    }
    for n in 35..=50 {
        f.film_of(n, &["Family"], None).await;
    }
    f.catalog.work_out_discover(Fetched::NoTmdb, true).await.unwrap();
    assert_eq!(f.genres().await, ["Comedy", "Family"]);
}
