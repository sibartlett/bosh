//! Titles that aren't here (automation.md#titles-that-arent-here): TMDB's
//! references kept a week, matched to works by TMDB's id first, in My
//! List until their work arrives, and made into works for requests.

#![allow(clippy::unwrap_used)]

use std::{sync::Arc, time::Duration};

use catalog::{Catalog, NewTitle, Related, TITLES_KEPT_MS, WithoutRelated};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

const LIBRARY: Uuid = Uuid::from_u128(1000);
const ACCOUNT: Uuid = Uuid::from_u128(2000);
const ALEX: Uuid = Uuid::from_u128(0xa1);
const SAM: Uuid = Uuid::from_u128(0xa2);
const PERSON: Uuid = Uuid::from_u128(3000);

struct Fixture {
    _dir: tempfile::TempDir,
    db: db::Db,
    catalog: Catalog,
    clock: Arc<ManualClock>,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let catalog = Catalog::new(Context::new(clock.clone(), Arc::new(SeededRandom::new(7))), db.clone());
    let mut tx = db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'Movies', 'movies', 1, 'en', 'US', 0, 0)",
    )
    .bind(LIBRARY)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, 'household', 0)")
        .bind(ACCOUNT)
        .execute(&mut *tx)
        .await
        .unwrap();
    for (n, profile) in [ALEX, SAM].into_iter().enumerate() {
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'P', 3, ?3, 0)")
            .bind(profile)
            .bind(ACCOUNT)
            .bind(i64::from(n == 0))
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO people (id, name, sort_name, language, seq) VALUES (?1, 'Ann Lee', 'lee, ann', 'en', 0)")
        .bind(PERSON)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO person_ids (provider, value, person_id) VALUES ('tmdb', '77', ?1)")
        .bind(PERSON)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    Fixture { _dir: dir, db, catalog, clock }
}

fn title(kind: &str, tmdb: &str, name: &str, year: i32) -> NewTitle {
    NewTitle {
        kind: kind.into(),
        tmdb: tmdb.into(),
        title: name.into(),
        date: Some(format!("{year}-05-01")),
        year: Some(year),
        overview: None,
        poster_url: Some(format!("https://image.tmdb.org/t/p/w780/{tmdb}.jpg")),
        seasons: None,
    }
}

impl Fixture {
    /// A film here, with TMDB's id `tmdb`.
    async fn film(&self, id: u128, name: &str, tmdb: &str) -> Uuid {
        let id = Uuid::from_u128(id);
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', ?2, ?2, 2000, 'provider', 0)",
        )
        .bind(id)
        .bind(name)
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
        sqlx::query("INSERT INTO work_ids (provider, kind, value, work_id) VALUES ('tmdb', 'movie', ?1, ?2)")
            .bind(tmdb)
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        id
    }

    fn later(&self, ms: i64) {
        self.clock.advance(Duration::from_millis(u64::try_from(ms).unwrap()));
    }

    async fn listed(&self, profile: Uuid, work: Uuid) -> Option<i64> {
        sqlx::query_scalar("SELECT listed FROM work_states WHERE profile_id = ?1 AND work_id = ?2")
            .bind(profile)
            .bind(work)
            .fetch_optional(self.db.read())
            .await
            .unwrap()
            .flatten()
    }
}

fn names(titles: &[catalog::TitleNotHere]) -> Vec<&str> {
    titles.iter().map(|t| t.title.as_str()).collect()
}

#[tokio::test]
async fn references_are_kept_in_order_and_those_here_are_the_works() {
    let f = fixture().await;
    f.film(1, "Heat", "949").await;
    let kept = [
        title("movie", "949", "Heat", 1995),
        title("movie", "10", "Ronin", 1998),
        title("show", "10", "A Show", 2001),
        NewTitle { kind: "person".into(), ..title("person", "5", "Not a title", 1) },
    ];
    f.catalog.keep_titles(&kept).await.unwrap();

    let found = f.catalog.titles_not_here(&[("show", "10"), ("movie", "949"), ("movie", "10"), ("show", "10")]).await;
    assert_eq!(names(&found.unwrap()), ["A Show", "Ronin"], "a film here isn't one, and each comes once");
    assert!(f.catalog.title_not_here("movie", "949").await.unwrap().is_none());
    assert!(f.catalog.title_not_here("person", "5").await.unwrap().is_none(), "only films and shows are kept");
    assert!(f.catalog.work_by_tmdb("movie", "949").await.unwrap().is_some());
    assert!(f.catalog.work_by_tmdb("movie", "10").await.unwrap().is_none());

    // A show is due until its seasons are known; then a week on.
    let due = |kind, tmdb| {
        let f = &f;
        async move { f.catalog.title_not_here(kind, tmdb).await.unwrap().map(|t| f.catalog.title_due(&t)) }
    };
    assert_eq!(due("movie", "10").await, Some(false));
    assert_eq!(due("show", "10").await, Some(true));
    assert_eq!(due("movie", "11").await, None);
    f.catalog
        .keep_titles(&[NewTitle { seasons: Some(vec![1, 2]), ..title("show", "10", "A Show", 2001) }])
        .await
        .unwrap();
    assert_eq!(due("show", "10").await, Some(false));
    f.later(TITLES_KEPT_MS + 1);
    assert_eq!(due("movie", "10").await, Some(true));
}

