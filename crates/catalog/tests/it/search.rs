//! Searching the catalog's works (catalog.md#search).

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use catalog::{Access, Catalog, LibraryOrder, LibraryPlace, Search, WorksFilter};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

const LIBRARY: Uuid = Uuid::from_u128(1000);
const PROFILE: Uuid = Uuid::from_u128(2000);

struct Fixture {
    _dir: tempfile::TempDir,
    db: db::Db,
    clock: Arc<ManualClock>,
    catalog: Catalog,
    cpu: jobs::CpuPool,
    search: Search,
    next: u128,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let catalog = Catalog::new(context, db.clone());
    let mut tx = db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'Movies', 'movies', 1, 'en', 'US', 0, 0)",
    )
    .bind(LIBRARY)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let cpu = jobs::CpuPool::new(1);
    Fixture {
        _dir: dir,
        db,
        clock,
        catalog: catalog.clone(),
        cpu: cpu.clone(),
        search: Search::new(catalog, cpu),
        next: 1,
    }
}

impl Fixture {
    /// A movie in the library, with a copy that plays unless `available`
    /// says otherwise.
    async fn movie(&mut self, title: &str, original: Option<&str>, year: i64) -> Uuid {
        let id = self.work(title, original, year).await;
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable)
             VALUES (?1, ?2, ?2, 'movie', 1, 1)",
        )
        .bind(LIBRARY)
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("UPDATE catalog_seq SET value = value + 1").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        id
    }

    /// A work in no library.
    async fn work(&mut self, title: &str, original: Option<&str>, year: i64) -> Uuid {
        let id = Uuid::from_u128(self.next);
        self.next += 1;
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, original_title, year, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', ?2, ?3, ?4, ?5, 'provider', 0)",
        )
        .bind(id)
        .bind(title)
        .bind(catalog::sort_title(title))
        .bind(original)
        .bind(year)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    async fn sql(&self, sql: &'static str, id: Uuid) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(sql).bind(id).execute(&mut *tx).await.unwrap();
        sqlx::query("UPDATE catalog_seq SET value = value + 1").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn titles(&self, query: &str) -> Vec<String> {
        self.search
            .works(query, PROFILE, &catalog::Access::everything(), 40)
            .await
            .unwrap()
            .into_iter()
            .map(|f| f.title)
            .collect()
    }
}

#[tokio::test]
async fn words_are_found_in_any_order_from_the_start_of_a_word() {
    let mut f = fixture().await;
    f.movie("The Matrix", None, 1999).await;
    f.movie("Amélie", Some("Le Fabuleux Destin d'Amélie Poulain"), 2001).await;
    f.movie("Captain's Log", None, 2010).await;
    f.movie("Heat", None, 1995).await;

    assert_eq!(f.titles("matrix").await, ["The Matrix"]);
    assert_eq!(f.titles("MAT").await, ["The Matrix"]);
    assert_eq!(f.titles("trix").await, Vec::<String>::new(), "only from the start of a word");
    assert_eq!(f.titles("amelie").await, ["Amélie"], "without accents");
    assert_eq!(f.titles("destin fabuleux").await, ["Amélie"], "by its original title, in any order");
    assert_eq!(f.titles("captains log").await, ["Captain's Log"], "an apostrophe left out");
    assert_eq!(f.titles("captain's").await, ["Captain's Log"]);
    // Other scripts as they're written.
    f.movie("Мой друг Иван Лапшин", None, 1984).await;
    f.movie("기생충", None, 2019).await;
    assert_eq!(f.titles("мой").await, ["Мой друг Иван Лапшин"]);
    assert_eq!(f.titles("기생충").await, ["기생충"]);
    assert_eq!(f.titles("  ?! ").await, Vec::<String>::new());
}

#[tokio::test]
async fn the_whole_name_comes_first_then_its_start_then_a_word_onwards() {
    let mut f = fixture().await;
    f.movie("Office Space", None, 1999).await;
    f.movie("The Back Office", None, 2003).await;
    f.movie("The Office", None, 2001).await;
    f.movie("An Office Romance", None, 1977).await;
    // The sort title, "office", is the whole query.
    // Among equals, by title.
    assert_eq!(f.titles("office").await, ["The Office", "An Office Romance", "Office Space", "The Back Office"]);
}

