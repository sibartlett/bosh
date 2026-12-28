//! A copy that leaves its title for one of its own, each way it can: the
//! new title keeps the labels it had there, and the date the copy was added
//! (catalog.md#identity-and-ids). One that joins a title with copies of its
//! own changes neither's labels.
//!
//! It also has which show a new episode joins by its folder, and which title
//! a new file joins by its name.

#![allow(clippy::unwrap_used)]

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use catalog::{
    Access, Catalog, EpisodeGuess, FileFacts, Group, GroupFile, GroupPart, Guess, MatchPut, Metadata, Moves, Named,
    NfoSidecar, RuleScope, SmartRule, Written,
};
use context::{Context, ManualClock, SeededRandom};
use serde_json::json;
use uuid::Uuid;

const LIBRARY: Uuid = Uuid::from_u128(1);
const SAM: Uuid = Uuid::from_u128(2);
const NOW: i64 = 1_795_000_000_000;
const DAY: i64 = 24 * 60 * 60 * 1000;

/// A file's path, and the one it had, if it's not new.
type Renamed<'a> = (&'a str, Option<&'a str>);

struct Fixture {
    _dir: tempfile::TempDir,
    db: db::Db,
    clock: Arc<ManualClock>,
    catalog: Catalog,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let catalog = Catalog::new(Context::new(clock.clone(), Arc::new(SeededRandom::new(7))), db.clone());
    let f = Fixture { _dir: dir, db, clock, catalog };
    f.sql(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (x'00000000000000000000000000000001', 'Library', 'movies', 1, 'en', 'US', 0, 0);
         INSERT INTO locations (id, library_id, connection_id, root, position)
         VALUES (x'00000000000000000000000000000001', x'00000000000000000000000000000001',
                 x'00000000000000000000000000000001', '/media', 1)",
    )
    .await;
    f
}

fn facts(path: &str) -> FileFacts {
    let fingerprint = path.bytes().fold(7u64, |hash, b| hash.wrapping_mul(31).wrapping_add(u64::from(b)));
    let fingerprint = Some(fingerprint.to_le_bytes().to_vec());
    FileFacts { path: path.into(), size: 1, modified: None, version: None, fingerprint }
}

fn film(title: &str, year: i32, tmdb: Option<&str>) -> Guess {
    let ids = tmdb.map(|id| ("tmdb", id.to_owned())).into_iter().collect();
    Guess { kind: "movie", title: title.into(), year: Some(year), ids, edition: None, episode: None }
}

/// Episodes `numbers` of season 1 of the show in the folder `title`.
fn episode(title: &str, tmdb: Option<&str>, numbers: &[i64]) -> Guess {
    let place = EpisodeGuess {
        season: Some(1),
        numbers: numbers.to_vec(),
        show_folder: title.into(),
        ..EpisodeGuess::default()
    };
    Guess { kind: "episode", year: None, episode: Some(place), ..film(title, 0, tmdb) }
}

fn nfo(path: &str, tmdb: &str, title: &str) -> NfoSidecar {
    let ids = vec![("tmdb".to_owned(), tmdb.to_owned())];
    NfoSidecar { path: path.into(), size: 1, ids, title: Some(title.into()), ..NfoSidecar::default() }
}

fn named(_kind: &str, _path: &str) -> Named {
    Named::default()
}

