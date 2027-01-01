//! Scanning a show library in a folder on this computer, against a real
//! catalog: shows, seasons and episodes from their folders and names
//! (scanning.md#names).

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use catalog::{Catalog, NewLibrary, NewLocation};
use context::{Context, ManualClock, SeededRandom};
use scan::{Scanned, Scanner};
use uuid::Uuid;

const NOW: u64 = 1_795_000_000;
const OLD: u64 = 1_700_000_000;

struct Setup {
    _dir: tempfile::TempDir,
    media: tempfile::TempDir,
    db: db::Db,
    clock: Arc<ManualClock>,
    catalog: Catalog,
    scanner: Arc<Scanner>,
    library: Uuid,
    location: Uuid,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(NOW));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache"),
    );
    let connection = sources_local::this_computer(&connections).await.unwrap();
    let catalog = Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    let root = media.path().to_str().unwrap().to_owned();
    let added = catalog
        .add_library(NewLibrary {
            name: "Shows".into(),
            kind: "shows".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root }],
        })
        .await
        .unwrap();
    let blobs = metadata::Blobs::new(dir.path().join("blobs"));
    let scanner = Scanner::with_follow_ups(context, catalog.clone(), connections, Vec::new(), Some(blobs));
    Setup { _dir: dir, library: added.library.id, location: added.locations[0].id, media, db, clock, catalog, scanner }
}

fn set_made(path: &Path, secs: u64) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(secs)).unwrap();
}

/// A PNG's first bytes, as far as its size: enough to be taken for one.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
    bytes
}

impl Setup {
    /// Writes a video at `path`, made at `OLD`, whose bytes differ from
    /// every other path's.
    fn file(&self, path: &str) {
        self.file_at(path, OLD);
    }

    fn file_at(&self, path: &str, made: u64) {
        let full = self.media.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        let mut bytes: Vec<u8> = (0..300_000).map(|n: usize| n as u8).collect();
        for (byte, name) in bytes.iter_mut().zip(path.bytes()) {
            *byte = name;
        }
        std::fs::write(&full, bytes).unwrap();
        set_made(&full, made);
    }