#[tokio::test]
async fn among_equals_what_was_watched_then_what_plays_comes_first() {
    let mut f = fixture().await;
    let gone = f.movie("Alien", None, 1979).await;
    let watched = f.movie("Alien", None, 1980).await;
    f.movie("Alien", None, 1981).await;
    f.sql("UPDATE library_works SET reachable = 0 WHERE work_id = ?1", gone).await;
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("INSERT INTO work_states (profile_id, work_id, watched, times_watched, seq) VALUES (?1, ?2, 1, 1, 1)")
        .bind(PROFILE)
        .bind(watched)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let found = f.search.works("alien", PROFILE, &catalog::Access::everything(), 40).await.unwrap();
    let years: Vec<_> = found.iter().map(|w| w.year).collect();
    assert_eq!(years, [Some(1980), Some(1981), Some(1979)]);
    assert!(found[0].watched && found[0].available);
    assert!(!found[2].available);
    // Another profile hasn't watched it.
    let other = f.search.works("alien", Uuid::from_u128(1), &catalog::Access::everything(), 40).await.unwrap();
    assert_eq!(other.iter().map(|w| w.year).collect::<Vec<_>>(), [Some(1980), Some(1981), Some(1979)]);
    assert!(other.iter().all(|w| !w.watched));
}

#[tokio::test]
async fn a_year_at_the_end_keeps_that_year_or_one_either_side() {
    let mut f = fixture().await;
    f.movie("Alien", None, 1979).await;
    f.movie("Alien", None, 2003).await;
    f.movie("Blade Runner", None, 1982).await;
    f.movie("Blade Runner 2049", None, 2017).await;
    let years = |found: Vec<catalog::Found>| found.into_iter().map(|w| (w.title, w.year)).collect::<Vec<_>>();
    assert_eq!(
        years(f.search.works("alien 1980", PROFILE, &catalog::Access::everything(), 40).await.unwrap()),
        [("Alien".into(), Some(1979))]
    );
    // No Blade Runner is of 2049: it's a word of the title.
    assert_eq!(
        years(f.search.works("blade runner 2049", PROFILE, &catalog::Access::everything(), 40).await.unwrap()),
        [("Blade Runner 2049".into(), Some(2017))]
    );
    // A year alone is a word.
    assert_eq!(f.titles("2049").await, ["Blade Runner 2049"]);
}

#[tokio::test]
async fn a_year_keeps_only_what_has_the_words_not_names_merely_alike() {
    let mut f = fixture().await;
    f.movie("Wonder Woman 1984", None, 2020).await;
    f.movie("Wonder Women", None, 1984).await;
    f.search.build().await.unwrap();
    assert_eq!(f.titles("wonder woman 1984").await, ["Wonder Woman 1984"]);
    assert_eq!(f.titles("wondre womna").await, ["Wonder Woman 1984"], "through slips");
    // A name alike enough is looked for without the year.
    f.movie("Blade Runner", None, 1982).await;
    f.search.build().await.unwrap();
    assert_eq!(f.titles("bladrunnr").await, ["Blade Runner"]);
    assert_eq!(f.titles("bladrunnr 1982").await, ["Blade Runner"]);
    // Alike, of the year first; then the year a word of the name.
    f.movie("Blade Runner 2049", None, 2017).await;
    f.movie("Blade Runner", None, 2030).await;
    f.search.build().await.unwrap();
    let years = |found: Vec<catalog::Found>| found.into_iter().map(|w| (w.title, w.year)).collect::<Vec<_>>();
    assert_eq!(
        years(f.search.works("bladrunnr 1982", PROFILE, &catalog::Access::everything(), 40).await.unwrap()),
        [("Blade Runner".into(), Some(1982))]
    );
    assert_eq!(
        years(f.search.works("bladrunnr 2049", PROFILE, &catalog::Access::everything(), 40).await.unwrap()),
        [("Blade Runner 2049".into(), Some(2017))]
    );
    // Typed in fullwidth, as input methods do, for names in either form.
    assert_eq!(f.titles("ｂｌａｄｅ　ｒｕｎｎｅｒ　１９８２").await, ["Blade Runner"]);
    f.movie("ＮＡＲＵＴＯ", None, 2004).await;
    f.movie("ゴジラ２", None, 1955).await;
    assert_eq!(f.titles("ＮＡＲＵＴＯ").await, ["ＮＡＲＵＴＯ"]);
    assert_eq!(f.titles("ゴジラ２").await, ["ゴジラ２"]);
}