#[tokio::test]
async fn a_poster_is_kept_while_its_address_stays_and_an_overview_while_none_comes() {
    let f = fixture().await;
    let ronin = NewTitle { overview: Some("Mercenaries.".into()), ..title("movie", "10", "Ronin", 1998) };
    f.catalog.keep_titles(std::slice::from_ref(&ronin)).await.unwrap();
    let url = ronin.poster_url.clone().unwrap();
    let elsewhere = f.catalog.keep_title_poster("movie", "10", "https://elsewhere/x.jpg", "zz").await.unwrap();
    assert_eq!(elsewhere, (false, vec!["zz".to_owned()]), "not its poster now: dropped");
    assert_eq!(f.catalog.title_poster("movie", "10").await.unwrap(), Some((url.clone(), None)));
    assert_eq!(f.catalog.keep_title_poster("movie", "10", &url, "aa").await.unwrap(), (true, Vec::new()));

    // Listed again, as search lists it: no overview.
    f.catalog.keep_titles(&[title("movie", "10", "Ronin", 1998)]).await.unwrap();
    let kept = f.catalog.title_not_here("movie", "10").await.unwrap().unwrap();
    assert_eq!((kept.poster.as_deref(), kept.overview.as_deref()), (Some("aa"), Some("Mercenaries.")));

    // A new address: no poster until it's fetched, when the old one goes.
    let new = "https://image.tmdb.org/t/p/w780/new.jpg";
    let moved = NewTitle { poster_url: Some(new.into()), ..ronin };
    f.catalog.keep_titles(&[moved]).await.unwrap();
    assert_eq!(f.catalog.title_not_here("movie", "10").await.unwrap().unwrap().poster, None);
    assert_eq!(f.catalog.keep_title_poster("movie", "10", new, "bb").await.unwrap(), (true, vec!["aa".to_owned()]));
}

#[tokio::test]
async fn lists_in_another_language_leave_a_reference_as_kept() {
    let f = fixture().await;
    let heat = f.film(1, "Heat", "949").await;
    let french = NewTitle { overview: None, ..title("movie", "10", "Le Samouraï", 1967) };
    f.catalog.keep_titles(&[french]).await.unwrap();
    f.later(1000);
    let english = Related {
        recommended: vec!["10".into()],
        similar: Vec::new(),
        titles: vec![NewTitle { overview: Some("A hitman.".into()), ..title("movie", "10", "The Samurai", 1967) }],
    };
    let asked = WithoutRelated { id: heat, kind: "movie".into(), value: "949".into() };
    f.catalog.write_related_asked("tmdb", &[(asked, english)]).await.unwrap();
    let kept = f.catalog.title_not_here("movie", "10").await.unwrap().unwrap();
    assert_eq!((kept.title.as_str(), kept.overview.as_deref()), ("Le Samouraï", Some("A hitman.")));
    assert_eq!(kept.fetched, 1_795_000_000_000, "due in the server's language as it was");
}