    fn text(&self, path: &str, text: &str) {
        let full = self.media.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, text).unwrap();
        set_made(&full, OLD);
    }

    fn picture(&self, path: &str, bytes: &[u8]) {
        let full = self.media.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, bytes).unwrap();
        set_made(&full, OLD);
    }

    fn rename(&self, from: &str, to: &str) {
        let to = self.media.path().join(to);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::rename(self.media.path().join(from), to).unwrap();
    }

    async fn scan(&self) -> Scanned {
        self.scanner.scan(self.location, || false).await.unwrap()
    }

    /// The library's top works, as "Title (Year): copies/reachable".
    async fn shows(&self) -> Vec<String> {
        let page =
            self.catalog.library_works(&catalog::Access::everything(), self.library, None, 100, false).await.unwrap();
        page.items
            .iter()
            .map(|w| match w.year {
                Some(year) => format!("{} {} ({year}): {}/{}", w.kind, w.title, w.copies, w.reachable),
                None => format!("{} {}: {}/{}", w.kind, w.title, w.copies, w.reachable),
            })
            .collect()
    }

    /// Every episode, as "Show (Year) | Season | E<n> Title: copies", the
    /// absolute number as `A<n>` and a date as itself where it has them.
    async fn episodes(&self) -> Vec<String> {
        type Row = (String, Option<i64>, String, Option<i64>, String, Option<String>, Option<f64>, i64);
        let rows: Vec<Row> = sqlx::query_as(
            r#"SELECT sh.title, sh.year, se.title, e."index", e.title, e.date,
                      (SELECT n.number FROM episode_numbers n WHERE n.work_id = e.id AND n."order" = 'absolute'),
                      (SELECT COUNT(*) FROM copies c WHERE c.work_id = e.id)
               FROM works e JOIN works se ON se.id = e.parent_id JOIN works sh ON sh.id = e.root_id
               WHERE e.kind = 'episode'
               ORDER BY sh.title, sh.id, se."index", e."index", e.date, e.title"#,
        )
        .fetch_all(self.db.read())
        .await
        .unwrap();
        rows.into_iter()
            .map(|(show, year, season, index, title, date, absolute, copies)| {
                let show = match year {
                    Some(year) => format!("{show} ({year})"),
                    None => show,
                };
                let number = match (index, absolute, date) {
                    (Some(n), _, _) => format!("E{n}"),
                    (None, Some(a), _) => format!("A{a}"),
                    (None, None, Some(date)) => date,
                    _ => "-".to_owned(),
                };
                format!("{show} | {season} | {number} {title}: {copies}")
            })
            .collect()
    }

    async fn work_id(&self, kind: &str, title: &str) -> Vec<u8> {
        sqlx::query_scalar("SELECT id FROM works WHERE kind = ?1 AND title = ?2")
            .bind(kind)
            .bind(title)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }

    async fn show_ids(&self, title: &str) -> Vec<(String, String)> {
        sqlx::query_as(
            "SELECT i.provider, i.value FROM work_ids i JOIN works w ON w.id = i.work_id
             WHERE w.title = ?1 AND w.kind = 'show' ORDER BY 1",
        )
        .bind(title)
        .fetch_all(self.db.read())
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn shows_seasons_and_episodes_come_from_folders_and_names() {
    let s = setup().await;
    s.file("Severance (2022)/Season 01/Severance - S01E01 - Good News About Hell.mkv");
    s.file("Severance (2022)/Season 01/Severance - S01E02 - Half Loop.mkv");
    s.file("Severance (2022)/Season 2/Severance.S02E01.Hello.Ms.Cobel.1080p.WEB.mkv");
    s.file("Severance (2022)/Specials/Severance - S00E01 - Behind the Scenes.mkv");
    // A show's folder without seasons, and episodes alone in the root.
    s.file("Taskmaster/Taskmaster.1x02.mkv");
    s.file("Andor.S01E03.Reckoning.mkv");
    let scanned = s.scan().await;
    assert_eq!(scanned.added, 6);
    assert_eq!(
        s.episodes().await,
        [
            "Andor | Season 1 | E3 Reckoning: 1",
            "Severance (2022) | Specials | E1 Behind the Scenes: 1",
            "Severance (2022) | Season 1 | E1 Good News About Hell: 1",
            "Severance (2022) | Season 1 | E2 Half Loop: 1",
            "Severance (2022) | Season 2 | E1 Hello Ms Cobel: 1",
            "Taskmaster | Season 1 | E2 Episode 2: 1",
        ]
    );
    assert_eq!(s.shows().await, ["show Andor: 1/1", "show Severance (2022): 4/4", "show Taskmaster: 1/1"]);

    // Scanned again, nothing changes.
    let again = s.scan().await;
    assert_eq!((again.added, again.moved), (0, 0));
    assert_eq!(s.episodes().await.len(), 6);
}

#[tokio::test]
async fn a_batch_counts_each_episode_once_and_adds_its_show_with_the_first() {
    let s = setup().await;
    // With no show folder, each file has to find the show by name.
    s.file("Andor.S01E01.mkv");
    s.file("Andor.S01E01.mp4");
    s.file("Andor.S01E02.mkv");
    s.file("Andor.S02E01.mkv");
    s.file("Andor.S02E02.mkv");
    assert_eq!(s.scan().await.added, 5);

    let rows: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT kind, copies, reachable FROM library_works WHERE added_seq IS NOT NULL ORDER BY added_seq",
    )
    .fetch_all(s.db.read())
    .await
    .unwrap();
    assert_eq!(
        rows,
        [
            ("episode".into(), 2, 2),
            ("season".into(), 2, 2),
            ("show".into(), 4, 4),
            ("episode".into(), 1, 1),
            ("episode".into(), 1, 1),
            ("season".into(), 2, 2),
            ("episode".into(), 1, 1),
        ]
    );
    assert_eq!(s.scan().await, Scanned::default());
}

