//! Films whose names differ only in capitals, in letters that SQLite's
//! `NOCASE` doesn't fold (catalog.md#grouping-files-into-copies).

#![allow(clippy::unwrap_used)]

use uuid::Uuid;

use crate::scan::{Setup, setup};

const PERSON: Uuid = Uuid::from_u128(1);

impl Setup {
    /// The file at `path`'s copy, its work and its edition's key.
    async fn copy_of(&self, path: &str) -> (Uuid, Uuid, String) {
        sqlx::query_as(
            "SELECT c.id, c.work_id, c.edition_key FROM files f JOIN copy_parts p ON p.file_id = f.id
             JOIN copies c ON c.id = p.copy_id WHERE f.path = ?1",
        )
        .bind(path)
        .fetch_one(self.db.read())
        .await
        .unwrap()
    }

    /// Has someone play the file at `path` to `position`.
    async fn play(&self, path: &str, position: i64) {
        let (copy, work, edition_key) = self.copy_of(path).await;
        let duration = Some(600_000);
        let played = catalog::PlayedTo { profile: PERSON, work, copy, edition_key, position, duration, credits: None };
        self.catalog.played_to(&played).await.unwrap();
    }

    /// Where they are in the edition the file at `path` is.
    async fn place(&self, path: &str) -> Option<i64> {
        let (_, work, edition) = self.copy_of(path).await;
        self.catalog.progress(PERSON, work, &edition).await.unwrap().map(|place| place.position)
    }

    async fn retitle(&self, from: &str, to: &str) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query("UPDATE works SET title = ?2, sort_title = ?3 WHERE title = ?1")
            .bind(from)
            .bind(to)
            .bind(catalog::sort_title(to))
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
}

#[tokio::test]
async fn a_film_and_its_edition_in_another_case_are_one() {
    for (one, other) in [("ΟΔΥΣΣΕΥΣ", "Οδυσσευς"), ("БРАТ", "Брат"), ("AMÉLIE", "Amélie"), ("KADIN", "Kadın")]
    {
        for (film, uncut) in [(one, other), (other, one)] {
            for at_once in [true, false] {
                let s = setup().await;
                s.file(&format!("{film} (1997).mkv"), 300_000);
                if !at_once {
                    s.scan().await;
                }
                s.file(&format!("{uncut} (1997) - Uncut.mkv"), 200_000);
                s.file(&format!("{uncut} (2012).mkv"), 100_000);
                s.scan().await;
                let works = s.works().await;
                assert_eq!(works.len(), 2, "{works:?}");
                assert!(works.iter().any(|w| w.ends_with("(1997): 2/2")), "{works:?}");
            }
        }
    }
}

/// Turkish's ı and i are two letters: "border" and "nerve" are two films.
#[tokio::test]
async fn films_with_another_small_letter_are_two() {
    let s = setup().await;
    for (name, size) in [("Sınır (2001).mkv", 300_000), ("Sinir (2001).mkv", 200_000)] {
        s.file(name, size);
    }
    s.scan().await;
    assert_eq!(s.works().await.len(), 2);
}

/// A file named in capitals, where I is either's, stays with the film it was of
/// when another comes that it might be.
#[tokio::test]
async fn a_file_in_capitals_stays_with_its_film() {
    let s = setup().await;
    let (film, uncut, renamed) = ("Sınır (2001).mkv", "SINIR (2001) - Uncut.mkv", "SINIR (2001) - Uncut 1080p.mkv");
    for (name, size) in [(film, 300_000), (uncut, 200_000), ("Sinir (2001).mkv", 100_000)] {
        s.file(name, size);
        s.scan().await;
    }
    s.play(uncut, 120_000).await;
    assert_eq!(s.works().await.len(), 2);
    s.rename(uncut, renamed);
    s.scan().await;
    assert_eq!(s.copy_of(renamed).await.1, s.copy_of(film).await.1);
    assert_eq!(s.place(renamed).await, Some(120_000));
}

/// Renamed between capitals and small letters, a film stays the work it was,
/// matched or not, and people keep their places in it.
#[tokio::test]
async fn a_film_renamed_in_another_case_stays_the_same_work() {
    for origin in ["unidentified", "provider"] {
        let s = setup().await;
        let (old, new) = ("ΟΔΥΣΣΕΥΣ (1954).mkv", "Οδυσσευς (1954) 1080p.mkv");
        s.file(old, 300_000);
        s.scan().await;
        let mut tx = s.db.write().await.unwrap();
        sqlx::query("UPDATE works SET origin = ?1").bind(origin).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        s.play(old, 120_000).await;
        let before = s.copy_of(old).await;
        s.rename(old, new);
        s.scan().await;
        assert_eq!(s.copy_of(new).await, before, "{origin}");
        assert_eq!(s.place(new).await, Some(120_000), "{origin}");
        assert_eq!(s.works().await, ["ΟΔΥΣΣΕΥΣ (1954): 1/1"], "{origin}");
    }
}

/// A library scanned before such names were alike has two works. They stay two,
/// each with its files and the places in them; what comes joins the one written
/// as it is; and a file renamed as the other is joins that one, as it did.
#[tokio::test]
async fn two_works_there_already_stay_two() {
    let s = setup().await;
    let (small, capitals) = ("Брат (1997).mkv", "БРАТ (1997) - Uncut.mkv");
    s.file(small, 300_000);
    s.scan().await;
    s.retitle("Брат", "Another").await;
    s.file(capitals, 200_000);
    s.scan().await;
    s.retitle("Another", "Брат").await;
    s.play(small, 110_000).await;
    s.play(capitals, 120_000).await;
    let (film, uncut) = (s.copy_of(small).await.1, s.copy_of(capitals).await.1);
    assert_ne!(film, uncut);

    assert_eq!(s.scan().await, scan::Scanned::default(), "nothing changed");
    let renamed = "БРАТ (1997) - Final Cut.mkv";
    s.rename(capitals, renamed);
    for (path, size) in [("Брат (1997) - IMAX.mkv", 150_000), ("БРАТ (1997) - Extended.mkv", 140_000)] {
        s.file(path, size);
    }
    s.scan().await;
    for (path, work) in
        [(small, film), ("Брат (1997) - IMAX.mkv", film), (renamed, uncut), ("БРАТ (1997) - Extended.mkv", uncut)]
    {
        assert_eq!(s.copy_of(path).await.1, work, "{path}");
    }
    assert_eq!((s.place(small).await, s.place(renamed).await), (Some(110_000), Some(120_000)));

    let joined = "Брат (1997) - Ultimate Cut.mkv";
    s.rename(renamed, joined);
    s.scan().await;
    assert_eq!(s.copy_of(joined).await.1, film);
    assert_eq!(s.place(small).await, Some(110_000));
}
