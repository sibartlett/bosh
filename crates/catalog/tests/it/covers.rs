//! Collections' covers and backdrops (catalog.md#collections): composed of
//! their works' posters, no film on two covers where it can be helped, of
//! only what the viewer sees; or chosen.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use catalog::{Access, ArtChoice, ArtSet, Catalog, Collection, Cover, CoverShape, NewCollection, Rule};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

const MOVIES: Uuid = Uuid::from_u128(1000);
const OTHER: Uuid = Uuid::from_u128(1001);
const NOW: u64 = 1_795_000_000;

struct Fixture {
    _dir: tempfile::TempDir,
    db: db::Db,
    catalog: Catalog,
    clock: Arc<ManualClock>,
}

impl Fixture {
    /// Film `n` in `library`, rated for `age`, with poster `p{n}` and, when
    /// `backdrop`, backdrop `b{n}`.
    async fn film(&self, n: u128, age: i64, library: Uuid, backdrop: bool) -> Uuid {
        let id = Uuid::from_u128(n);
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, min_age, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', ?2, ?2, 2000, ?3, 'provider', 0)",
        )
        .bind(id)
        .bind(format!("Film {n:02}"))
        .bind(age)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
             VALUES (?1, ?2, ?2, 'movie', 1, 1, 0)",
        )
        .bind(library)
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
        let kinds: &[&str] = if backdrop { &["poster", "backdrop"] } else { &["poster"] };
        for kind in kinds {
            let letter = &kind[..1];
            sqlx::query(
                "INSERT INTO artwork (id, work_id, kind, source, blob, chosen) VALUES (?1, ?2, ?3, 'provider', ?4, 1)",
            )
            .bind(Uuid::from_u128(n * 10 + u128::from(letter == "b")))
            .bind(id)
            .bind(*kind)
            .bind(format!("blob:{letter}{n}"))
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
        id
    }

    async fn collection(&self, title: &str, works: Vec<Uuid>) -> Collection {
        // Each a moment after the one before: covers are picked oldest first.
        self.clock.advance(std::time::Duration::from_secs(1));
        let new = NewCollection {
            library: MOVIES,
            title: title.into(),
            summary: None,
            rule: None,
            works,
            builtin: None,
            kept_by: None,
        };
        self.catalog.add_collection(new).await.unwrap()
    }

    async fn look(&self, access: &Access, collection: &Collection) -> catalog::CollectionLook {
        let looks = self.catalog.collection_looks(access, Uuid::nil(), std::slice::from_ref(collection)).await.unwrap();
        looks.get(&collection.id).cloned().unwrap()
    }
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(NOW));
    let catalog = Catalog::new(Context::new(clock.clone(), Arc::new(SeededRandom::new(7))), db.clone());
    let f = Fixture { _dir: dir, db, catalog, clock };
    let mut tx = f.db.write().await.unwrap();
    for (id, name, position) in [(MOVIES, "Movies", 1), (OTHER, "Other", 2)] {
        sqlx::query(
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, ?2, 'movies', ?3, 'en', 'US', 0, 0)",
        )
        .bind(id)
        .bind(name)
        .bind(position)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    f
}

fn posters(cover: Option<&Cover>) -> Vec<String> {
    match cover {
        Some(Cover::Composed(c)) => c.posters.clone(),
        other => panic!("a composed cover, not {other:?}"),
    }
}

#[tokio::test]
async fn covers_are_composed_without_repeating_a_film_and_of_what_the_viewer_sees() {
    let f = fixture().await;
    let mut films = Vec::new();
    for n in 1..=6 {
        films.push(f.film(n, if n == 1 { 18 } else { 0 }, MOVIES, n == 2).await);
    }
    let first = f.collection("First", films[..5].to_vec()).await;
    let second = f.collection("Second", films.clone()).await;
    let one = f.collection("One", vec![films[5]]).await;
    let empty = f.collection("Empty", Vec::new()).await;
    let all = Access::everything();

    // The oldest takes its first four; the next those it doesn't show,
    // topped up with the rest; never one film twice on a cover.
    assert_eq!(posters(f.look(&all, &first).await.poster.as_ref()), ["p1", "p2", "p3", "p4"]);
    let second_posters = posters(f.look(&all, &second).await.poster.as_ref());
    assert_eq!(second_posters.len(), 4);
    assert!(
        second_posters.contains(&"p5".to_owned()) && second_posters.contains(&"p6".to_owned()),
        "{second_posters:?}"
    );
    let mut unique = second_posters.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 4, "{second_posters:?}");
    assert_eq!(posters(f.look(&all, &one).await.poster.as_ref()), ["p6"], "one film: its poster alone");
    let nothing = f.look(&all, &empty).await;
    assert_eq!((nothing.count, nothing.poster.is_none(), nothing.backdrop.is_none()), (0, true, true));

    // A profile kept from the first film never sees its poster.
    let limited = Access::new(
        None,
        vec![Rule { age: Some(12), unrated: false, hidden: Vec::new(), shown: Vec::new(), only: false }],
    );
    let look = f.look(&limited, &first).await;
    assert_eq!(look.count, 4);
    assert!(!posters(look.poster.as_ref()).contains(&"p1".to_owned()));

    // The backdrop is the first film's that has one.
    assert!(matches!(f.look(&all, &first).await.backdrop, Some(Cover::Work(w, _)) if w == films[1]));
}