#[tokio::test]
async fn names_that_begin_with_the_query_are_never_left_out_for_shorter_ones() {
    let mut f = fixture().await;
    let mut tx = f.db.write().await.unwrap();
    for n in 0..1100u128 {
        let id = Uuid::from_u128(1_000_000 + n);
        let title = format!("My Lover {n}");
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', ?2, ?3, 'provider', 0)",
        )
        .bind(id)
        .bind(&title)
        .bind(catalog::sort_title(&title))
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable)
             VALUES (?1, ?2, ?2, 'movie', 1, 1)",
        )
        .bind(LIBRARY)
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    f.movie("Lover Come Back to the Long Titled Film", None, 1961).await;
    let found = f.titles("lover").await;
    assert_eq!(found.first().map(String::as_str), Some("Lover Come Back to the Long Titled Film"));
    assert_eq!(found.len(), 40);
}

#[tokio::test]
async fn only_works_in_a_library_are_found_and_names_follow_changes() {
    let mut f = fixture().await;
    f.work("Heat", None, 1995).await;
    assert!(f.titles("heat").await.is_empty(), "a work in no library isn't found");

    let id = f.movie("Matrix", None, 1999).await;
    f.sql("UPDATE works SET title = 'The Matrix Reloaded', sort_title = 'matrix reloaded' WHERE id = ?1", id).await;
    assert_eq!(f.titles("reloaded").await, ["The Matrix Reloaded"]);
    f.sql("INSERT INTO work_aliases (work_id, title, language, source) VALUES (?1, 'Matrix 2', 'en', 'provider')", id)
        .await;
    assert_eq!(f.titles("matrix 2").await, ["The Matrix Reloaded"], "by an alias");
    f.sql("DELETE FROM work_aliases WHERE work_id = ?1", id).await;
    assert!(f.titles("matrix 2").await.is_empty());
    f.sql("DELETE FROM library_works WHERE work_id = ?1", id).await;
    f.sql("DELETE FROM works WHERE id = ?1", id).await;
    assert!(f.titles("matrix").await.is_empty());
    // The indexes still agree with the names.
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("INSERT INTO search_words (search_words) VALUES ('integrity-check')").execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO search_chars (search_chars) VALUES ('integrity-check')").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn chinese_and_japanese_are_matched_by_characters() {
    let mut f = fixture().await;
    f.movie("Spirited Away", Some("千と千尋の神隠し"), 2001).await;
    f.movie("Hero", Some("英雄"), 2002).await;
    assert_eq!(f.titles("千尋の").await, ["Spirited Away"], "three characters or more, by trigram");
    assert_eq!(f.titles("神隠し").await, ["Spirited Away"]);
    assert_eq!(f.titles("英雄").await, ["Hero"], "fewer, by scanning the names");
    assert_eq!(f.titles("雄").await, ["Hero"]);
    // Each word in the same name, as for any other.
    assert!(f.titles("千尋 spirited").await.is_empty());
    f.movie("Godzilla ゴジラ", None, 1954).await;
    assert_eq!(f.titles("ゴジラ godz").await, ["Godzilla ゴジラ"], "with words");
    assert_eq!(f.titles("ジラ godz").await, ["Godzilla ゴジラ"]);
    // Its Latin words have slips.
    f.search.build().await.unwrap();
    assert_eq!(f.titles("godzila").await, ["Godzilla ゴジラ"]);
}

#[tokio::test]
async fn slips_are_found_once_the_index_is_built_and_come_after_what_is_typed() {
    let mut f = fixture().await;
    f.movie("The Matrix", None, 1999).await;
    f.movie("John Wick", None, 2014).await;
    f.movie("Spider-Man", None, 2002).await;
    f.movie("Matrimony", None, 2001).await;
    assert!(!f.search.ready(), "built only when asked");
    assert!(f.search.build().await.unwrap());
    assert!(f.search.ready());
    assert!(!f.search.build().await.unwrap(), "nothing changed since");
    assert_eq!(f.titles("matirx").await, ["The Matrix"]);
    assert_eq!(f.titles("jhon wick").await, ["John Wick"]);
    assert_eq!(f.titles("spiderman").await, ["Spider-Man"]);
    assert_eq!(f.titles("sppjder man").await, ["Spider-Man"], "a name alike enough");
    // Typed as it is, "matri" finds both; nothing slips.
    assert_eq!(f.titles("matri").await, ["Matrimony", "The Matrix"]);

    // A new name is in the index once it's built again.
    f.movie("Heat", None, 1995).await;
    assert!(f.titles("haet").await.is_empty());
    assert!(f.search.build().await.unwrap());
    assert_eq!(f.titles("haet").await, ["Heat"]);
}