#[tokio::test]
async fn my_list_holds_a_reference_until_its_work_arrives() {
    let f = fixture().await;
    f.catalog.keep_titles(&[title("movie", "10", "Ronin", 1998), title("movie", "11", "Tron", 1982)]).await.unwrap();
    assert!(f.catalog.set_title_listed(ALEX, "movie", "12", true).await.unwrap().is_none(), "not kept");
    let changed = f.catalog.set_title_listed(ALEX, "movie", "10", true).await.unwrap().unwrap();
    assert!(!changed.was && changed.now);
    f.later(1000);
    f.catalog.set_title_listed(ALEX, "movie", "11", true).await.unwrap();
    f.catalog.set_title_listed(SAM, "movie", "10", true).await.unwrap();
    let again = f.catalog.set_title_listed(ALEX, "movie", "10", true).await.unwrap().unwrap();
    assert!(again.was && again.now, "listing it again keeps when it was added");
    assert_eq!(names(&f.catalog.listed_titles(ALEX).await.unwrap()), ["Tron", "Ronin"]);
    assert!(f.catalog.title_listed(SAM, "movie", "10").await.unwrap());

    // Kept past a week while listed.
    f.later(TITLES_KEPT_MS + 1);
    f.catalog.forget_stale_titles("movie", "1").await.unwrap();
    assert!(f.catalog.title_not_here("movie", "10").await.unwrap().is_some());

    // The film arrives: each list holds the work instead, at once.
    let added = sqlx::query_scalar::<_, i64>("SELECT added FROM my_list_titles WHERE profile_id = ?1 AND tmdb = '10'")
        .bind(ALEX)
        .fetch_one(f.db.read())
        .await
        .unwrap();
    let ronin = f.film(1, "Ronin", "10").await;
    assert_eq!(names(&f.catalog.listed_titles(ALEX).await.unwrap()), ["Tron"], "the work stands in for it");
    assert!(f.catalog.set_title_listed(ALEX, "movie", "10", false).await.unwrap().is_none(), "it's here");
    assert_eq!(f.listed(ALEX, ronin).await, Some(added));
    assert!(f.listed(SAM, ronin).await.is_some());
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM my_list_titles WHERE tmdb = '10'")
        .fetch_one(f.db.read())
        .await
        .unwrap();
    assert_eq!(left, 0);

    let gone = f.catalog.set_title_listed(ALEX, "movie", "11", false).await.unwrap().unwrap();
    assert!(gone.was && !gone.now);
    assert!(f.catalog.listed_titles(ALEX).await.unwrap().is_empty());
}

#[tokio::test]
async fn my_list_holds_so_many_references_at_most() {
    let f = fixture().await;
    let many: Vec<NewTitle> =
        (0..=catalog::LISTED_TITLES_AT_MOST).map(|n| title("movie", &n.to_string(), "A Film", 2000)).collect();
    f.catalog.keep_titles(&many).await.unwrap();
    for n in 0..catalog::LISTED_TITLES_AT_MOST {
        f.catalog.set_title_listed(ALEX, "movie", &n.to_string(), true).await.unwrap();
    }
    let last = catalog::LISTED_TITLES_AT_MOST.to_string();
    assert!(f.catalog.set_title_listed(ALEX, "movie", &last, true).await.is_err());
    assert!(f.catalog.set_title_listed(SAM, "movie", &last, true).await.unwrap().is_some());
}