#[tokio::test]
async fn a_chosen_poster_and_backdrop_come_before_the_automatic_ones() {
    let f = fixture().await;
    let a = f.film(1, 0, MOVIES, true).await;
    let b = f.film(2, 18, MOVIES, true).await;
    let elsewhere = f.film(3, 0, OTHER, false).await;
    let collection = f.collection("Chosen", vec![a, b]).await;
    let all = Access::everything();

    // A film's: shown where the viewer sees it, else the automatic one.
    assert!(f.catalog.set_collection_art(collection.id, Some(ArtSet::Work(b)), Some(ArtSet::Work(b))).await.unwrap());
    let look = f.look(&all, &collection).await;
    assert!(matches!(look.poster, Some(Cover::Work(w, _)) if w == b), "{:?}", look.poster);
    assert!(matches!(look.backdrop, Some(Cover::Work(w, _)) if w == b), "{:?}", look.backdrop);
    let limited = Access::new(
        None,
        vec![Rule { age: Some(12), unrated: false, hidden: Vec::new(), shown: Vec::new(), only: false }],
    );
    let look = f.look(&limited, &collection).await;
    assert_eq!(posters(look.poster.as_ref()), ["p1"]);
    assert!(matches!(look.backdrop, Some(Cover::Work(w, _)) if w == a), "{:?}", look.backdrop);

    // A picture of its own; no backdrop at all.
    let own = ArtSet::Own { source: "upload", hash: "up".into(), width: Some(600), height: Some(900) };
    assert!(f.catalog.set_collection_art(collection.id, Some(own), Some(ArtSet::None)).await.unwrap());
    let look = f.look(&all, &collection).await;
    assert!(matches!(look.poster, Some(Cover::Own(ref p)) if p.hash == "up"), "{:?}", look.poster);
    assert!(look.backdrop.is_none());
    let art = f.catalog.collection_art(&[collection.id]).await.unwrap().remove(&collection.id).unwrap();
    assert_eq!((matches!(art.poster, ArtChoice::Own { .. }), art.backdrop), (true, ArtChoice::None));

    // Refused: a film from another library, no poster, Plex's without one.
    assert!(f.catalog.set_collection_art(collection.id, Some(ArtSet::Work(elsewhere)), None).await.is_err());
    assert!(f.catalog.set_collection_art(collection.id, Some(ArtSet::None), None).await.is_err());
    assert!(f.catalog.set_collection_art(collection.id, Some(ArtSet::Plex), None).await.is_err());
    assert!(!f.catalog.set_collection_art(Uuid::from_u128(9), Some(ArtSet::Automatic), None).await.unwrap());

    // Plex's, brought: shown, until another is chosen here; moving in
    // again doesn't undo that.
    let plex = catalog::Picture { kind: "poster".into(), hash: "px".into(), width: None, height: None, tone: None };
    let brought = f.collection("Brought", vec![a]).await;
    let care = catalog::CollectionCare { poster: Some(plex), ..Default::default() };
    let bring = async || {
        let mut tx = f.db.write().await.unwrap();
        let written = f.catalog.fill_moved_collection(&mut tx, brought.id, &[], &care).await.unwrap().unwrap();
        assert_eq!(written.updated, written.was, "not a change made here");
        tx.commit().await.unwrap();
    };
    bring().await;
    assert!(matches!(f.look(&all, &brought).await.poster, Some(Cover::Own(ref p)) if p.hash == "px"));
    assert!(f.catalog.set_collection_art(brought.id, Some(ArtSet::Automatic), None).await.unwrap());
    bring().await;
    assert!(matches!(f.look(&all, &brought).await.poster, Some(Cover::Composed(_))));
    assert!(f.catalog.set_collection_art(brought.id, Some(ArtSet::Plex), None).await.unwrap());
    assert!(matches!(f.look(&all, &brought).await.poster, Some(Cover::Own(ref p)) if p.hash == "px"));
}