#[tokio::test]
async fn double_episodes_absolute_numbers_and_dates_are_read() {
    let s = setup().await;
    s.file("Lost (2004)/Season 1/Lost - S01E01-E02 - Pilot.mkv");
    s.file("One Piece/One Piece - 1071.mkv");
    s.file("The Daily Show/The Daily Show - 2026-11-22 - Guest.mkv");
    s.scan().await;
    assert_eq!(
        s.episodes().await,
        [
            "Lost (2004) | Season 1 | E1 Pilot: 1",
            "Lost (2004) | Season 1 | E2 Episode 2: 1",
            "One Piece | Season 1 | A1071 Episode 1071: 1",
            "The Daily Show | Season 2026 | 2026-11-22 Guest: 1",
        ]
    );
    // One file, two episodes: two copies of it.
    let parts: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM copy_parts p JOIN files f ON f.id = p.file_id WHERE f.path LIKE 'Lost%'",
    )
    .fetch_one(s.db.read())
    .await
    .unwrap();
    assert_eq!(parts, 2);
    assert!(s.shows().await.contains(&"show Lost (2004): 2/2".to_owned()), "both episodes count");

    // Renamed to one episode, the second's copy goes.
    s.rename("Lost (2004)/Season 1/Lost - S01E01-E02 - Pilot.mkv", "Lost (2004)/Season 1/Lost - S01E01 - Pilot.mkv");
    s.scan().await;
    assert_eq!(
        s.episodes().await[..2],
        ["Lost (2004) | Season 1 | E1 Pilot: 1", "Lost (2004) | Season 1 | E2 Episode 2: 0"]
    );
}

#[tokio::test]
async fn an_episode_in_parts_is_one_copy() {
    let s = setup().await;
    s.file("Show/Season 1/Show - S01E01 - Pilot - cd1.mkv");
    s.file("Show/Season 1/Show - S01E01 - Pilot - cd2.mkv");
    s.scan().await;
    assert_eq!(s.episodes().await, ["Show | Season 1 | E1 Pilot: 1"]);
}

#[tokio::test]
async fn an_episode_in_parts_named_in_greek_takes_its_nfo_and_thumb() {
    let s = setup().await;
    s.file("Show/Season 1/Show - S01E01 - ΤΕΛΟΣ - cd1.mkv");
    s.file("Show/Season 1/Show - S01E01 - ΤΕΛΟΣ - cd2.mkv");
    s.text("Show/Season 1/Show - S01E01 - ΤΕΛΟΣ.nfo", "<episodedetails><title>The End</title></episodedetails>");
    s.picture("Show/Season 1/Show - S01E01 - ΤΕΛΟΣ-thumb.jpg", &png(1280, 720));
    let scanned = s.scan().await;
    assert_eq!((scanned.added, scanned.nfos, scanned.artwork), (2, 2, 2), "{scanned:?}");
    assert_eq!(s.episodes().await, ["Show | Season 1 | E1 The End: 1"]);
}

#[tokio::test]
async fn an_episode_still_being_written_waits() {
    let s = setup().await;
    s.file_at("Show/Season 1/Show - S01E01.mkv", NOW - 10);
    let scanned = s.scan().await;
    assert_eq!((scanned.added, scanned.settling), (0, 1));
    assert!(s.episodes().await.is_empty());
    s.clock.advance(scan::SETTLE);
    assert_eq!(s.scan().await.added, 1);
}

