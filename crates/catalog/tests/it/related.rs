//! Related works (`Catalog::works_like`, catalog.md#more-like-this): the
//! provider's recommendations here first, in its order, then its similar
//! titles, then the catalog's own score; of the work's kind and libraries,
//! within what a profile sees.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use catalog::{Access, BoxSetFilms, Catalog, Related, Rule, WithoutRelated};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

const LIBRARY: Uuid = Uuid::from_u128(1000);
const OTHER: Uuid = Uuid::from_u128(1001);

struct Fixture {
    _dir: tempfile::TempDir,
    db: db::Db,
    catalog: Catalog,
    next: u128,
}

/// A work: its kind, title, TMDB id, the age it's rated for, and genres.
struct Work {
    kind: &'static str,
    title: &'static str,
    tmdb: Option<&'static str>,
    age: i64,
    genres: &'static [&'static str],
}

fn film(title: &'static str, tmdb: &'static str) -> Work {
    Work { kind: "movie", title, tmdb: Some(tmdb), age: 0, genres: &[] }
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
    tx.commit().await.unwrap();
    Fixture { _dir: dir, db, catalog, next: 1 }
}

impl Fixture {
    async fn add(&mut self, work: Work, library: Uuid) -> Uuid {
        let id = Uuid::from_u128(self.next);
        self.next += 1;
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, min_age, origin, seq)
             VALUES (?1, ?2, ?1, 'en', ?3, ?4, 2000, ?5, 'provider', 0)",
        )
        .bind(id)
        .bind(work.kind)
        .bind(work.title)
        .bind(catalog::sort_title(work.title))
        .bind(work.age)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable)
             VALUES (?1, ?2, ?2, ?3, 1, 1)",
        )
        .bind(library)
        .bind(id)
        .bind(work.kind)
        .execute(&mut *tx)
        .await
        .unwrap();
        if let Some(tmdb) = work.tmdb {
            sqlx::query("INSERT INTO work_ids (provider, kind, value, work_id) VALUES ('tmdb', ?1, ?2, ?3)")
                .bind(work.kind)
                .bind(tmdb)
                .bind(id)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        for (position, genre) in work.genres.iter().enumerate() {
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

    /// Writes `work`'s lists as the backfill does, as if never written.
    async fn relate(&self, work: Uuid, recommended: &[&str], similar: &[&str]) {
        let related = Related {
            recommended: recommended.iter().map(|s| (*s).to_owned()).collect(),
            similar: similar.iter().map(|s| (*s).to_owned()).collect(),
            titles: Vec::new(),
        };
        let mut tx = self.db.write().await.unwrap();
        sqlx::query("UPDATE works SET related_fetched = NULL WHERE id = ?1")
            .bind(work)
            .execute(&mut *tx)
            .await
            .unwrap();
        let (kind, value): (String, String) = sqlx::query_as(
            "SELECT w.kind, i.value FROM works w JOIN work_ids i ON i.work_id = w.id AND i.provider = 'tmdb' WHERE w.id = ?1",
        )
        .bind(work)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let asked = WithoutRelated { id: work, kind, value };
        assert_eq!(self.catalog.write_related_asked("tmdb", &[(asked, related)]).await.unwrap(), 1);
    }

    /// As Jellyfin apps' Similar ranks them: a film's box set first.
    async fn like(&self, access: &Access, work: Uuid, limit: u32) -> Vec<String> {
        self.like_with(access, work, limit, BoxSetFilms::First).await
    }

    async fn like_with(&self, access: &Access, work: Uuid, limit: u32, box_set: BoxSetFilms) -> Vec<String> {
        let like = self.catalog.works_like(access, work, limit, box_set).await.unwrap();
        like.into_iter().map(|w| w.title).collect()
    }
}

#[tokio::test]
async fn recommendations_then_similar_titles_then_the_catalogs_own_score() {
    let mut f = fixture().await;
    let source = Work { genres: &["Action"], ..film("The Matrix", "603") };
    let source = f.add(source, LIBRARY).await;
    f.add(film("Recommended Second", "2"), LIBRARY).await;
    f.add(film("Recommended First", "1"), LIBRARY).await;
    f.add(film("Similar Only", "3"), LIBRARY).await;
    // Sharing a genre: only the catalog's score finds it.
    f.add(Work { genres: &["Action"], ..film("Action Too", "4") }, LIBRARY).await;
    // Of another kind, with a TMDB id TMDB's films share: never a film's.
    f.add(Work { kind: "show", ..film("A Show", "3") }, LIBRARY).await;
    // Not in a library the film is in.
    f.add(film("Elsewhere", "5"), OTHER).await;
    // In both lists ("2"), and one the server hasn't ("999").
    f.relate(source, &["1", "999", "2", "5"], &["2", "3", "603"]).await;
    let all = Access::everything();
    assert_eq!(
        f.like(&all, source, 20).await,
        ["Recommended First", "Recommended Second", "Similar Only", "Action Too"],
        "each once, the film itself never",
    );
    assert_eq!(f.like(&all, source, 2).await, ["Recommended First", "Recommended Second"]);

    // Written again: the new lists take the old ones' place.
    f.relate(source, &["3"], &[]).await;
    assert_eq!(f.like(&all, source, 20).await, ["Similar Only", "Action Too"]);
    f.relate(source, &[], &[]).await;
    assert_eq!(f.like(&all, source, 20).await, ["Action Too"], "none: the score alone");
}

#[tokio::test]
async fn a_title_added_later_takes_its_place_without_asking_again() {
    let mut f = fixture().await;
    let source = f.add(film("The Matrix", "603"), LIBRARY).await;
    f.add(film("Here", "2"), LIBRARY).await;
    f.relate(source, &["1", "2"], &[]).await;
    let all = Access::everything();
    assert_eq!(f.like(&all, source, 20).await, ["Here"], "not here yet");
    f.add(film("Arrived", "1"), LIBRARY).await;
    assert_eq!(f.like(&all, source, 20).await, ["Arrived", "Here"], "in TMDB's order");
}

#[tokio::test]
async fn limits_hold_and_a_work_unseen_has_none() {
    let mut f = fixture().await;
    let source = f.add(film("Family Film", "10"), LIBRARY).await;
    f.add(Work { age: 17, ..film("For Adults", "11") }, LIBRARY).await;
    let hidden = f.add(film("Hidden", "12"), LIBRARY).await;
    f.add(film("For All", "13"), LIBRARY).await;
    let adult = f.add(Work { age: 17, ..film("Adult Source", "14") }, LIBRARY).await;
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Hidden')")
        .bind(hidden)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    f.relate(source, &["11", "12", "13"], &[]).await;
    f.relate(adult, &["10"], &[]).await;
    let kids = Access::new(
        Some(vec![LIBRARY]),
        vec![Rule { age: Some(12), hidden: vec!["Hidden".into()], ..Rule::default() }],
    );
    assert_eq!(f.like(&Access::everything(), source, 20).await, ["For Adults", "Hidden", "For All"]);
    assert_eq!(f.like(&kids, source, 20).await, ["For All"]);
    assert!(f.like(&kids, adult, 20).await.is_empty(), "a work the profile doesn't see");
    let elsewhere = Access::new(Some(vec![OTHER]), Vec::new());
    assert!(f.like(&elsewhere, source, 20).await.is_empty(), "nor one in a library it doesn't see");
}

#[tokio::test]
async fn a_films_box_set_comes_first_in_release_order_up_to_half_the_row() {
    let mut f = fixture().await;
    // Sharing a genre too, so the catalog's score finds the set's films.
    let part = |title, tmdb| Work { genres: &["Spy"], ..film(title, tmdb) };
    let first = f.add(part("Part One", "1"), LIBRARY).await;
    let third = f.add(part("Part Three", "3"), LIBRARY).await;
    let second = f.add(part("Part Two", "2"), LIBRARY).await;
    let unknown = f.add(part("Unknown", "8"), LIBRARY).await;
    f.add(film("Recommended", "4"), LIBRARY).await;
    f.add(Work { tmdb: None, ..film("Unrelated", "") }, LIBRARY).await;
    let mut tx = f.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO box_sets (id, provider, provider_id, name, sort_name, created, seq)
         VALUES (?1, 'tmdb', '7', 'Parts', 'parts', 0, 0)",
    )
    .bind(Uuid::from_u128(77))
    .execute(&mut *tx)
    .await
    .unwrap();
    // Part Two has only its year, Part Three's: after it. Unknown has
    // neither: last.
    for (work, date, year) in [
        (first, Some("2001-01-01"), Some(2001)),
        (second, None, Some(2005)),
        (third, Some("2005-01-01"), Some(2005)),
        (unknown, None, None),
    ] {
        sqlx::query("INSERT INTO work_box_sets (work_id, provider, value, title) VALUES (?1, 'tmdb', '7', 'Parts')")
            .bind(work)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE works SET date = ?2, year = ?3 WHERE id = ?1")
            .bind(work)
            .bind(date)
            .bind(year)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    // TMDB lists a part after another film: the set still comes first.
    f.relate(first, &["4", "3"], &[]).await;
    let all = Access::everything();
    assert_eq!(f.like(&all, first, 20).await, ["Part Three", "Part Two", "Unknown", "Recommended"]);
    assert_eq!(f.like(&all, first, 2).await, ["Part Three", "Recommended"], "half the row, then TMDB's");
    assert_eq!(f.like(&all, second, 20).await, ["Part One", "Part Three", "Unknown"], "without TMDB's lists");

    // Left out, as the web client's Part of shows them: TMDB's lists
    // first, and a film of the set TMDB recommends ("3") left out too.
    let left_out = |work, limit| f.like_with(&all, work, limit, BoxSetFilms::LeftOut);
    assert_eq!(left_out(first, 20).await, ["Recommended"]);
    assert_eq!(left_out(first, 1).await, ["Recommended"]);
    assert!(left_out(second, 20).await.is_empty(), "nor by the score: nothing like it but its set");

    // Hidden by an administrator: a set that counts for nothing.
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("UPDATE box_sets SET hidden = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let as_any = ["Recommended", "Part Three", "Part Two", "Unknown"];
    assert_eq!(f.like(&all, first, 20).await, as_any, "by TMDB's lists, then the score");
    // Not shown in Part of either: its films rank as any others.
    assert_eq!(f.like_with(&all, first, 20, BoxSetFilms::LeftOut).await, as_any);
}

#[tokio::test]
async fn only_movies_and_shows_have_works_like_them() {
    let mut f = fixture().await;
    let album = Work { kind: "album", genres: &["Jazz"], ..film("Kind of Blue", "1") };
    let album = f.add(album, LIBRARY).await;
    f.add(Work { kind: "album", genres: &["Jazz"], ..film("A Love Supreme", "2") }, LIBRARY).await;
    f.relate(album, &["2"], &[]).await;
    assert!(f.like(&Access::everything(), album, 20).await.is_empty());
}
