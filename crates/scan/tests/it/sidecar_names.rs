//! Files that go together though their names are written differently
//! (scanning.md#paths): in another case, or with an accent apart from its
//! letter, as a Mac may write it.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use uuid::Uuid;

use crate::scan::{OLD, Setup, png, setup};

/// "Amélie" with its accent and letter as one character, and as two.
const ONE: &str = "Am\u{e9}lie";
const TWO: &str = "Ame\u{301}lie";

const NFO: &str = "<movie><title>Amelie from Montmartre</title><year>2001</year></movie>";

impl Setup {
    /// The files of each video, by path: its NFO, pictures and subtitles.
    async fn sidecars(&self) -> Vec<(String, Vec<String>)> {
        let files = self.catalog.location_files(self.location).await.unwrap();
        let mut found: Vec<(String, Vec<String>)> = files
            .into_iter()
            .map(|file| {
                let nfo = file.nfo.map(|nfo| nfo.path);
                let pictures = file.artwork.into_iter().map(|picture| picture.path);
                let subtitles = file.subtitles.into_iter().map(|subtitle| subtitle.path);
                (file.path, nfo.into_iter().chain(pictures).chain(subtitles).collect())
            })
            .collect();
        found.sort();
        found
    }

    /// The paths of each copy's files.
    async fn stacks(&self) -> Vec<Vec<String>> {
        let mut copies: BTreeMap<Option<Uuid>, Vec<String>> = BTreeMap::new();
        for file in self.catalog.location_files(self.location).await.unwrap() {
            copies.entry(file.copy).or_default().push(file.path);
        }
        copies.values_mut().for_each(|paths| paths.sort());
        let mut stacks: Vec<_> = copies.into_values().collect();
        stacks.sort();
        stacks
    }

    /// Whether the library's disk keeps two names apart that differ only
    /// in case.
    fn tells_case_apart(&self) -> bool {
        self.text("a case", "", OLD);
        !self.media.path().join("A CASE").exists()
    }
}

#[tokio::test]
async fn a_listing_keeps_files_and_sidecars_across_chunks() {
    let s = setup().await;
    let mut expected = Vec::new();
    for n in 0..130 {
        let movie = format!("Film {n} (2001)/Film {n} (2001).mkv");
        let subtitle = format!("Film {n} (2001)/FILM {n} (2001).en.srt");
        s.file(&movie, 1_000 + n);
        s.file(&subtitle, 100);
        expected.push((movie, vec![subtitle]));
    }
    s.file("Private/Secret (2001).mkv", 10_000);
    s.file("Private/.ignore", 0);
    let scanned = s.scan().await;
    assert_eq!((scanned.added, scanned.subtitles), (130, 130));
    expected.sort();
    assert_eq!(s.sidecars().await, expected);
    assert_eq!(s.scan().await, scan::Scanned::default());
}

#[tokio::test]
async fn an_accented_name_takes_its_sidecars_however_its_written() {
    for (video, beside) in [(ONE, TWO), (TWO, ONE)] {
        let s = setup().await;
        s.file(&format!("Films/{video}.mkv"), 300_000);
        s.text(&format!("Films/{beside}.nfo"), NFO, OLD);
        s.picture(&format!("Films/{beside}-poster.jpg"), &png(1000, 1500));
        s.text(&format!("Films/{beside}.en.srt"), "", OLD);
        s.scan().await;
        assert_eq!(s.works().await, ["Amelie from Montmartre (2001): 1/1"], "{video:?}");
        let its = [".nfo", "-poster.jpg", ".en.srt"].map(|end| format!("Films/{beside}{end}"));
        assert_eq!(s.sidecars().await, [(format!("Films/{video}.mkv"), its.to_vec())]);
        let files = s.catalog.location_files(s.location).await.unwrap();
        let language = &files[0].subtitles[0].language;
        assert_eq!(language.as_deref(), Some("en"), "what follows the name is read");
    }
}

#[tokio::test]
async fn a_stack_takes_its_sidecars_however_their_accents_are_written() {
    for (discs, beside) in [([ONE, ONE], TWO), ([TWO, TWO], ONE), ([ONE, TWO], TWO)] {
        let s = setup().await;
        for (disc, name) in (1..).zip(discs) {
            s.file(&format!("Films/{name} - cd{disc}.avi"), 70_000 + disc);
        }
        s.text(&format!("Films/{beside}.nfo"), NFO, OLD);
        s.picture(&format!("Films/{beside}-poster.jpg"), &png(1000, 1500));
        s.scan().await;
        let its = vec![format!("Films/{beside}.nfo"), format!("Films/{beside}-poster.jpg")];
        let found: Vec<_> = s.sidecars().await.into_iter().map(|(_, its)| its).collect();
        assert_eq!(found, [its.clone(), its], "{discs:?}");
    }
}