#[tokio::test]
async fn ids_in_a_show_folders_name_are_its_own_in_either_form() {
    let s = setup().await;
    s.file("Breaking Bad (2008) {tmdb-1396}/Season 01/Breaking Bad - S01E01.mkv");
    s.file("The Wire (2002) [tmdbid=1438]/The Wire - S01E01.mkv");
    s.file("Lost (2004) {tvdb-73739}/Season 1/Lost - S01E01.mkv");
    s.file("Fargo (2014) [TVDBID-269613]/Fargo - S01E01.mkv");
    s.file("Dark (2017) {imdb-tt5753856}/Dark - S01E01.mkv");
    s.file("Ozark (2017) [imdbid-tt5071412]/Ozark - S01E01.mkv");
    s.scan().await;
    assert_eq!(s.show_ids("Breaking Bad").await, [("tmdb".to_owned(), "1396".to_owned())]);
    assert_eq!(s.show_ids("The Wire").await, [("tmdb".to_owned(), "1438".to_owned())]);
    assert_eq!(s.show_ids("Lost").await, [("tvdb".to_owned(), "73739".to_owned())]);
    assert_eq!(s.show_ids("Fargo").await, [("tvdb".to_owned(), "269613".to_owned())]);
    assert_eq!(s.show_ids("Dark").await, [("imdb".to_owned(), "tt5753856".to_owned())]);
    assert_eq!(s.show_ids("Ozark").await, [("imdb".to_owned(), "tt5071412".to_owned())]);
    // The season folder under it is no show of its own.
    assert_eq!(s.episodes().await[0], "Breaking Bad (2008) | Season 1 | E1 Episode 1: 1");
}

/// SQLite ignores case only from A to Z.
#[tokio::test]
async fn a_show_in_another_case_is_one_show() {
    let s = setup().await;
    s.file("Пацаны (2019)/Season 01/Пацаны S01E01.mkv");
    s.scan().await;
    s.file("ПАЦАНЫ (2019) 1080p/Season 02/ПАЦАНЫ S02E01.mkv");
    s.file("ПАЦАНЫ (1987)/Season 01/ПАЦАНЫ S01E01.mkv");
    s.scan().await;
    assert_eq!(s.shows().await, ["show Пацаны (2019): 2/2", "show ПАЦАНЫ (1987): 1/1"]);
}

#[tokio::test]
async fn shows_whose_ids_disagree_stay_apart() {
    let s = setup().await;
    s.file("Show {tmdb-1}/Show - S01E01.mkv");
    s.file("Show {tmdb-2}/Show - S01E02.mkv");
    // A plain folder of the name is a show of its own until matching.
    s.file("Show/Show - S01E03.mkv");
    s.scan().await;
    let shows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM works WHERE kind = 'show'").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(shows, 3);
}