#[tokio::test]
async fn a_request_makes_the_work_from_its_reference_and_my_lists_follow() {
    let f = fixture().await;
    let mut told = f.catalog.people_changes();
    f.catalog.keep_titles(&[title("movie", "10", "Ronin", 1998)]).await.unwrap();
    f.catalog.set_title_listed(SAM, "movie", "10", true).await.unwrap();
    assert_eq!(f.catalog.work_for_title("movie", "11", LIBRARY).await.unwrap(), None, "not kept");
    assert_eq!(f.catalog.work_for_title("movie", "10", Uuid::from_u128(9)).await.unwrap(), None, "no library");
    assert_eq!(f.catalog.work_for_title("person", "10", LIBRARY).await.unwrap(), None);

    let (work, made) = f.catalog.work_for_title("movie", "10", LIBRARY).await.unwrap().unwrap();
    assert!(made);
    let (name, year): (String, Option<i64>) =
        sqlx::query_as("SELECT title, year FROM works WHERE id = ?1").bind(work).fetch_one(f.db.read()).await.unwrap();
    assert_eq!((name.as_str(), year), ("Ronin", Some(1998)));
    assert_eq!(f.catalog.work_by_tmdb("movie", "10").await.unwrap(), Some(work));
    assert!(f.listed(SAM, work).await.is_some(), "Sam's list holds the work now");
    let change = told.try_recv().unwrap();
    assert_eq!(change.works().map(|(w, _)| w).collect::<Vec<_>>(), [work], "and Sam's told");
    assert!(f.catalog.listed_titles(SAM).await.unwrap().is_empty());
    assert_eq!(
        f.catalog.work_for_title("movie", "10", LIBRARY).await.unwrap(),
        Some((work, false)),
        "the same work again"
    );

    // Taken back, for a request that failed: Sam's entry goes back, and
    // the work goes.
    assert!(f.catalog.undo_work_for_title(work, "movie", "10").await.unwrap());
    let change = told.try_recv().unwrap();
    assert_eq!(change.works().map(|(w, _)| w).collect::<Vec<_>>(), [work], "Sam's told");
    assert_eq!(names(&f.catalog.listed_titles(SAM).await.unwrap()), ["Ronin"]);
    assert_eq!(f.catalog.work_by_tmdb("movie", "10").await.unwrap(), None, "the work's gone");
    let (gone,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM works WHERE id = ?1").bind(work).fetch_one(f.db.read()).await.unwrap();
    assert_eq!(gone, 0);

    // One someone else keeps meanwhile stays, in the lists that hold it.
    let (work, made) = f.catalog.work_for_title("movie", "10", LIBRARY).await.unwrap().unwrap();
    assert!(made);
    f.catalog.set_rating(ALEX, work, Some(8)).await.unwrap();
    assert!(!f.catalog.undo_work_for_title(work, "movie", "10").await.unwrap());
    assert_eq!(f.catalog.work_by_tmdb("movie", "10").await.unwrap(), Some(work), "Alex rated it");
    assert!(f.listed(SAM, work).await.is_some(), "Sam's list holds it still");
    assert!(f.catalog.listed_titles(SAM).await.unwrap().is_empty());

    let heat = f.film(2, "Heat", "949").await;
    assert_eq!(
        f.catalog.work_for_title("movie", "949", LIBRARY).await.unwrap(),
        Some((heat, false)),
        "one here is that one"
    );
}

#[tokio::test]
async fn a_persons_titles_are_newest_first_with_their_parts_and_go_after_a_week() {
    let f = fixture().await;
    let due = f.catalog.person_titles_due(PERSON).await.unwrap().unwrap();
    assert_eq!((due.tmdb.as_str(), due.language.as_str()), ("77", "en"));
    f.film(1, "Heat", "949").await;
    let credits = [
        (title("movie", "10", "Ronin", 1998), "cast".to_owned(), "Deirdre".to_owned()),
        (title("movie", "949", "Heat", 1995), "cast".to_owned(), "Eady".to_owned()),
        (title("show", "20", "A Show", 2010), "cast".to_owned(), "Herself".to_owned()),
        (title("movie", "10", "Ronin", 1998), "producer".to_owned(), String::new()),
    ];
    f.catalog.write_person_titles(PERSON, &credits).await.unwrap();
    assert!(f.catalog.person_titles_due(PERSON).await.unwrap().is_none());

    let titles = f.catalog.person_titles(PERSON).await.unwrap();
    let found: Vec<(&str, usize)> = titles.iter().map(|t| (t.title.title.as_str(), t.roles.len())).collect();
    assert_eq!(found, [("A Show", 1), ("Ronin", 2)], "what's here isn't listed");
    assert_eq!(titles[1].roles[0], ("cast".to_owned(), "Deirdre".to_owned()));

    f.later(TITLES_KEPT_MS + 1);
    assert!(f.catalog.person_titles_due(PERSON).await.unwrap().is_some());
    f.catalog.forget_stale_titles("movie", "1").await.unwrap();
    assert!(f.catalog.person_titles(PERSON).await.unwrap().is_empty());
    assert!(f.catalog.title_not_here("movie", "10").await.unwrap().is_none());
}

#[tokio::test]
async fn a_works_recommendations_not_here_follow_its_lists() {
    let f = fixture().await;
    let heat = f.film(1, "Heat", "949").await;
    f.film(2, "Collateral", "1538").await;
    let related = Related {
        recommended: vec!["1538".into(), "10".into(), "11".into()],
        similar: vec!["12".into()],
        titles: vec![title("movie", "10", "Ronin", 1998), title("movie", "1538", "Collateral", 2004)],
    };
    let asked = WithoutRelated { id: heat, kind: "movie".into(), value: "949".into() };
    f.catalog.write_related_asked("tmdb", &[(asked, related)]).await.unwrap();

    // 11 has no reference: kept, but asked again a day on.
    let found = f.catalog.recommended_not_here(heat).await.unwrap();
    assert_eq!(names(&found.titles), ["Ronin"]);
    assert_eq!(found.due, None);
    f.later(86_400_000 + 1);
    let found = f.catalog.recommended_not_here(heat).await.unwrap();
    assert_eq!(found.due, Some(("movie".to_owned(), "949".to_owned())));

    let again = Related {
        recommended: vec!["11".into()],
        similar: Vec::new(),
        titles: vec![title("movie", "11", "Tron", 1982)],
    };
    assert!(f.catalog.write_related_again(heat, "949", &again).await.unwrap());
    assert!(!f.catalog.write_related_again(heat, "1", &again).await.unwrap(), "matched elsewhere meanwhile");
    let found = f.catalog.recommended_not_here(heat).await.unwrap();
    assert_eq!((names(&found.titles), found.due), (vec!["Tron"], None));
    f.later(TITLES_KEPT_MS + 1);
    assert!(f.catalog.recommended_not_here(heat).await.unwrap().due.is_some(), "a week on");
}

#[tokio::test]
async fn forgetting_stale_references_gives_the_posters_nothing_else_keeps() {
    let f = fixture().await;
    let kept =
        [title("movie", "10", "Ronin", 1998), title("movie", "11", "Tron", 1982), title("movie", "12", "Up", 2009)];
    f.catalog.keep_titles(&kept).await.unwrap();
    f.catalog.keep_title_poster("movie", "10", "https://image.tmdb.org/t/p/w780/10.jpg", "aa").await.unwrap();
    f.catalog.keep_title_poster("movie", "11", "https://image.tmdb.org/t/p/w780/11.jpg", "bb").await.unwrap();
    f.catalog.set_title_listed(ALEX, "movie", "11", true).await.unwrap();
    assert!(f.catalog.forget_stale_titles("movie", "1").await.unwrap().is_empty(), "nothing's stale yet");
    f.later(TITLES_KEPT_MS + 1);
    let gone = f.catalog.forget_stale_titles("movie", "12").await.unwrap();
    assert_eq!(gone, ["aa"], "Tron is in My List");
    assert!(f.catalog.title_not_here("movie", "11").await.unwrap().is_some());
    assert!(f.catalog.title_not_here("movie", "12").await.unwrap().is_some(), "the one being shown stays");
}

#[tokio::test]
async fn references_no_one_was_shown_go_as_lists_are_kept() {
    let f = fixture().await;
    let heat = f.film(1, "Heat", "949").await;
    let ronin = f.film(2, "Ronin", "8195").await;
    let early =
        [title("movie", "10", "Tron", 1982), title("movie", "11", "Alien", 1979), title("movie", "13", "Big", 1988)];
    f.catalog.keep_titles(&early).await.unwrap();
    f.catalog.keep_title_poster("movie", "11", "https://image.tmdb.org/t/p/w780/11.jpg", "aa").await.unwrap();
    f.later(TITLES_KEPT_MS + 1);
    let asked = |id, value: &str| WithoutRelated { id, kind: "movie".into(), value: value.into() };
    let lists = Related {
        recommended: vec!["12".into(), "13".into()],
        similar: Vec::new(),
        titles: vec![title("movie", "12", "Up", 2009), title("movie", "13", "Big", 1988)],
    };
    f.catalog.write_related_asked("tmdb", &[(asked(heat, "949"), lists.clone())]).await.unwrap();
    assert!(f.catalog.title_not_here("movie", "10").await.unwrap().is_none(), "never shown, a week old");
    assert!(
        f.catalog.title_not_here("movie", "11").await.unwrap().is_some(),
        "its poster goes with the next one fetched"
    );
    assert!(f.catalog.title_not_here("movie", "12").await.unwrap().is_some());
    assert!(f.catalog.title_not_here("movie", "13").await.unwrap().is_some(), "the lists name it");
    f.catalog.write_related_asked("tmdb", &[(asked(ronin, "8195"), lists)]).await.unwrap();
}

#[tokio::test]
async fn a_request_takes_on_a_work_of_its_title_without_an_id_and_says_so() {
    let f = fixture().await;
    f.catalog.keep_titles(&[title("movie", "10", "Ronin", 1998)]).await.unwrap();
    let id = Uuid::from_u128(1);
    let mut tx = f.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, origin, seq)
         VALUES (?1, 'movie', ?1, 'en', 'Ronin', 'Ronin', 1998, 'unidentified', 0)",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable) VALUES (?1, ?2, ?2, 'movie', 1, 1)")
        .bind(LIBRARY)
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(f.catalog.work_for_title("movie", "10", LIBRARY).await.unwrap(), Some((id, false)), "not made: kept");
}