/// Discs are grouped by their accents as they're written: a stray disc
/// written the other way takes none from a stack, nor one that comes later.
#[tokio::test]
async fn a_stray_disc_written_another_way_leaves_a_stack_whole() {
    let disc = |name: &str, end: &str| format!("Films/{name} - {end}.avi");
    for (stacked, stray) in [(ONE, TWO), (TWO, ONE)] {
        for at_once in [true, false] {
            let s = setup().await;
            let stray = disc(stray, "disc 1");
            let mut stack = vec![disc(stacked, "cd1"), disc(stacked, "cd2")];
            stack.iter().zip(70_000..).for_each(|(path, size)| s.file(path, size));
            if !at_once {
                s.scan().await;
            }
            s.file(&stray, 80_000);
            s.scan().await;
            assert_eq!(s.stacks().await, sorted([stack.clone(), vec![stray.clone()]]), "{stacked:?}, {at_once}");

            stack.push(disc(stacked, "cd3"));
            s.file(&stack[2], 90_000);
            s.scan().await;
            assert_eq!(s.stacks().await, sorted([stack, vec![stray]]), "a third, {stacked:?}, {at_once}");
        }
    }
}

fn sorted(mut stacks: [Vec<String>; 2]) -> [Vec<String>; 2] {
    stacks.sort();
    stacks
}

/// A library scanned before Greek's two small sigmas were alike has the
/// edition in the film's title. It stays as it is until its files change;
/// then the edition is read, and people's places in it go along.
#[tokio::test]
async fn an_edition_read_now_keeps_the_places_made_before() {
    let s = setup().await;
    s.file("Οδυσσευς/ΟΔΥΣΣΕΥΣ Uncut.mkv", 300_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Οδυσσευς: 1/1"]);
    let edition = async || -> (Uuid, Uuid, Option<String>, String) {
        sqlx::query_as("SELECT id, work_id, edition, edition_key FROM copies").fetch_one(s.db.read()).await.unwrap()
    };
    let (copy, work, name, uncut) = edition().await;
    assert_eq!(name.as_deref(), Some("Uncut"));

    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET edition = NULL, edition_key = ''").execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE works SET title = 'ΟΔΥΣΣΕΥΣ Uncut'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let people = [Uuid::from_u128(1), Uuid::from_u128(2)];
    for (n, profile) in people.into_iter().enumerate() {
        let played = catalog::PlayedTo {
            profile,
            work,
            copy,
            edition_key: String::new(),
            position: 120_000 + i64::try_from(n).unwrap(),
            duration: Some(600_000),
            credits: None,
        };
        s.catalog.played_to(&played).await.unwrap();
    }

    assert_eq!(s.scan().await, scan::Scanned::default(), "nothing changed");
    assert_eq!(edition().await, (copy, work, None, String::new()));

    s.text("Οδυσσευς/ΟΔΥΣΣΕΥΣ Uncut.nfo", "<movie><title>Ulysses</title><year>1954</year></movie>", OLD);
    s.scan().await;
    assert_eq!(edition().await, (copy, work, Some("Uncut".to_owned()), uncut.clone()));
    for (n, profile) in people.into_iter().enumerate() {
        let place = s.catalog.progress(profile, work, &uncut).await.unwrap();
        assert_eq!(place.map(|p| p.position), Some(120_000 + i64::try_from(n).unwrap()));
    }
}

/// Only where the disk can hold both, as Linux's can.
#[tokio::test]
async fn folders_that_differ_only_in_case_keep_their_sidecars_apart() {
    let s = setup().await;
    if !s.tells_case_apart() {
        return;
    }
    s.file("Films/IT/IT.mkv", 300_000);
    s.file("Films/It/It.mkv", 200_000);
    s.text("Films/It/It.nfo", "<movie><title>It</title><year>2017</year></movie>", OLD);
    s.picture("Films/It/poster.jpg", &png(1000, 1500));
    s.scan().await;
    let its = vec!["Films/It/It.nfo".to_owned(), "Films/It/poster.jpg".to_owned()];
    assert_eq!(s.sidecars().await, [("Films/IT/IT.mkv".to_owned(), vec![]), ("Films/It/It.mkv".to_owned(), its)]);
}

/// Only where the disk can hold both, as Linux's can.
#[tokio::test]
async fn a_stack_takes_the_sidecars_in_its_own_case() {
    let s = setup().await;
    if !s.tells_case_apart() {
        return;
    }
    let discs = ["Films/Heat - cd1.avi", "Films/Heat - cd2.avi"];
    s.file(discs[0], 70_000);
    s.file(discs[1], 80_000);
    for name in ["HEAT", "Heat"] {
        s.text(&format!("Films/{name}.nfo"), &format!("<movie><title>{name}</title></movie>"), OLD);
        s.picture(&format!("Films/{name}-poster.jpg"), &png(1000, 1500));
    }
    s.scan().await;
    let its = vec!["Films/Heat.nfo".to_owned(), "Films/Heat-poster.jpg".to_owned()];
    assert_eq!(s.sidecars().await, discs.map(|disc| (disc.to_owned(), its.clone())));
    assert_eq!(s.works().await, ["Heat: 1/1"]);
}