#[tokio::test]
async fn a_tvshow_nfo_names_its_show_over_its_folder() {
    let s = setup().await;
    s.text(
        "Severance (2022) {tmdb-1}/tvshow.nfo",
        "<tvshow><title>Severance</title><year>2022</year><uniqueid type=\"tmdb\">95396</uniqueid>\
         <uniqueid type=\"tvdb\">371980</uniqueid></tvshow>",
    );
    s.file("Severance (2022) {tmdb-1}/Season 1/Severance - S01E01.mkv");
    s.text(
        "Severance (2022) {tmdb-1}/Season 1/Severance - S01E01.nfo",
        "<episodedetails><title>Good News About Hell</title><plot>Mark is promoted.</plot>\
         <aired>2022-02-18</aired></episodedetails>",
    );
    s.file("Severance (2022) {tmdb-1}/Season 1/Severance - S01E02.mkv");
    s.scan().await;
    assert_eq!(
        s.show_ids("Severance").await,
        [("tmdb".to_owned(), "95396".to_owned()), ("tvdb".to_owned(), "371980".to_owned())],
        "the NFO's ids over the folder's"
    );
    // The episode's own NFO gives its fields, and names no show.
    let (title, summary, date): (String, Option<String>, Option<String>) =
        sqlx::query_as(r#"SELECT title, summary, date FROM works WHERE kind = 'episode' AND "index" = 1"#)
            .fetch_one(s.db.read())
            .await
            .unwrap();
    assert_eq!(
        (title.as_str(), summary.as_deref(), date.as_deref()),
        ("Good News About Hell", Some("Mark is promoted."), Some("2022-02-18"))
    );
    let shows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM works WHERE kind = 'show'").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(shows, 1);
}

#[tokio::test]
async fn a_renamed_or_moved_episode_keeps_its_work() {
    let s = setup().await;
    s.file("Severance/Season 1/Severance - S01E02.mkv");
    s.scan().await;
    let episode = s.work_id("episode", "Episode 2").await;
    let show = s.work_id("show", "Severance").await;

    // Its file renamed in place, then its show folder renamed.
    s.rename("Severance/Season 1/Severance - S01E02.mkv", "Severance/Season 1/Severance.S01E02.1080p.mkv");
    let scanned = s.scan().await;
    assert_eq!(scanned.moved, 1);
    assert_eq!(s.work_id("episode", "Episode 2").await, episode);
    s.rename("Severance/Season 1/Severance.S01E02.1080p.mkv", "Severance (2022)/Season 01/Severance.S01E02.mkv");
    s.scan().await;
    assert_eq!(s.work_id("episode", "Episode 2").await, episode, "the same episode");
    assert_eq!(s.work_id("show", "Severance").await, show, "of the same show");
    assert_eq!(s.episodes().await, ["Severance | Season 1 | E2 Episode 2: 1"]);
}

#[tokio::test]
async fn pictures_go_to_the_episode_its_season_and_its_show() {
    let s = setup().await;
    s.file("Severance (2022)/Season 01/Severance - S01E01.mkv");
    s.picture("Severance (2022)/Season 01/Severance - S01E01-thumb.jpg", &png(1280, 720));
    s.picture("Severance (2022)/season01-poster.jpg", &png(680, 1000));
    s.picture("Severance (2022)/poster.jpg", &png(1000, 1500));
    s.picture("Severance (2022)/fanart.png", &png(1920, 1080));
    s.scan().await;
    let artwork = |kind: &'static str| {
        let db = s.db.clone();
        async move {
            let rows: Vec<(String, i64)> = sqlx::query_as(
                "SELECT a.kind, a.width FROM artwork a JOIN works w ON w.id = a.work_id
                 WHERE w.kind = ?1 AND a.source = 'local' AND a.chosen ORDER BY a.kind",
            )
            .bind(kind)
            .fetch_all(db.read())
            .await
            .unwrap();
            rows.into_iter().map(|(k, w)| format!("{k} {w}")).collect::<Vec<_>>()
        }
    };
    assert_eq!(artwork("episode").await, ["thumb 1280"]);
    assert_eq!(artwork("season").await, ["poster 680"]);
    assert_eq!(artwork("show").await, ["backdrop 1920", "poster 1000"]);
}

#[tokio::test]
async fn an_episode_moved_into_another_shows_folder_is_that_shows() {
    let s = setup().await;
    s.file("Wrong Show/Season 1/X - S01E01.mkv");
    s.file("Right Show/Season 1/Right Show - S01E02.mkv");
    s.scan().await;
    s.rename("Wrong Show/Season 1/X - S01E01.mkv", "Right Show/Season 1/X - S01E01.mkv");
    s.scan().await;
    assert_eq!(
        s.episodes().await,
        [
            "Right Show | Season 1 | E1 Episode 1: 1",
            "Right Show | Season 1 | E2 Episode 2: 1",
            "Wrong Show | Season 1 | E1 Episode 1: 0",
        ]
    );
}