/// Holds the pool's only thread, as a scan's pictures can hold all of them,
/// or its only turn for work done `soon`, until the sender this gives is
/// dropped.
async fn hold(cpu: &jobs::CpuPool, soon: bool) -> std::sync::mpsc::Sender<()> {
    let cpu = cpu.clone();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let (begins, begun) = tokio::sync::oneshot::channel();
    let work = move || {
        let _ = begins.send(());
        let _ = held.recv();
    };
    tokio::spawn(async move { if soon { cpu.run_soon(work).await } else { cpu.run(work).await } });
    begun.await.unwrap();
    release
}

#[tokio::test]
async fn a_search_and_a_librarys_order_dont_wait_behind_the_processor_pool() {
    let mut f = fixture().await;
    f.movie("Spider-Man", None, 2002).await;
    assert!(f.search.build().await.unwrap());
    let _busy = hold(&f.cpu, false).await;
    let pages = async {
        assert_eq!(f.titles("spidre man").await, ["Spider-Man"], "through a slip");
        assert_eq!(f.titles("sppjder man").await, ["Spider-Man"], "a name alike enough");
        let limited = Access::new(Some(vec![LIBRARY]), vec![]);
        assert_eq!(f.search.works("spidre", PROFILE, &limited, 40).await.unwrap().len(), 1, "what it sees worked out");
        let (everything, filter) = (Access::everything(), WorksFilter::default());
        let order = LibraryOrder::named("title", false, PROFILE).unwrap();
        let page = (LibraryPlace::Start, 10);
        let window = f.catalog.library_window(&f.cpu, &everything, LIBRARY, &filter, order, page).await.unwrap();
        assert_eq!(window.total, 1);
        let letters = f.catalog.library_letters(&f.cpu, &everything, LIBRARY, &filter, order).await.unwrap();
        assert!(letters.contains(&("S".to_owned(), 1)));
    };
    tokio::time::timeout(Duration::from_secs(20), pages).await.expect("they waited behind the pool");
}

/// Started during a scan, the server still finds slips; and the build, long
/// work, takes no turn from what someone waits for.
#[tokio::test]
async fn the_index_of_slips_is_built_while_the_processor_pool_is_busy() {
    let mut f = fixture().await;
    f.movie("The Matrix", None, 1999).await;
    let _pictures = hold(&f.cpu, false).await;
    let searching = hold(&f.cpu, true).await;
    let built = tokio::time::timeout(Duration::from_secs(20), f.search.build()).await;
    assert!(built.expect("it waited behind the pool, or for a search's turn").unwrap());
    drop(searching);
    assert_eq!(f.titles("matirx").await, ["The Matrix"]);
}

#[tokio::test]
async fn a_name_gone_finds_nothing_though_the_index_still_has_it() {
    let mut f = fixture().await;
    let id = f.movie("The Matrix Reloaded", None, 2003).await;
    f.sql("INSERT INTO work_aliases (work_id, title, language, source) VALUES (?1, 'Matrix 2', 'en', 'provider')", id)
        .await;
    assert!(f.search.build().await.unwrap());
    f.sql("DELETE FROM work_aliases WHERE work_id = ?1", id).await;
    // The index, built with the alias, isn't due again: the clock hasn't
    // moved.
    assert!(f.titles("matrix 2").await.is_empty());
    assert!(f.titles("matrx2").await.is_empty(), "not as a name alike either");
    f.clock.advance(catalog::BUILD_EVERY);
    assert!(f.search.build().await.unwrap());
    assert!(f.titles("matrix 2").await.is_empty());
}