/// Choose artwork's Automatic shows the cover a collection gets once it's
/// saved, while another poster is chosen: with the films its library's
/// older collections show left out where they can be.
#[tokio::test]
async fn automatic_shows_the_cover_that_saving_it_gives() {
    let f = fixture().await;
    let mut films = Vec::new();
    for n in 1..=8 {
        films.push(f.film(n, 0, MOVIES, false).await);
    }
    f.collection("Older", films[..4].to_vec()).await;
    let chosen = f.collection("Chosen", films.clone()).await;
    let newer = f.collection("Newer", films.clone()).await;
    let all = Access::everything();
    f.catalog.set_collection_art(chosen.id, Some(ArtSet::Work(films[7])), None).await.unwrap();
    let others = posters(f.look(&all, &newer).await.poster.as_ref());

    let offered = f.catalog.automatic_cover(&all, Uuid::nil(), &chosen).await.unwrap().unwrap();
    assert_eq!(offered.posters, ["p5", "p6", "p7", "p8"]);
    // Only looked at: the others' covers are as they were.
    assert_eq!(posters(f.look(&all, &newer).await.poster.as_ref()), others);
    f.catalog.set_collection_art(chosen.id, Some(ArtSet::Automatic), None).await.unwrap();
    assert_eq!(f.look(&all, &chosen).await.poster, Some(Cover::Composed(offered)));
}

/// Whoever doesn't see the film whose poster was chosen gets the automatic
/// cover, the same one whether the collection is asked for alone or listed.
#[tokio::test]
async fn a_chosen_poster_not_seen_gives_one_cover_wherever_its_asked_for() {
    let f = fixture().await;
    let mut films = Vec::new();
    for n in 1..=8 {
        films.push(f.film(n, if n == 8 { 18 } else { 0 }, MOVIES, false).await);
    }
    let older = f.collection("Older", films[..4].to_vec()).await;
    let chosen = f.collection("Chosen", films.clone()).await;
    f.catalog.set_collection_art(chosen.id, Some(ArtSet::Work(films[7])), None).await.unwrap();
    let limited = Access::new(
        None,
        vec![Rule { age: Some(12), unrated: false, hidden: Vec::new(), shown: Vec::new(), only: false }],
    );
    let alone = f.look(&limited, &chosen).await.poster;
    assert_eq!(posters(alone.as_ref()), ["p5", "p6", "p7", "p1"]);
    let listed = f.catalog.collection_looks(&limited, Uuid::nil(), &[older, chosen.clone()]).await.unwrap();
    assert_eq!(listed.get(&chosen.id).unwrap().poster, alone);
}

#[tokio::test]
async fn a_composed_cover_is_kept_by_its_key_until_made() {
    let f = fixture().await;
    let a = f.film(1, 0, MOVIES, false).await;
    let collection = f.collection("Kept", vec![a]).await;
    let look = f.look(&Access::everything(), &collection).await;
    let Some(Cover::Composed(cover)) = look.poster else { panic!("composed") };
    assert_eq!(cover.key, catalog::CoverShape::Poster.key(&cover.posters));
    assert!(f.catalog.composed_cover(&cover.key).await.unwrap().is_none());
    f.catalog.remember_covers(&[&cover]).await.unwrap();
    f.catalog.remember_covers(&[&cover]).await.unwrap();
    assert_eq!(cover.posters, ["p1"]);
    assert_eq!(f.catalog.composed_cover(&cover.key).await.unwrap(), Some((cover.clone(), None)));
    f.catalog.cover_made(&cover, Some("made")).await.unwrap();
    assert_eq!(f.catalog.composed_cover(&cover.key).await.unwrap(), Some((cover, Some("made".to_owned()))));
    // Its shape is kept with it, whether it's listed first or made.
    for made in [true, false] {
        let square = catalog::ComposedCover::new(catalog::CoverShape::Square, vec![format!("p{made}")]);
        if made {
            f.catalog.cover_made(&square, None).await.unwrap();
        } else {
            f.catalog.remember_covers(&[&square]).await.unwrap();
        }
        assert_eq!(f.catalog.composed_cover(&square.key).await.unwrap(), Some((square, None)));
    }
}