#[tokio::test]
async fn a_new_file_in_a_folder_two_shows_share_is_the_shows_with_files_beside_it() {
    let s = setup().await;
    s.file("Doctor Who/Season 1/Doctor Who - S01E01.mkv");
    s.file("Doctor Who/Season 1/Doctor Who - S01E02.mkv");
    s.file("Doctor Who/Season 1/Doctor Who - S01E03.mkv");
    s.file("Torchwood/Season 1/Torchwood - S01E01.mkv");
    s.file("Torchwood/Season 1/Torchwood - S01E03.mkv");
    s.scan().await;
    // The owner matched Torchwood by hand: its episode keeps it, moved
    // into Doctor Who's folder.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET match_by_owner = 1 WHERE kind = 'show' AND title = 'Torchwood'")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    s.rename("Torchwood/Season 1/Torchwood - S01E01.mkv", "Doctor Who/Torchwood/Torchwood - S01E01.mkv");
    // One left in a season folder of Doctor Who's doesn't take that season.
    s.rename("Torchwood/Season 1/Torchwood - S01E03.mkv", "Doctor Who/Season 2/Torchwood - S01E03.mkv");
    s.scan().await;
    // A new one beside it is Torchwood's, though Doctor Who has more files
    // in the show folder; those in Doctor Who's season folders are Doctor
    // Who's.
    s.file("Doctor Who/Torchwood/Torchwood - S01E02.mkv");
    s.file("Doctor Who/Season 1/Doctor Who - S01E04.mkv");
    s.file("Doctor Who/Season 2/Doctor Who - S02E01.mkv");
    s.scan().await;
    assert_eq!(
        s.episodes().await,
        [
            "Doctor Who | Season 1 | E1 Episode 1: 1",
            "Doctor Who | Season 1 | E2 Episode 2: 1",
            "Doctor Who | Season 1 | E3 Episode 3: 1",
            "Doctor Who | Season 1 | E4 Episode 4: 1",
            "Doctor Who | Season 2 | E1 Episode 1: 1",
            "Torchwood | Season 1 | E1 Episode 1: 1",
            "Torchwood | Season 1 | E2 Episode 2: 1",
            "Torchwood | Season 1 | E3 Episode 3: 1",
        ]
    );
}

#[tokio::test]
async fn a_new_file_in_a_show_folders_own_season_is_the_main_shows_though_a_nested_one_has_more() {
    let s = setup().await;
    s.file("Doctor Who/Season 1/Doctor Who - S01E01.mkv");
    s.file("Doctor Who/Season 1/Doctor Who - S01E02.mkv");
    for episode in 1..=4 {
        s.file(&format!("Torchwood/Season 1/Torchwood - S01E0{episode}.mkv"));
    }
    s.scan().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET match_by_owner = 1 WHERE kind = 'show' AND title = 'Torchwood'")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    // Torchwood, nested in Doctor Who's folder, has more files there, two
    // of them strays in a season folder of Doctor Who's: as many as Doctor
    // Who has.
    for episode in 1..=4 {
        let to = if episode <= 2 { "Doctor Who/Torchwood/Season 1" } else { "Doctor Who/Season 2" };
        s.rename(
            &format!("Torchwood/Season 1/Torchwood - S01E0{episode}.mkv"),
            &format!("{to}/Torchwood - S01E0{episode}.mkv"),
        );
    }
    s.scan().await;
    // A new one in Doctor Who's own season folder is still Doctor Who's.
    s.file("Doctor Who/Season 1/Doctor Who - S01E03.mkv");
    s.scan().await;
    let episodes = s.episodes().await;
    assert!(episodes.contains(&"Doctor Who | Season 1 | E3 Episode 3: 1".to_owned()), "{episodes:?}");
    assert_eq!(episodes.iter().filter(|e| e.starts_with("Torchwood")).count(), 4, "{episodes:?}");
}

#[tokio::test]
async fn a_tvshow_nfo_found_later_gives_its_show_its_ids() {
    let s = setup().await;
    s.file("Severance/Season 1/Severance - S01E01.mkv");
    s.scan().await;
    assert!(s.show_ids("Severance").await.is_empty());
    s.text("Severance/tvshow.nfo", "<tvshow><title>Severance</title><uniqueid type=\"tmdb\">95396</uniqueid></tvshow>");
    s.scan().await;
    assert_eq!(s.show_ids("Severance").await, [("tmdb".to_owned(), "95396".to_owned())]);
    // A new episode joins it, not a show of its own.
    s.file("Severance/Season 1/Severance - S01E02.mkv");
    s.scan().await;
    let shows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM works WHERE kind = 'show'").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(shows, 1);
}