#[tokio::test]
async fn the_index_is_built_in_the_background_at_most_every_30_seconds() {
    let mut f = fixture().await;
    f.movie("The Matrix", None, 1999).await;
    f.search.refresh();
    wait_until(|| f.search.ready()).await;
    assert_eq!(f.titles("matirx").await, ["The Matrix"]);

    f.movie("Heat", None, 1995).await;
    // A search asks for it again; too soon.
    assert!(f.titles("haet").await.is_empty());
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(f.titles("haet").await.is_empty());
    f.clock.advance(catalog::BUILD_EVERY);
    f.search.refresh();
    let search = f.search.clone();
    let mut found = Vec::new();
    for _ in 0..200 {
        found = search.works("haet", PROFILE, &catalog::Access::everything(), 40).await.unwrap();
        if !found.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(found.into_iter().map(|w| w.title).collect::<Vec<_>>(), ["Heat"]);
}

async fn wait_until(done: impl Fn() -> bool) {
    for _ in 0..200 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it didn't happen");
}

#[tokio::test]
async fn results_stop_at_the_limit() {
    let mut f = fixture().await;
    for n in 0..5 {
        f.movie(&format!("Saw {n}"), None, 2004 + n).await;
    }
    assert_eq!(f.search.works("saw", PROFILE, &catalog::Access::everything(), 3).await.unwrap().len(), 3);
}

#[tokio::test]
async fn a_profiles_slips_follow_ages_the_servers_country_changes() {
    let mut f = fixture().await;
    f.catalog.set_defaults(None, Some("GB")).await.unwrap();
    let matrix = f.movie("The Matrix", None, 1999).await;
    // Rated without a country: the server's, so 8 in GB, 10 in the US.
    f.sql("UPDATE works SET content_rating = 'PG', min_age = 8 WHERE id = ?1", matrix).await;
    let nine = catalog::Access::new(None, vec![catalog::Rule { age: Some(9), ..catalog::Rule::default() }]);
    let found = |f: &Fixture| {
        let (search, nine) = (f.search.clone(), nine.clone());
        async move { search.works("matirx", PROFILE, &nine, 40).await.unwrap().len() }
    };
    f.search.build().await.unwrap();
    assert_eq!(found(&f).await, 1);
    f.catalog.set_defaults(None, Some("US")).await.unwrap();
    assert!(f.search.build().await.unwrap(), "the ages changed: built again");
    assert_eq!(found(&f).await, 0);
}

#[tokio::test]
async fn letters_also_written_with_plain_ones_are_found_either_way() {
    let mut f = fixture().await;
    f.movie("Un cœur en hiver", None, 1992).await;
    f.movie("Læra", Some("ŒUVRE"), 2001).await;
    f.movie("Die Straße", None, 2003).await;
    f.movie("Łódź Kaliska", None, 2004).await;
    f.movie("Kød", None, 2005).await;
    f.movie("Đorđe", None, 2006).await;
    f.movie("Kadın", None, 2007).await;
    // And a title with the plain letters, by the others.
    f.movie("Coeur fidèle", None, 1923).await;
    let either = [
        ("coeur en", "Un cœur en hiver"),
        ("cœur en", "Un cœur en hiver"),
        ("CŒUR FIDELE", "Coeur fidèle"),
        ("laera", "Læra"),
        ("oeuvre", "Læra"),
        ("strasse", "Die Straße"),
        ("STRAẞE", "Die Straße"),
        ("lodz", "Łódź Kaliska"),
        ("łódź", "Łódź Kaliska"),
        ("kod", "Kød"),
        ("dorde", "Đorđe"),
        ("đorđe", "Đorđe"),
        ("kadin", "Kadın"),
        ("kadın", "Kadın"),
    ];
    for (query, title) in either {
        assert_eq!(f.titles(query).await, [title], "{query}, as typed");
    }
    f.search.build().await.unwrap();
    assert_eq!(f.titles("strase").await, ["Die Straße"], "and through a slip");
}

/// The letters `search_names.words` spells with plain ones, in the
/// migration, are those a query's are.
#[tokio::test]
async fn the_index_and_a_query_spell_every_letter_the_same_way() {
    let f = fixture().await;
    let mut tx = f.db.write().await.unwrap();
    let letters: Vec<char> =
        ('\u{c0}'..='\u{24f}').chain('\u{1e00}'..='\u{1eff}').filter(|c| c.is_alphabetic()).collect();
    for (n, c) in letters.iter().enumerate() {
        sqlx::query("INSERT INTO search_names (kind, id, name) VALUES ('test', ?1, ?2)")
            .bind(Uuid::from_u128(n as u128))
            .bind(format!("x{c}x"))
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let mut apart = Vec::new();
    for (n, c) in letters.iter().enumerate() {
        let word = catalog::fold(&format!("x{c}x")).join(" ");
        let found: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM search_words f JOIN search_names sn ON sn.rowid = f.rowid
                            WHERE search_words MATCH ?1 AND sn.id = ?2)",
        )
        .bind(format!("\"{word}\""))
        .bind(Uuid::from_u128(n as u128))
        .fetch_one(f.db.read())
        .await
        .unwrap();
        if !found {
            apart.push(*c);
        }
    }
    // FTS5 keeps the accents of this one, which no language writes.
    assert_eq!(apart, ['Ǡ', 'ǡ']);
}