#[tokio::test]
async fn covers_no_listing_names_for_a_month_are_forgotten() {
    let f = fixture().await;
    let a = f.film(1, 0, MOVIES, false).await;
    let b = f.film(2, 0, MOVIES, false).await;
    let old = f.collection("Old", vec![a]).await;
    let still = f.collection("Still", vec![b]).await;
    let cover_of = |look: catalog::CollectionLook| match look.poster {
        Some(Cover::Composed(cover)) => cover,
        _ => panic!("composed"),
    };
    let old = cover_of(f.look(&Access::everything(), &old).await);
    let still = cover_of(f.look(&Access::everything(), &still).await);
    f.catalog.cover_made(&old, Some("a")).await.unwrap();
    f.catalog.cover_made(&still, Some("b")).await.unwrap();
    // Twenty days on, one is listed again; forty days on, the other has
    // gone unnamed past a month.
    f.clock.advance(std::time::Duration::from_secs(20 * 86_400));
    f.catalog.remember_covers(&[&still]).await.unwrap();
    f.catalog.forget_unseen_covers().await.unwrap();
    assert!(f.catalog.composed_cover(&old.key).await.unwrap().is_some());
    f.clock.advance(std::time::Duration::from_secs(20 * 86_400));
    f.catalog.forget_unseen_covers().await.unwrap();
    assert!(f.catalog.composed_cover(&old.key).await.unwrap().is_none());
    assert!(f.catalog.composed_cover(&still.key).await.unwrap().is_some());
}

/// A playlist's cover is of its first four works, each once, an episode as
/// its show: four posters, or with fewer the first alone.
#[tokio::test]
async fn a_playlists_cover_is_its_first_four_posters_or_the_first_alone() {
    let f = fixture().await;
    let mut films = Vec::new();
    for n in 1..=5 {
        films.push(f.film(n, 0, MOVIES, false).await);
    }
    let bare = f.film(6, 0, MOVIES, false).await;
    let show = f.film(7, 0, MOVIES, false).await;
    let episode = Uuid::from_u128(8);
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("DELETE FROM artwork WHERE work_id = ?1").bind(bare).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE works SET kind = 'show' WHERE id = ?1").bind(show).execute(&mut *tx).await.unwrap();
    sqlx::query(
        "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, origin, seq)
         VALUES (?1, 'episode', ?2, ?2, 'en', 'E', 'e', 'provider', 0)",
    )
    .bind(episode)
    .bind(show)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let [a, b, c, d, e] = films[..] else { panic!("five films") };
    let cover = async |works: &[Uuid]| {
        let entries = works.iter().map(|w| catalog::PlaylistEntry { id: Uuid::from_u128(99), work: *w }).collect();
        // Beside another's, each gets its own.
        let other = vec![catalog::PlaylistEntry { id: Uuid::from_u128(98), work: e }];
        let (id, beside) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let playlists = [(id, entries), (beside, other)];
        let mut covers = f.catalog.playlist_covers(&Access::everything(), &playlists).await.unwrap();
        assert_eq!(covers[&beside].posters, ["p5"]);
        let cover = covers.remove(&id)?;
        assert_eq!(cover.shape, catalog::CoverShape::Square);
        Some(cover.posters)
    };
    assert_eq!(cover(&[a, b, a, episode, c, d]).await.unwrap(), ["p1", "p2", "p7", "p3"]);
    assert_eq!(cover(&[a, b, c]).await.unwrap(), ["p1"]);
    // A work with no poster among the first four leaves three: the first.
    assert_eq!(cover(&[bare, b, c, d, e]).await.unwrap(), ["p2"]);
    assert_eq!(cover(&[bare]).await, None);
    assert_eq!(cover(&[]).await, None);
}