#[tokio::test]
async fn a_double_episode_written_again_as_another_leaves_its_second() {
    let s = setup().await;
    s.file("Lost/Season 1/Lost - S01E01-E02.mkv");
    s.scan().await;
    s.rename("Lost/Season 1/Lost - S01E01-E02.mkv", "Lost/Season 1/Lost - S01E03.mkv");
    s.scan().await;
    let rows: Vec<(Option<i64>, i64)> = sqlx::query_as(
        r#"SELECT e."index", IFNULL((SELECT SUM(lw.copies) FROM library_works lw WHERE lw.work_id = e.id), 0)
           FROM works e WHERE e.kind = 'episode' ORDER BY e."index""#,
    )
    .fetch_all(s.db.read())
    .await
    .unwrap();
    assert_eq!(rows, [(Some(1), 0), (Some(2), 0), (Some(3), 1)], "neither the first nor the second is here");
}

#[tokio::test]
async fn episodes_without_numbers_are_their_seasons() {
    let s = setup().await;
    s.file("Show/Season 1/Behind the Scenes.mkv");
    s.file("Show/Season 2/Behind the Scenes.mkv");
    s.scan().await;
    assert_eq!(
        s.episodes().await,
        ["Show | Season 1 | - Behind the Scenes: 1", "Show | Season 2 | - Behind the Scenes: 1"]
    );
}

#[tokio::test]
async fn a_location_that_is_the_show_is_one_show_named_after_it() {
    let s = setup().await;
    s.file("Season 1/01 - Good News.mkv");
    s.file("Season 1/S01E02.mkv");
    s.scan().await;
    let titles: Vec<String> =
        sqlx::query_scalar("SELECT title FROM works WHERE kind = 'show'").fetch_all(s.db.read()).await.unwrap();
    let folder = s.media.path().file_name().unwrap().to_str().unwrap().to_owned();
    assert_eq!(titles.len(), 1, "{titles:?}");
    assert!(!titles[0].is_empty());
    assert!(folder.contains(titles[0].as_str()), "{titles:?}, from {folder}");
}

#[tokio::test]
async fn an_episode_takes_its_own_rating_but_its_shows_viewing_limit() {
    let s = setup().await;
    s.file("Audit Show/Season 01/Audit Show S01E01.mp4");
    let path = "Audit Show/Season 01/Audit Show S01E01.nfo";
    s.text(path, "<episodedetails><title>First</title><mpaa>PG</mpaa><mpaa>R</mpaa></episodedetails>");
    assert_eq!(s.scan().await.nfos, 1);
    let rating = async || {
        sqlx::query_as::<_, (Option<String>, Option<String>, Option<i64>)>(
            "SELECT content_rating, rating_country, min_age FROM works WHERE kind = 'episode'",
        )
        .fetch_one(s.db.read())
        .await
        .unwrap()
    };
    assert_eq!(rating().await, (Some("PG".into()), None, None));
    assert_eq!(s.scan().await.nfos, 0);
    s.text(path, "<episodedetails><certification>GB:15 / US:TV-14</certification></episodedetails>");
    s.scan().await;
    assert_eq!(rating().await, (Some("TV-14".into()), Some("US".into()), None));
    // Even an identified episode gets no age rating from the provider.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET origin = 'provider' WHERE kind = 'episode'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.text(path, "<episodedetails><title>First</title></episodedetails>");
    s.scan().await;
    assert_eq!(rating().await, (None, None, None));

    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "UPDATE works SET content_rating = 'TV-MA', field_sources = json_object('content_rating', 'owner')
                 WHERE kind = 'episode'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    s.text(path, "<episodedetails><mpaa>TV-G</mpaa></episodedetails>");
    s.scan().await;
    assert_eq!(rating().await.0.as_deref(), Some("TV-MA"));
    std::fs::remove_file(s.media.path().join(path)).unwrap();
    s.scan().await;
    assert_eq!(rating().await.0.as_deref(), Some("TV-MA"));
}