impl Fixture {
    async fn sql(&self, sql: &'static str) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::raw_sql(sql).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    /// The files at `paths`, new or renamed from another, each group one copy that
    /// its guess names, in one scan.
    async fn place(&self, groups: &[(&[Renamed<'_>], Guess)]) -> Moves {
        let mut placed = Vec::new();
        let mut moves = Moves::default();
        for (files, guess) in groups {
            let mut parts = Vec::new();
            for (n, (path, from)) in files.iter().enumerate() {
                let file = match from {
                    Some(from) if from == path => {
                        GroupFile::Known { id: self.file(path).await, moved: None, renamed: false }
                    }
                    Some(from) => {
                        let id = self.file(from).await;
                        moves.files.insert(id);
                        GroupFile::Known { id, moved: Some(facts(path)), renamed: true }
                    }
                    None => GroupFile::New(facts(path)),
                };
                parts.push(GroupPart { file, position: if files.len() > 1 { n as i64 + 1 } else { 0 } });
            }
            let stack = files.len() > 1;
            placed.push(Group { parts, guess: guess.clone(), stack, also: Vec::new() });
        }
        self.catalog.regroup(LIBRARY, &placed, &[], &mut moves).await.unwrap();
        moves
    }

    async fn add(&self, path: &str, guess: Guess) -> Uuid {
        self.place(&[(&[(path, None)], guess)]).await;
        self.work(path).await
    }

    async fn rename(&self, from: &str, to: &str, guess: Guess) -> Uuid {
        self.place(&[(&[(to, Some(from))], guess)]).await;
        self.work(to).await
    }

    async fn file(&self, path: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM files WHERE path = ?1").bind(path).fetch_one(self.db.read()).await.unwrap()
    }

    /// The copy of the file at `path` and its title: an episode's first.
    async fn copy(&self, path: &str) -> (Uuid, Uuid) {
        sqlx::query_as(
            "SELECT c.id, c.work_id FROM copies c JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id
             WHERE f.path = ?1 AND c.part_of IS NULL",
        )
        .bind(path)
        .fetch_one(self.db.read())
        .await
        .unwrap()
    }

    async fn work(&self, path: &str) -> Uuid {
        self.copy(path).await.1
    }

    async fn label(&self, work: Uuid, labels: &[&str]) {
        let labels: Vec<String> = labels.iter().map(|l| (*l).to_owned()).collect();
        self.catalog.set_work_labels(work, &labels).await.unwrap().unwrap();
    }

    async fn labels(&self, work: Uuid) -> Vec<String> {
        self.catalog.work_labels(work).await.unwrap()
    }

    /// The show and the season of the episode `work`.
    async fn above(&self, work: Uuid) -> (Uuid, Uuid) {
        sqlx::query_as("SELECT root_id, parent_id FROM works WHERE id = ?1")
            .bind(work)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }

    /// A show, its season and its first two episodes, in one file, each with
    /// a label; and a third: the first episode.
    async fn labeled_show(&self) -> Uuid {
        let first = self.add("Lost/1.mkv", episode("Lost", Some("1"), &[1, 2])).await;
        self.add("Lost/3.mkv", episode("Lost", Some("1"), &[3])).await;
        let ((show, season), second) = (self.above(first).await, self.sibling(first, 2).await);
        for (work, label) in [(show, "Scary"), (season, "Dull"), (first, "One"), (second, "Two")] {
            self.label(work, &[label]).await;
        }
        first
    }

    /// The labels of the episode `work`'s show, its season and itself.
    async fn labels_up(&self, work: Uuid) -> [Vec<String>; 3] {
        let (show, season) = self.above(work).await;
        [self.labels(show).await, self.labels(season).await, self.labels(work).await]
    }

    async fn added(&self, work: Uuid) -> Option<i64> {
        sqlx::query_scalar("SELECT added FROM library_works WHERE work_id = ?1")
            .bind(work)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }

    /// The episode numbered `number` of the show of `work`.
    async fn sibling(&self, work: Uuid, number: i64) -> Uuid {
        sqlx::query_scalar(
            "SELECT id FROM works WHERE kind = 'episode' AND \"index\" = ?2
                 AND parent_id = (SELECT parent_id FROM works WHERE id = ?1)",
        )
        .bind(work)
        .bind(number)
        .fetch_one(self.db.read())
        .await
        .unwrap()
    }

    /// Two copies of a film labeled Scary, the second matched by a close
    /// call a day after the first came: the film and that copy.
    async fn close_call(&self) -> (Uuid, Uuid) {
        let wish = self.add("Wish.mkv", film("Wish", 2023, Some("1"))).await;
        self.clock.advance(Duration::from_secs(24 * 60 * 60));
        assert_eq!(self.add("Wish 2.mkv", film("Wish", 2023, Some("1"))).await, wish);
        self.clock.advance(Duration::from_secs(24 * 60 * 60));
        self.label(wish, &["Scary", "Family"]).await;
        let copy = self.copy("Wish 2.mkv").await.0;
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO match_close_calls (id, copy_id, decided, provider, settled, chosen)
             VALUES (?1, ?1, 0, 'tmdb', 'votes', '{}')",
        )
        .bind(copy)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        (wish, copy)
    }

    /// The film TMDB calls `id` is chosen for `copy`, matched by a close
    /// call in `work`.
    async fn choose(&self, work: Uuid, copy: Uuid, id: &str) -> Written {
        let found =
            Metadata { ids: vec![("tmdb".into(), id.into())], title: "Wish Upon".into(), ..Metadata::default() };
        let revision = self.catalog.work_revision(work).await.unwrap().unwrap();
        self.catalog.write_copy_metadata(work, revision, copy, "tmdb", &found).await.unwrap()
    }

    /// The films labeled Scary, by a rule.
    async fn scary(&self) -> Vec<Uuid> {
        let rule = json!({ "version": 1, "kind": "movie",
            "match": { "all": [{ "field": "label", "op": "is", "values": ["Scary"] }] } });
        let rule = SmartRule::parse(&rule).unwrap();
        let everything = Access::everything();
        let found = self.catalog.evaluate_rule(&everything, SAM, &rule, RuleScope::Everywhere, 0, 10).await.unwrap();
        found.items.into_iter().map(|w| w.id).collect()
    }
}

#[tokio::test]
async fn a_film_split_off_by_a_match_chosen_by_hand_keeps_its_labels_and_its_date() {
    let f = fixture().await;
    let (wish, copy) = f.close_call().await;
    f.catalog.set_listed(SAM, wish, true).await.unwrap();
    assert_eq!(f.choose(wish, copy, "2").await, Written::Matched);
    let own = f.work("Wish 2.mkv").await;
    assert_ne!(own, wish);
    assert_eq!(f.labels(own).await, ["Scary", "Family"]);
    assert_eq!(f.labels(wish).await, ["Scary", "Family"], "the film it left keeps its own");
    assert_eq!(f.added(own).await, Some(NOW + DAY));
    // A rule by label finds both at once.
    let mut scary = f.scary().await;
    scary.sort();
    let mut both = vec![wish, own];
    both.sort();
    assert_eq!(scary, both);
    // What people have stays with the film it left.
    let listed: Vec<Uuid> = sqlx::query_scalar("SELECT work_id FROM work_states WHERE listed IS NOT NULL")
        .fetch_all(f.db.read())
        .await
        .unwrap();
    assert_eq!(listed, [wish]);
}

#[tokio::test]
async fn a_match_chosen_by_hand_that_joins_a_film_leaves_both_their_own_labels() {
    let f = fixture().await;
    let (wish, copy) = f.close_call().await;
    let upon = f.add("Wish Upon.mkv", film("Wish Upon", 2017, Some("2"))).await;
    f.label(upon, &["Teens"]).await;
    assert_eq!(f.choose(wish, copy, "2").await, Written::Merged { into: upon });
    assert_eq!(f.labels(upon).await, ["Teens"]);
    assert_eq!(f.labels(wish).await, ["Scary", "Family"]);
}

/// A title kept with no copy here (asked for, or in someone's list) has the
/// file as its first, as one of its own would.
#[tokio::test]
async fn a_match_chosen_by_hand_that_joins_a_film_without_a_copy_keeps_its_labels() {
    let f = fixture().await;
    let (wish, copy) = f.close_call().await;
    f.sql(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (x'000000000000000000000000000000aa', 'movie', x'000000000000000000000000000000aa', 'en', 'Wish Upon',
                 'wish upon', 'provider', 0);
         INSERT INTO work_ids (provider, kind, value, work_id)
         VALUES ('tmdb', 'movie', '2', x'000000000000000000000000000000aa')",
    )
    .await;
    let upon = Uuid::from_u128(0xaa);
    f.label(upon, &["Teens"]).await;
    assert_eq!(f.choose(wish, copy, "2").await, Written::Merged { into: upon });
    assert_eq!(f.labels(upon).await, ["Teens", "Scary", "Family"], "its own first");
}

#[tokio::test]
async fn copies_a_move_puts_on_a_film_without_one_keep_their_labels() {
    let f = fixture().await;
    let (wish, copy) = f.close_call().await;
    let upon = f.add("Gone.mkv", film("Wish Upon", 2017, Some("2"))).await;
    f.sql("DELETE FROM copies WHERE work_id = (SELECT work_id FROM work_ids WHERE value = '2')").await;
    let revision = f.catalog.work_revision(wish).await.unwrap().unwrap();
    let mut tx = f.db.write().await.unwrap();
    let ids = [("tmdb".to_owned(), "2".to_owned())];
    let put = f.catalog.put_match(&mut tx, wish, revision, Some(&[copy]), &ids).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(put, MatchPut::On(upon));
    assert_eq!(f.labels(upon).await, ["Scary", "Family"]);
}

#[tokio::test]
async fn a_file_renamed_to_another_film_keeps_its_labels_and_its_date() {
    let f = fixture().await;
    let alien = f.add("Alien.mkv", film("Alien", 1979, None)).await;
    f.label(alien, &["Scary"]).await;
    f.clock.advance(Duration::from_secs(60));
    let aliens = f.rename("Alien.mkv", "Aliens.mkv", film("Aliens", 1986, None)).await;
    assert_ne!(aliens, alien);
    assert_eq!(f.labels(aliens).await, ["Scary"]);
    assert_eq!(f.added(aliens).await, Some(NOW));
}

/// The second disc joins an existing copy. Only its old scanned copy
/// loses the file, even if another copy also uses it.
#[tokio::test]
async fn regrouping_a_disc_preserves_other_uses_of_the_file() {
    let f = fixture().await;
    f.add("Film cd1.mkv", film("Film", 1995, None)).await;
    let kept = f.copy("Film cd1.mkv").await.0;
    f.add("Other.mkv", film("Other", 1996, None)).await;
    f.sql(
        "INSERT INTO copies (id, work_id, origin, added, seq)
         SELECT f.id, c.work_id, 'downloaded', 0, 0
         FROM files f JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id
         WHERE f.path = 'Other.mkv';
         INSERT INTO copy_parts (copy_id, position, file_id) SELECT id, 0, id FROM files WHERE path = 'Other.mkv'",
    )
    .await;
    let other = f.file("Other.mkv").await;
    let parts = [("Film cd1.mkv", Some("Film cd1.mkv")), ("Film cd2.mkv", Some("Other.mkv"))];
    f.place(&[(&parts, film("Film", 1995, None))]).await;
    let uses: Vec<(Uuid, i64, Uuid)> =
        sqlx::query_as("SELECT copy_id, position, file_id FROM copy_parts ORDER BY position")
            .fetch_all(f.db.read())
            .await
            .unwrap();
    assert_eq!(uses, [(other, 0, other), (kept, 1, f.file("Film cd1.mkv").await), (kept, 2, other)]);
}

#[tokio::test]
async fn a_disc_that_leaves_its_stack_for_a_film_of_its_own_keeps_its_labels_and_its_date() {
    let f = fixture().await;
    f.place(&[(&[("Alien cd1.avi", None), ("Alien cd2.avi", None)], film("Alien", 1979, None))]).await;
    let alien = f.work("Alien cd1.avi").await;
    f.label(alien, &["Scary"]).await;
    f.clock.advance(Duration::from_secs(60));
    // The disc that stays takes the copy first, as a scan has it.
    f.place(&[
        (&[("Alien cd1.avi", Some("Alien cd1.avi"))], film("Alien", 1979, None)),
        (&[("Aliens.avi", Some("Alien cd2.avi"))], film("Aliens", 1986, None)),
    ])
    .await;
    let aliens = f.work("Aliens.avi").await;
    assert_eq!(f.work("Alien cd1.avi").await, alien);
    assert_ne!(aliens, alien);
    assert_eq!(f.labels(aliens).await, ["Scary"]);
    assert_eq!(f.added(aliens).await, Some(NOW));
    // Renamed with a new disc beside it.
    f.place(&[(&[("Ronin cd1.avi", Some("Aliens.avi")), ("Ronin cd2.avi", None)], film("Ronin", 1998, None))]).await;
    assert_eq!(f.labels(f.work("Ronin cd2.avi").await).await, ["Scary"]);
}

/// A disc that's missing, and held, goes with its copy.
#[tokio::test]
async fn a_stack_renamed_without_a_missing_disc_keeps_its_labels() {
    let f = fixture().await;
    let discs = [("Alien cd1.avi", None), ("Alien cd2.avi", None), ("Alien cd3.avi", None)];
    f.place(&[(&discs, film("Alien", 1979, None))]).await;
    f.label(f.work("Alien cd1.avi").await, &["Scary"]).await;
    f.catalog.set_holding(LIBRARY, true).await.unwrap();
    f.catalog.files_missing(&[f.file("Alien cd3.avi").await]).await.unwrap();
    let discs = [("Aliens cd1.avi", Some("Alien cd1.avi")), ("Aliens cd2.avi", Some("Alien cd2.avi"))];
    f.place(&[(&discs, film("Aliens", 1986, None))]).await;
    let aliens = f.work("Aliens cd1.avi").await;
    assert_eq!(f.work("Alien cd3.avi").await, aliens);
    assert_eq!(f.labels(aliens).await, ["Scary"]);
}

/// The copy goes to the first film a stack's discs are renamed to, which
/// has labels of its own; the second keeps those of the film both left.
#[tokio::test]
async fn a_disc_keeps_the_labels_it_had_before_its_copy_went_elsewhere() {
    let f = fixture().await;
    f.place(&[(&[("Alien cd1.avi", None), ("Alien cd2.avi", None)], film("Alien", 1979, None))]).await;
    let ronin = f.add("Ronin.mkv", film("Ronin", 1998, Some("8"))).await;
    f.label(f.work("Alien cd1.avi").await, &["Scary"]).await;
    f.label(ronin, &["Teens"]).await;
    f.place(&[
        (&[("Ronin a.avi", Some("Alien cd1.avi"))], film("Ronin", 1998, Some("8"))),
        (&[("Aliens.avi", Some("Alien cd2.avi"))], film("Aliens", 1986, None)),
    ])
    .await;
    assert_eq!(f.work("Ronin a.avi").await, ronin);
    assert_eq!(f.labels(ronin).await, ["Teens"]);
    assert_eq!(f.labels(f.work("Aliens.avi").await).await, ["Scary"]);
}

/// Files of two films that become one new film's bring both films' labels.
#[tokio::test]
async fn files_of_two_films_renamed_to_a_new_one_keep_the_labels_of_both() {
    let f = fixture().await;
    f.add("Alien.mkv", film("Alien", 1979, None)).await;
    let heat = f.add("Heat.mkv", film("Heat", 1995, None)).await;
    f.label(heat, &["Scary"]).await;
    f.place(&[
        (&[("Ronin.mkv", Some("Alien.mkv"))], film("Ronin", 1998, None)),
        (&[("Ronin 4k.mkv", Some("Heat.mkv"))], film("Ronin", 1998, None)),
    ])
    .await;
    let ronin = f.work("Ronin.mkv").await;
    assert_eq!(f.work("Ronin 4k.mkv").await, ronin);
    assert_eq!(f.labels(ronin).await, ["Scary"]);
}

/// A film whose only file is gone has none of its own, though the file's
/// record is kept a day.
#[tokio::test]
async fn a_file_renamed_in_the_place_of_a_gone_one_keeps_its_labels() {
    let f = fixture().await;
    let alien = f.add("Alien.mkv", film("Alien", 1979, None)).await;
    f.label(alien, &["Scary"]).await;
    let aliens = f.add("Aliens.mkv", film("Aliens", 1986, Some("679"))).await;
    f.catalog.files_missing(&[f.file("Aliens.mkv").await]).await.unwrap();
    assert_eq!(f.rename("Alien.mkv", "Aliens 4k.mkv", film("Aliens", 1986, Some("679"))).await, aliens);
    assert_eq!(f.labels(aliens).await, ["Scary"]);
}

/// The date shown is the one that's kept; the copy itself is new to its
/// title, which some things wait for.
#[tokio::test]
async fn a_file_renamed_keeps_a_date_brought_from_elsewhere() {
    let f = fixture().await;
    let alien = f.add("Alien.mkv", film("Alien", 1979, None)).await;
    let mut tx = f.db.write().await.unwrap();
    f.catalog.bring_dates_added(&mut tx, LIBRARY, &[(alien, NOW - DAY)]).await.unwrap();
    tx.commit().await.unwrap();
    f.clock.advance(Duration::from_secs(60));
    let aliens = f.rename("Alien.mkv", "Aliens.mkv", film("Aliens", 1986, None)).await;
    assert_eq!(f.added(aliens).await, Some(NOW - DAY));
    let came: i64 = sqlx::query_scalar("SELECT added FROM copies WHERE work_id = ?1")
        .bind(aliens)
        .fetch_one(f.db.read())
        .await
        .unwrap();
    assert_eq!(came, NOW + 60_000);

    // A film with a copy of its own keeps its date.
    let ronin = f.add("Ronin.mkv", film("Ronin", 1998, Some("8"))).await;
    f.rename("Aliens.mkv", "Ronin 4k.mkv", film("Ronin", 1998, Some("8"))).await;
    assert_eq!(f.added(ronin).await, Some(NOW + 60_000));
}

#[tokio::test]
async fn an_episode_moved_to_a_show_of_its_own_keeps_its_shows_and_its_own_labels() {
    let f = fixture().await;
    let first = f.labeled_show().await;
    f.clock.advance(Duration::from_secs(60));
    let moved = f.rename("Lost/1.mkv", "Found/1.mkv", episode("Found", Some("2"), &[1, 2])).await;
    assert_ne!(moved, first);
    assert_eq!(f.labels_up(moved).await, [["Scary"], ["Dull"], ["One"]]);
    let second = f.sibling(moved, 2).await;
    assert_eq!(f.labels(second).await, ["Two"], "the double episode's second");
    assert_eq!((f.added(moved).await, f.added(second).await), (Some(NOW), Some(NOW)));

    // The next one joins a show with copies of its own, whose labels are
    // its own by then.
    let found = f.above(moved).await.0;
    f.label(found, &["Teens"]).await;
    f.label(f.work("Lost/3.mkv").await, &["Three"]).await;
    let third = f.rename("Lost/3.mkv", "Found/3.mkv", episode("Found", Some("2"), &[3])).await;
    assert_eq!(f.labels_up(third).await, [["Teens"], ["Dull"], ["Three"]]);
}

/// An episode taken out of a file's name doesn't label those still in it;
/// one put in it takes the file's.
#[tokio::test]
async fn a_double_episodes_labels_stay_with_their_own_episodes() {
    let f = fixture().await;
    let first = f.add("Lost/1-3.mkv", episode("Lost", None, &[1, 2, 3])).await;
    f.label(first, &["One"]).await;
    f.label(f.sibling(first, 2).await, &["Two"]).await;
    let name = episode("Lost", None, &[1, 3]);
    assert_eq!(f.rename("Lost/1-3.mkv", "Lost/1+3.mkv", name).await, first);
    assert_eq!(f.labels(f.sibling(first, 3).await).await, Vec::<String>::new());
    let name = episode("Lost", None, &[1, 3, 4]);
    assert_eq!(f.rename("Lost/1+3.mkv", "Lost/1+3+4.mkv", name).await, first);
    assert_eq!(f.labels(f.sibling(first, 4).await).await, ["One"]);
}

/// A stack's discs are all the file's: none is the added episode's own.
#[tokio::test]
async fn an_episode_added_to_a_stacks_name_takes_its_labels() {
    let f = fixture().await;
    f.place(&[(&[("Lost/1 pt1.mkv", None), ("Lost/1 pt2.mkv", None)], episode("Lost", None, &[1]))]).await;
    let first = f.work("Lost/1 pt1.mkv").await;
    f.label(first, &["One"]).await;
    let discs = [("Lost/1+2 pt1.mkv", Some("Lost/1 pt1.mkv")), ("Lost/1+2 pt2.mkv", Some("Lost/1 pt2.mkv"))];
    f.place(&[(&discs, episode("Lost", None, &[1, 2]))]).await;
    assert_eq!(f.labels(f.sibling(first, 2).await).await, ["One"]);
}

/// An episode added to a file's name isn't the file's own before the scan's
/// other files are in, whichever is first.
#[tokio::test]
async fn an_episode_named_by_two_files_in_one_scan_takes_the_labels_of_both() {
    let f = fixture().await;
    let first = f.add("Lost/1.mkv", episode("Lost", Some("1"), &[1])).await;
    let other = f.add("Other/9.mkv", episode("Other", Some("2"), &[9])).await;
    f.label(first, &["One"]).await;
    f.label(other, &["Scary"]).await;
    f.place(&[
        (&[("Lost/1+2.mkv", Some("Lost/1.mkv"))], episode("Lost", Some("1"), &[1, 2])),
        (&[("Lost/2.mkv", Some("Other/9.mkv"))], episode("Lost", Some("1"), &[2])),
    ])
    .await;
    assert_eq!(f.work("Lost/1+2.mkv").await, first);
    assert_eq!(f.labels(f.work("Lost/2.mkv").await).await, ["One", "Scary"]);
    assert_eq!(f.labels(first).await, ["One"]);
}

/// Within a show only the episode's own go with it: another season is
/// labeled for itself.
#[tokio::test]
async fn an_episode_renumbered_keeps_its_own_labels_alone() {
    let f = fixture().await;
    let first = f.add("Lost/1.mkv", episode("Lost", None, &[1])).await;
    let season = f.above(first).await.1;
    f.label(season, &["Dull"]).await;
    f.label(first, &["Scary"]).await;
    let mut other = episode("Lost", None, &[4]);
    other.episode.as_mut().unwrap().season = Some(2);
    let fourth = f.rename("Lost/1.mkv", "Lost/2x04.mkv", other).await;
    assert_ne!(fourth, first);
    assert_eq!(f.labels_up(fourth).await, [vec![], vec![], vec!["Scary".to_owned()]]);
}

#[tokio::test]
async fn a_film_split_off_by_its_nfo_keeps_its_labels() {
    let f = fixture().await;
    let heat = f.add("Heat.mkv", film("Heat", 1995, Some("949"))).await;
    f.add("Heat 4k.mkv", film("Heat", 1995, Some("949"))).await;
    f.label(heat, &["Scary"]).await;
    let nfo_4k = nfo("Heat 4k.nfo", "31672", "Heat");
    f.catalog.set_nfo(f.file("Heat 4k.mkv").await, Some(&nfo_4k), None, &named, &mut Moves::default()).await.unwrap();
    let own = f.work("Heat 4k.mkv").await;
    assert_ne!(own, heat);
    assert_eq!(f.labels(own).await, ["Scary"]);
    assert_eq!(f.labels(heat).await, ["Scary"]);

    // Its only copy, with a date a move brought.
    let mut tx = f.db.write().await.unwrap();
    f.catalog.bring_dates_added(&mut tx, LIBRARY, &[(own, NOW - DAY)]).await.unwrap();
    tx.commit().await.unwrap();
    let nfo_4k = nfo("Heat 4k.nfo", "8", "Ronin");
    f.catalog.set_nfo(f.file("Heat 4k.mkv").await, Some(&nfo_4k), None, &named, &mut Moves::default()).await.unwrap();
    let ronin = f.work("Heat 4k.mkv").await;
    assert_ne!(ronin, own);
    assert_eq!((f.labels(ronin).await, f.added(ronin).await), (vec!["Scary".to_owned()], Some(NOW - DAY)));
}

#[tokio::test]
async fn a_show_split_off_by_its_nfo_keeps_its_labels() {
    let f = fixture().await;
    let first = f.labeled_show().await;
    let nfo = nfo("Lost/tvshow.nfo", "2", "Found");
    f.catalog.set_nfo(f.file("Lost/1.mkv").await, Some(&nfo), None, &named, &mut Moves::default()).await.unwrap();
    let moved = f.work("Lost/1.mkv").await;
    assert_ne!(moved, first);
    assert_eq!(f.labels_up(moved).await, [["Scary"], ["Dull"], ["One"]]);
    let second = f.sibling(moved, 2).await;
    assert_eq!(f.labels(second).await, ["Two"], "the double episode's second");
    assert_eq!((f.added(moved).await, f.added(second).await), (Some(NOW), Some(NOW)));
}

/// Its labels came with it to the title it leaves again in the same scan.
#[tokio::test]
async fn a_file_renamed_and_moved_on_by_its_nfo_keeps_its_labels() {
    let f = fixture().await;
    let alien = f.add("Alien.mkv", film("Alien", 1979, None)).await;
    f.label(alien, &["Scary"]).await;
    let mut moves = f.place(&[(&[("Aliens.mkv", Some("Alien.mkv"))], film("Aliens", 1986, Some("1")))]).await;
    let aliens = f.work("Aliens.mkv").await;
    let nfo = nfo("Aliens.nfo", "679", "Aliens");
    f.catalog.set_nfo(f.file("Aliens.mkv").await, Some(&nfo), None, &named, &mut moves).await.unwrap();
    let last = f.work("Aliens.mkv").await;
    assert_ne!(last, aliens);
    assert_eq!(f.labels(last).await, ["Scary"]);
}

/// The show its NFO names has an episode new in the same scan, placed first.
#[tokio::test]
async fn a_show_split_off_by_its_nfo_beside_a_new_episode_keeps_its_labels() {
    let f = fixture().await;
    f.labeled_show().await;
    f.add("Lost/4.mkv", episode("Found", Some("2"), &[4])).await;
    let mut moves = Moves::default();
    moves.files.insert(f.file("Lost/4.mkv").await);
    let nfo = nfo("Lost/tvshow.nfo", "2", "Found");
    f.catalog.set_nfo(f.file("Lost/1.mkv").await, Some(&nfo), None, &named, &mut moves).await.unwrap();
    assert_eq!(f.labels_up(f.work("Lost/4.mkv").await).await, [vec!["Scary"], vec!["Dull"], vec![]]);
}

/// Its folder's show has it whatever case the folder is in, though its name
/// gives another title; a folder whose name only begins the same is another
/// show's, and a `%` or `_` in one stands for itself.
#[tokio::test]
async fn a_new_episode_joins_the_show_in_its_folder_in_any_case() {
    let f = fixture().await;
    let add = async |title: &str, folder: &str, number: i64| {
        let mut guess = episode(title, None, &[number]);
        guess.episode.as_mut().unwrap().show_folder = folder.into();
        let work = f.add(&format!("{folder}/{number}.mkv"), guess).await;
        f.above(work).await.0
    };
    // Each with more files than The Wire, so one taken for its folder would
    // have the new episode.
    let mut others = Vec::new();
    for folder in ["The Wire 2", "The Wire!", "The Wire0", "The Wires", "The_Wire", "The%"] {
        let show = add(folder, folder, 1).await;
        assert!(!others.contains(&show), "{folder}");
        assert_eq!(add(&format!("{folder}, again"), folder, 2).await, show, "{folder}");
        others.push(show);
    }
    let wire = add("The Wire", "The Wire", 1).await;
    assert!(!others.contains(&wire));
    assert_eq!(add("Wire", "THE wire", 2).await, wire);
    for folder in ["The%ire", "___ Wire"] {
        assert_ne!(add(folder, folder, 1).await, wire, "{folder}");
    }
}

/// A different name, but the same bytes as a film already on the server.
#[tokio::test]
async fn a_new_copy_joins_by_fingerprint_with_its_own_edition_and_change_number() {
    let f = fixture().await;
    let heat = f.add("Heat.mkv", film("Heat", 1995, None)).await;
    let file = GroupFile::New(FileFacts { path: "Other.mkv".into(), ..facts("Heat.mkv") });
    let group = Group {
        parts: vec![GroupPart { file, position: 0 }],
        guess: Guess { edition: Some("Final Cut".into()), ..film("Other", 2001, None) },
        stack: false,
        also: Vec::new(),
    };
    f.catalog.regroup(LIBRARY, &[group], &[], &mut Moves::default()).await.unwrap();
    let (copy, work) = f.copy("Other.mkv").await;
    assert_eq!(work, heat);
    assert_ne!(copy, f.copy("Heat.mkv").await.0);
    let row: (String, String, i64, i64) = sqlx::query_as(
        "SELECT c.edition, c.edition_key, c.seq, f.change_seq FROM copies c
         JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id WHERE c.id = ?1",
    )
    .bind(copy)
    .fetch_one(f.db.read())
    .await
    .unwrap();
    assert_eq!((row.0.as_str(), row.1), ("Final Cut", catalog::edition_key(Some("Final Cut"))));
    assert_eq!(row.2, row.3);
}

/// A new film joins the one of its title and year, in any case; never one of
/// another year or none, nor a show or an episode of the same title.
#[tokio::test]
async fn a_new_film_joins_the_one_of_its_title_and_year_in_any_case() {
    let f = fixture().await;
    let no_year = || Guess { year: None, ..film("Heat", 0, None) };
    let mut named = episode("Heat", None, &[1]);
    named.episode.as_mut().unwrap().title = Some("Heat".into());
    let in_show = f.add("Heat/1.mkv", named).await;
    let show = f.above(in_show).await.0;
    let older = f.add("Heat (1986).mkv", film("Heat", 1986, None)).await;
    let heat = f.add("Heat (1995).mkv", film("Heat", 1995, None)).await;
    let undated = f.add("Heat.mkv", no_year()).await;
    assert_eq!(HashSet::from([in_show, show, older, heat, undated]).len(), 5, "each its own");
    assert_eq!(f.add("HEAT 1995.mkv", film("HEAT", 1995, None)).await, heat);
    assert_eq!(f.add("Heat, again.mkv", no_year()).await, undated);
}

/// An episode in no folder of its show joins the one its name gives, in any
/// case; never a film or an episode of the same title.
#[tokio::test]
async fn a_new_episode_in_no_folder_joins_the_show_of_its_title_in_any_case() {
    let f = fixture().await;
    let loose = |title: &str, number: i64| {
        let mut guess = episode(title, None, &[number]);
        let place = guess.episode.as_mut().unwrap();
        place.show_folder = String::new();
        place.title = Some("Andor".into());
        guess
    };
    let film = f.add("Andor.mkv", Guess { year: None, ..film("Andor", 0, None) }).await;
    let first = f.add("Andor 1.mkv", loose("Andor", 1)).await;
    let andor = f.above(first).await.0;
    assert_ne!(andor, film);
    let second = f.add("ANDOR 2.mkv", loose("ANDOR", 2)).await;
    assert_eq!(f.above(second).await.0, andor);
    let other = f.add("Andora 1.mkv", loose("Andora", 1)).await;
    assert_ne!(f.above(other).await.0, andor);
}

/// Nor does either join the title of the same name in another library, by its
/// name alone: ids and the same contents join titles in any.
#[tokio::test]
async fn a_name_alone_never_joins_a_title_in_another_library() {
    let f = fixture().await;
    f.sql(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (x'00000000000000000000000000000009', 'Other', 'movies', 2, 'en', 'US', 0, 0);
         INSERT INTO locations (id, library_id, connection_id, root, position)
         VALUES (x'00000000000000000000000000000009', x'00000000000000000000000000000009',
                 x'00000000000000000000000000000001', '/other', 1)",
    )
    .await;
    let mut loose = episode("Andor", None, &[1]);
    loose.episode.as_mut().unwrap().show_folder = String::new();
    let heat = f.add("Heat.mkv", film("Heat", 1995, None)).await;
    let andor = f.above(f.add("Andor.mkv", loose.clone()).await).await.0;
    let group = |path: &str, guess: Guess| Group {
        parts: vec![GroupPart { file: GroupFile::New(facts(path)), position: 0 }],
        guess,
        stack: false,
        also: Vec::new(),
    };
    let others = [group("Other Heat.mkv", film("Heat", 1995, None)), group("Other Andor.mkv", loose)];
    f.catalog.regroup(Uuid::from_u128(9), &others, &[], &mut Moves::default()).await.unwrap();
    assert_ne!(f.work("Other Heat.mkv").await, heat);
    assert_ne!(f.above(f.work("Other Andor.mkv").await).await.0, andor);
}

#[tokio::test]
async fn a_movies_nfo_replaces_provider_cast_but_keeps_crew_owner_credits_and_labels() {
    let f = fixture().await;
    let work = f.add("Alpha.mkv", film("Alpha", 2025, None)).await;
    let file = f.file("Alpha.mkv").await;
    f.label(work, &["Private"]).await;
    let credit = |name: &str, role: &str| catalog::NewCredit {
        person: name.into(),
        name: name.into(),
        role: role.into(),
        character: None,
        order: 0,
        photo_url: None,
    };
    let refresh = async |director: &str, rematch| {
        let found = Metadata {
            title: "Alpha".into(),
            ids: vec![("tmdb".into(), "12345".into())],
            credits: vec![credit("Actor", "cast"), credit(director, "director"), credit("Manual", "cast")],
            ..Metadata::default()
        };
        let rev = f.catalog.work_revision(work).await.unwrap().unwrap();
        assert_eq!(f.catalog.write_metadata(work, rev, "tmdb", &found, rematch).await.unwrap(), Written::Matched);
    };
    refresh("Director", true).await;
    let provider = f.catalog.credits(work).await.unwrap()[0].person;
    f.sql("UPDATE credits SET source = 'owner' WHERE person_id IN (SELECT id FROM people WHERE name = 'Manual')").await;
    let sidecar = NfoSidecar { path: "Alpha.nfo".into(), ..NfoSidecar::default() };
    let put = async |locked| {
        let fields = catalog::LocalFields {
            cast: vec![("Actor".into(), "Lead".into())],
            tags: vec!["Sample".into()],
            locked,
            ..catalog::LocalFields::default()
        };
        let sidecar = NfoSidecar { locked, ..sidecar.clone() };
        f.catalog.set_nfo(file, Some(&sidecar), Some(&fields), &named, &mut Moves::default()).await.unwrap();
    };
    put(true).await;
    refresh("Blocked", false).await;
    let credits = f.catalog.credits(work).await.unwrap();
    assert_eq!(credits.len(), 3);
    assert_eq!(credits[0].character, "Lead");
    assert_ne!(credits[0].person, provider, "a name alone cannot identify the provider's actor");
    assert_eq!(credits[1].name, "Manual");
    assert_eq!(credits[2].name, "Director");
    put(false).await;
    refresh("New director", false).await;
    let updated = f.catalog.credits(work).await.unwrap();
    assert_eq!(&updated[..2], &credits[..2]);
    assert_eq!(updated[2].name, "New director");
    assert_eq!(f.catalog.work_facts(&[work]).await.unwrap()[&work].tags, ["Sample"]);
    f.catalog.set_nfo(file, None, None, &named, &mut Moves::default()).await.unwrap();
    assert!(f.catalog.work_facts(&[work]).await.unwrap()[&work].tags.is_empty());
    assert_eq!(f.labels(work).await, ["Private"]);
    refresh("New director", false).await;
    let restored = f.catalog.credits(work).await.unwrap();
    assert_eq!(restored.len(), 3);
    assert_eq!(restored[0].person, provider);
    assert_eq!(restored[1].name, "Manual");
}