/// Rates film `n`, by so many votes.
async fn rate(f: &Fixture, n: u128, rating: i64, votes: i64) {
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("UPDATE works SET audience_rating = ?2, audience_votes = ?3 WHERE id = ?1")
        .bind(Uuid::from_u128(n))
        .bind(rating)
        .bind(votes)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn run(f: &Fixture, sql: &'static str) {
    let mut tx = f.db.write().await.unwrap();
    sqlx::query(sql).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

/// The posters of the Movies library's cover for `access`; empty without one.
async fn wide(f: &Fixture, access: &Access) -> Vec<String> {
    let Some(cover) = f.catalog.library_cover(access, MOVIES).await.unwrap() else { return Vec::new() };
    assert_eq!((cover.shape, &cover.key), (CoverShape::Wide, &CoverShape::Wide.key(&cover.posters)));
    cover.posters
}

#[tokio::test]
async fn a_librarys_cover_is_of_its_best_rated_titles() {
    let f = fixture().await;
    let all = Access::everything();
    assert!(wide(&f, &all).await.is_empty(), "nothing in it");
    // Unrated, the first known come first, and one title is enough. Fewer
    // than it has room for are looked for again soon.
    let soon = std::time::Duration::from_secs(30);
    f.film(5, 0, MOVIES, false).await;
    f.clock.advance(soon);
    assert_eq!(wide(&f, &all).await, ["p5"]);
    for n in [1, 2, 3, 4] {
        f.film(n, 0, MOVIES, false).await;
    }
    f.clock.advance(soon);
    // A show counts as added when its latest episode was, which moves nothing.
    run(&f, "UPDATE library_works SET added = 10 - substr(hex(work_id), -1)").await;
    assert_eq!(wide(&f, &all).await, ["p1", "p2", "p3"]);

    // The kept ones stay until they're due, then the best rated show: few
    // votes come after many, and before none.
    rate(&f, 3, 70, 500).await;
    rate(&f, 4, 95, 3).await;
    rate(&f, 5, 80, 500).await;
    assert_eq!(wide(&f, &all).await, ["p1", "p2", "p3"]);
    let later = std::time::Duration::from_secs(11 * 60);
    f.clock.advance(later);
    assert_eq!(wide(&f, &all).await, ["p3", "p4", "p5"]);
    // Ratings that change places among them leave the cover alone.
    rate(&f, 3, 90, 500).await;
    f.clock.advance(later);
    assert_eq!(wide(&f, &all).await, ["p3", "p4", "p5"]);

    // A new poster shows at once.
    run(&f, "UPDATE artwork SET blob = 'blob:new' WHERE blob = 'blob:p3'").await;
    assert_eq!(wide(&f, &all).await, ["new", "p4", "p5"]);
    // Titles without a poster fetched, a place in the library or a copy (as
    // one only asked for) are left out, at once too.
    run(&f, "UPDATE artwork SET blob = NULL WHERE blob = 'blob:new'").await;
    assert_eq!(wide(&f, &all).await, ["p1", "p4", "p5"]);
    run(&f, "DELETE FROM library_works WHERE substr(hex(work_id), -1) = '4'").await;
    assert_eq!(wide(&f, &all).await, ["p1", "p2", "p5"]);
    run(&f, "UPDATE library_works SET copies = 0, added = NULL WHERE substr(hex(work_id), -1) = '1'").await;
    assert_eq!(wide(&f, &all).await, ["p2", "p5"]);
}

#[tokio::test]
async fn a_librarys_cover_is_of_titles_the_viewer_sees() {
    let f = fixture().await;
    let all = Access::everything();
    for (n, age) in [(1, 6), (2, 18), (3, 6), (4, 18), (5, 6)] {
        f.film(n, age, MOVIES, false).await;
        rate(&f, n, 90 - i64::try_from(n).unwrap(), 500).await;
    }
    let children = Access::new(None, vec![Rule { age: Some(12), ..Rule::default() }]);
    // Asked by turns, neither gets what was kept for the other.
    for _ in 0..2 {
        assert_eq!(wide(&f, &all).await, ["p1", "p2", "p3"]);
        assert_eq!(wide(&f, &children).await, ["p1", "p3", "p5"]);
    }
    // One they no longer may see is gone at once.
    run(&f, "UPDATE works SET min_age = 18 WHERE substr(hex(id), -1) = '3'").await;
    assert_eq!(wide(&f, &children).await, ["p1", "p5"]);
    // Nor has a library it isn't shown a cover, or one of another library's.
    assert!(wide(&f, &Access::new(Some(vec![OTHER]), Vec::new())).await.is_empty());
    assert!(f.catalog.library_cover(&all, OTHER).await.unwrap().is_none());
}

#[tokio::test]
async fn a_librarys_cover_is_kept_with_its_shape() {
    let f = fixture().await;
    f.film(1, 0, MOVIES, false).await;
    let cover = f.catalog.library_cover(&Access::everything(), MOVIES).await.unwrap().unwrap();
    assert_ne!(cover.key, CoverShape::Poster.key(&cover.posters));
    f.catalog.cover_made(&cover, Some("made")).await.unwrap();
    assert_eq!(f.catalog.composed_cover(&cover.key).await.unwrap(), Some((cover, Some("made".to_owned()))));
}
