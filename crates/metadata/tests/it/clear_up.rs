//! Clearing pictures nothing uses from the blob store: everything that can
//! name a picture keeps it, one nothing names goes after a week of looks,
//! and one just added, stored or being chosen stays.

#![allow(clippy::unwrap_used)]

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Duration;

use catalog::{Catalog, NewLibrary};
use context::{Context, ManualClock, SeededRandom};
use metadata::{Blobs, CLEAR_UP, ClearUp, Cleared};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

struct Setup {
    dir: tempfile::TempDir,
    db: db::Db,
    clock: Arc<ManualClock>,
    catalog: Catalog,
    blobs: Blobs,
    clear_up: Arc<ClearUp>,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let catalog = Catalog::new(context.clone(), db.clone());
    let blobs = Blobs::new(dir.path().join("blobs")).with_context(context);
    let clear_up = ClearUp::new(catalog.clone(), blobs.clone());
    Setup { dir, db, clock, catalog, blobs, clear_up }
}

impl Setup {
    async fn sql(&self, sql: &str) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql.to_owned()))
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        tx.commit().await.unwrap();
    }

    async fn stored(&self, bytes: &str) -> String {
        self.blobs.put(bytes.as_bytes().to_vec()).await.unwrap()
    }

    async fn look(&self) -> Cleared {
        self.clear_up.run(|| false).await.unwrap()
    }

    /// A look a day, for `days` days, the first a day from now.
    async fn days(&self, days: u32) -> usize {
        let mut gone = 0;
        for _ in 0..days {
            self.clock.advance(DAY);
            gone += self.look().await.gone;
        }
        gone
    }

    /// What a work, a box set, a location and a profile's playlist hang on.
    async fn parents(&self) {
        self.catalog
            .add_library(NewLibrary {
                name: "Movies".into(),
                kind: "movies".into(),
                language: "en".into(),
                country: "US".into(),
                locations: vec![catalog::NewLocation { connection: uuid::Uuid::from_u128(1), root: "/movies".into() }],
            })
            .await
            .unwrap();
        self.sql(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
                 VALUES (X'01', 'movie', X'01', 'en', 'W', 'w', 'provider', 0);
             INSERT INTO box_sets (id, provider, provider_id, name, sort_name, created, seq)
                 VALUES (X'02', 'tmdb', '10', 'B', 'b', 0, 0);",
        )
        .await;
    }
}

/// Everything that can name a picture: the table and column (with a space
/// between: with a dot, some would read as the keys of words), a statement that names
/// `HASH` there, and one that lets it go.
const NAMES: &[(&str, &str, &str)] = &[
    (
        "artwork blob",
        "INSERT INTO artwork (id, work_id, kind, source, blob, chosen)
             VALUES (X'A1', X'01', 'poster', 'provider', 'blob:HASH', 1)",
        "UPDATE artwork SET blob = NULL WHERE id = X'A1'",
    ),
    // Kept to choose from, not shown.
    (
        "artwork blob",
        "INSERT INTO artwork (id, work_id, kind, source, blob, chosen)
             VALUES (X'A2', X'01', 'poster', 'provider', 'blob:HASH', 0)",
        "DELETE FROM artwork WHERE id = X'A2'",
    ),
    (
        "artwork blob",
        "INSERT INTO artwork (id, box_set_id, kind, source, blob, chosen)
             VALUES (X'A3', X'02', 'backdrop', 'owner', 'blob:HASH', 1)",
        "DELETE FROM box_sets WHERE id = X'02'",
    ),
    (
        "people photo",
        "INSERT INTO people (id, name, sort_name, language, photo, seq) VALUES (X'03', 'P', 'p', 'en', 'blob:HASH', 0)",
        "DELETE FROM people",
    ),
    (
        "live_channels logo_hash",
        "INSERT INTO live_channels (id, name, logo_hash, created) VALUES (X'04', 'C', 'HASH', 0)",
        "UPDATE live_channels SET logo_hash = NULL",
    ),
    (
        "candidate_posters blob",
        "INSERT INTO candidate_posters (provider, file, blob) VALUES ('tmdb', 'a.jpg', 'HASH')",
        "DELETE FROM candidate_posters",
    ),
    (
        "titles_not_here poster",
        "INSERT INTO titles_not_here (kind, tmdb, title, poster, fetched) VALUES ('movie', '7', 'T', 'HASH', 0)",
        "DELETE FROM titles_not_here",
    ),
    (
        "composed_covers blob",
        "INSERT INTO composed_covers (key, posters, blob, seen) VALUES ('made', '[]', 'blob:HASH', 9e15)",
        "DELETE FROM composed_covers WHERE key = 'made'",
    ),
    // One to make a cover from, not made yet.
    (
        "composed_covers posters",
        "INSERT INTO composed_covers (key, posters, seen) VALUES ('to make', '[\"p\",\"HASH\"]', 9e15)",
        "DELETE FROM composed_covers WHERE key = 'to make'",
    ),
    (
        "collections poster_choice",
        "UPDATE collections SET poster_choice = '{\"source\":\"upload\",\"blob\":\"blob:HASH\"}'
             WHERE builtin = 'recently_added'",
        "UPDATE collections SET poster_choice = NULL",
    ),
    (
        "collections backdrop_choice",
        "UPDATE collections SET backdrop_choice = '{\"source\":\"link\",\"blob\":\"blob:HASH\"}'
             WHERE builtin = 'recently_added'",
        "UPDATE collections SET backdrop_choice = NULL",
    ),
    // Another was chosen over it since: still a choice.
    (
        "collections plex_poster",
        "UPDATE collections SET plex_poster = '{\"blob\":\"blob:HASH\"}' WHERE builtin = 'recently_added'",
        "UPDATE collections SET plex_poster = NULL",
    ),
    (
        "collections plex_backdrop",
        "UPDATE collections SET plex_backdrop = '{\"blob\":\"blob:HASH\"}' WHERE builtin = 'recently_added'",
        "UPDATE collections SET plex_backdrop = NULL",
    ),
    // Columns nothing writes yet.
    ("collections poster", "UPDATE collections SET poster = 'blob:HASH'", "UPDATE collections SET poster = NULL"),
    ("collections backdrop", "UPDATE collections SET backdrop = 'blob:HASH'", "UPDATE collections SET backdrop = NULL"),
    ("collections icon", "UPDATE collections SET icon = 'HASH'", "UPDATE collections SET icon = NULL"),
    (
        "collections poster_background",
        "UPDATE collections SET poster_background = 'blob:HASH'",
        "UPDATE collections SET poster_background = NULL",
    ),
    (
        "playlists poster",
        "INSERT INTO playlists (id, profile_id, title, poster, created, seq)
             VALUES (X'05', X'06', 'L', 'blob:HASH', 0, 0)",
        "DELETE FROM playlists",
    ),
    // A picture beside a file, as last read: kept though the file is
    // missing, and its work's artwork gone with it.
    (
        "files sidecars",
        "INSERT INTO files (id, location_id, path, size, sidecars, change_seq, missing_since, added)
             SELECT X'07', id, 'a.mkv', 1, '[{\"kind\":\"artwork\",\"art\":\"poster\",\"hash\":\"HASH\"}]', 0, 1, 0
             FROM locations",
        "UPDATE files SET sidecars = '[]' WHERE id = X'07'",
    ),
    // Text that can't be read still counts.
    (
        "files sidecars",
        "INSERT INTO files (id, location_id, path, size, sidecars, change_seq, added)
             SELECT X'08', id, 'b.mkv', 1, '[{\"hash\":\"HASH\",\"wi', 0, 0 FROM locations",
        "DELETE FROM files WHERE id = X'08'",
    ),
    (
        "moving_in_brought value",
        "INSERT INTO moving_in_brought (server_id, kind, plex_key, value)
             VALUES ('s', 'poster', '1', '{\"hash\":\"HASH\"}')",
        "DELETE FROM moving_in_brought",
    ),
];

/// Columns named as a picture's that never hold one's hash.
const OTHERS: &[&str] = &[
    // Passwords', tokens' and codes' hashes.
    "accounts password_hash",
    "app_passwords password_hash",
    "download_keys hash",
    "ended_sessions token_hash",
    "invitations code_hash",
    "invitations prefill_hash",
    "jellyfin_tokens token_hash",
    "profiles pin_hash",
    "quick_connect_requests secret_hash",
    "recovery_codes code_hash",
    "sessions token_hash",
    // Which film's poster a box set shows, or that it's its own: its own is
    // among `artwork`.
    "box_sets backdrop_choice",
    "box_sets poster_choice",
    // A color, a shade, and settings.
    "collections icon_color",
    "live_channels logo_plate",
    "playback_settings picture_subtitles",
    "server_name sign_in_art",
    // Who gives it, and where it's fetched from.
    "live_channels logo_provider",
    "live_channels logo_url",
    "live_feeds logo",
    "people photo_retry_at",
    "people photo_tries",
    "people photo_url",
    "titles_not_here poster_from",
    "titles_not_here poster_url",
    // Which disc a track is on.
    "works disc",
    // The clear-up's own.
    "pictures_waiting hash",
];

/// Whether a column's name says it could hold a picture's hash.
fn could_name_a_picture(column: &str) -> bool {
    const WORDS: &[&str] = &[
        "art",
        "artwork",
        "backdrop",
        "banner",
        "blob",
        "cover",
        "covers",
        "disc",
        "hash",
        "icon",
        "image",
        "images",
        "logo",
        "photo",
        "picture",
        "pictures",
        "poster",
        "posters",
        "sha256",
        "sidecar",
        "sidecars",
        "still",
        "thumb",
        "thumbnail",
    ];
    column.split('_').any(|word| WORDS.contains(&word))
}

/// The schema has no column a picture could be named in that the clear-up
/// doesn't know: one added joins `NAMES` (and `unnamed` in
/// `catalog::kept_pictures`), or `OTHERS`.
#[tokio::test]
async fn every_column_that_can_name_a_picture_is_known() {
    let s = setup().await;
    let columns: Vec<String> = sqlx::query_scalar(
        "SELECT t.name || ' ' || c.name FROM sqlite_master t JOIN pragma_table_info(t.name) c WHERE t.type = 'table'",
    )
    .fetch_all(s.db.read())
    .await
    .unwrap();
    let found: BTreeSet<&str> =
        columns.iter().map(String::as_str).filter(|c| could_name_a_picture(c.split_once(' ').unwrap().1)).collect();
    // Names that don't say so, but hold one.
    let said_otherwise = ["moving_in_brought value"];
    let known: BTreeSet<&str> = NAMES.iter().map(|(column, ..)| *column).chain(OTHERS.iter().copied()).collect();
    let unknown: Vec<_> = found.difference(&known).collect();
    assert!(unknown.is_empty(), "can these name a picture? {unknown:?}");
    let gone: Vec<_> = known.difference(&found).filter(|c| !said_otherwise.contains(*c)).collect();
    assert!(gone.is_empty(), "no longer in the schema: {gone:?}");
}

#[tokio::test]
async fn everything_that_names_a_picture_keeps_it_until_it_lets_it_go() {
    let s = setup().await;
    s.parents().await;
    let mut hashes = Vec::new();
    for (n, (_, name, _)) in NAMES.iter().enumerate() {
        let hash = s.stored(&format!("picture {n}")).await;
        s.sql(&name.replace("HASH", &hash)).await;
        hashes.push(hash);
    }
    let unused = s.stored("nothing names this").await;
    assert_eq!(s.look().await, Cleared { looked: NAMES.len() + 1, gone: 0, stopped: false });
    assert_eq!(s.days(30).await, 1, "only the one nothing names");
    assert!(!s.blobs.read_exists(&unused).await);
    for ((column, name, let_go), hash) in NAMES.iter().zip(&hashes) {
        assert!(s.blobs.read_exists(hash).await, "{column}: {name}");
        s.sql(let_go).await;
        // Not at once: a week of looks after the first that finds it so.
        assert_eq!(s.days(7).await, 0, "{column}: {let_go}");
        assert_eq!(s.days(1).await, 1, "{column}: {let_go}");
        assert!(!s.blobs.read_exists(hash).await, "{column}: {let_go}");
    }
}

#[tokio::test]
async fn a_picture_named_again_meanwhile_starts_its_wait_again() {
    let s = setup().await;
    let hash = s.stored("a poster").await;
    s.look().await;
    s.days(6).await;
    s.sql(&format!("INSERT INTO candidate_posters (provider, file, blob) VALUES ('tmdb', 'a.jpg', '{hash}')")).await;
    s.days(1).await;
    s.sql("DELETE FROM candidate_posters").await;
    assert_eq!(s.days(7).await, 0);
    // Named again before the last look, and no look between: asked again
    // just before it goes, and waiting no more.
    s.sql(&format!("INSERT INTO candidate_posters (provider, file, blob) VALUES ('tmdb', 'a.jpg', '{hash}')")).await;
    s.clock.advance(DAY);
    assert_eq!(s.catalog.pictures_due().await.unwrap(), Some(HashSet::new()));
    assert_eq!(s.catalog.pictures_due().await.unwrap(), None);
    assert!(s.blobs.read_exists(&hash).await);
}

#[tokio::test]
async fn a_picture_added_and_not_chosen_is_kept_a_week_from_when_it_was_added() {
    let s = setup().await;
    let hash = s.stored("an upload").await;
    // Unnamed for a while already, when it's added again.
    s.look().await;
    s.days(6).await;
    s.catalog.picture_added(&hash).await.unwrap();
    assert_eq!(s.days(6).await, 0);
    assert!(s.blobs.read_exists(&hash).await);
    assert_eq!(s.days(1).await, 1);
    assert!(!s.blobs.read_exists(&hash).await);
}

/// The clock falls a month behind once a picture is added, and is put right:
/// the picture still has its week from when it was added.
#[tokio::test]
async fn a_picture_added_keeps_its_week_when_the_clock_was_behind() {
    let s = setup().await;
    let hash = s.stored("an upload").await;
    let added = (1_795_000_000 + 30 * 86_400) * 1000_i64;
    s.sql(&format!("INSERT INTO pictures_waiting (hash, added) VALUES ('{hash}', {added})")).await;
    assert_eq!(s.look().await.gone, 0);
    // Nor does picking it again meanwhile bring that back.
    s.catalog.picture_added(&hash).await.unwrap();
    s.clock.advance(30 * DAY);
    assert_eq!(s.days(6).await, 0);
    assert_eq!(s.days(1).await, 1);
}

/// Many go a few at a time: each batch is asked about just before it goes,
/// so one named since the look stays, and a run can stop between.
#[tokio::test]
async fn many_pictures_go_a_few_at_a_time() {
    let s = setup().await;
    let mut all = Vec::new();
    for n in 0..502 {
        all.push(s.stored(&format!("picture {n}")).await);
    }
    s.look().await;
    s.days(6).await;
    s.clock.advance(DAY);
    // Asked before each of the 256 folders, and before each batch.
    let asked = std::cell::Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        asked.get() > 257
    };
    assert_eq!(s.clear_up.run(stop).await.unwrap(), Cleared { looked: 502, gone: 500, stopped: true });
    let mut left = Vec::new();
    for hash in &all {
        if s.blobs.read_exists(hash).await {
            left.push(hash.clone());
        }
    }
    let [named, other] = left.as_slice() else { panic!("{left:?}") };
    s.sql(&format!("INSERT INTO candidate_posters (provider, file, blob) VALUES ('tmdb', 'a.jpg', '{named}')")).await;
    assert_eq!(s.catalog.pictures_due().await.unwrap(), Some(HashSet::from([other.clone()])));
    assert_eq!(s.look().await, Cleared { looked: 2, gone: 1, stopped: false });
    assert!(s.blobs.read_exists(named).await);
}

/// A cover no listing has named for a month goes with nothing else asked:
/// its record at the next look, its picture a week after.
#[tokio::test]
async fn a_cover_not_seen_for_a_month_goes() {
    let s = setup().await;
    let hash = s.stored("a cover").await;
    let cover = catalog::ComposedCover::new(catalog::CoverShape::Poster, vec!["p".into()]);
    s.catalog.cover_made(&cover, Some(&hash)).await.unwrap();
    assert_eq!(s.days(30).await, 0);
    assert!(s.catalog.composed_cover(&cover.key).await.unwrap().is_some());
    assert_eq!(s.days(8).await, 1);
    assert!(s.catalog.composed_cover(&cover.key).await.unwrap().is_none());
}

#[tokio::test]
async fn a_picture_stored_or_held_just_now_is_left() {
    let s = setup().await;
    let (stored, held, old) = (s.stored("again").await, s.stored("held").await, s.stored("old").await);
    s.look().await;
    s.days(6).await;
    s.clock.advance(DAY);
    // Stored again, or held to be chosen, as the last look finds it.
    s.stored("again").await;
    s.blobs.hold(&held);
    assert_eq!(s.look().await.gone, 1, "only those removed count");
    assert!(s.blobs.read_exists(&stored).await);
    assert!(s.blobs.read_exists(&held).await);
    assert!(!s.blobs.read_exists(&old).await);
    // Still named by nothing, they wait as long again.
    assert_eq!(s.days(7).await, 0);
    assert_eq!(s.days(1).await, 2);
}

#[tokio::test]
async fn a_look_cut_short_removes_nothing() {
    let s = setup().await;
    let hash = s.stored("a poster").await;
    s.look().await;
    s.days(6).await;
    s.clock.advance(DAY);
    let looks = std::cell::Cell::new(0);
    let cleared = s
        .clear_up
        .run(|| {
            looks.set(looks.get() + 1);
            looks.get() > 255
        })
        .await
        .unwrap();
    assert_eq!((cleared.gone, cleared.stopped), (0, true));
    assert!(s.blobs.read_exists(&hash).await);
    assert_eq!(s.look().await.gone, 1);
}

/// Only what the store itself put there is looked at: another file, or one
/// in the wrong folder, is left.
#[tokio::test]
async fn files_the_store_did_not_name_are_left() {
    let s = setup().await;
    let hash = s.stored("a poster").await;
    let folder = s.dir.path().join("blobs").join(&hash[..2]);
    let misplaced = folder.join(format!("{}{}", if &hash[..2] == "00" { "11" } else { "00" }, &hash[2..]));
    for path in [folder.join("notes txt"), folder.join(hash.to_uppercase() + ".bak"), misplaced.clone()] {
        std::fs::write(path, b"mine").unwrap();
    }
    assert_eq!(s.look().await.looked, 1);
    assert_eq!(s.days(8).await, 1);
    assert!(folder.join("notes txt").exists() && misplaced.exists());
}

/// Coming up says when the next look is, a day after the last, and a look
/// that cleared nothing isn't kept as a run.
#[tokio::test]
async fn the_next_look_is_known_and_an_empty_one_is_no_run() {
    let s = setup().await;
    s.stored("a poster").await;
    let context = Context::new(s.clock.clone(), Arc::new(SeededRandom::new(9)));
    let jobs =
        jobs::Jobs::builder(context, s.db.clone()).handler(s.clear_up.clone()).schedule(ClearUp::schedule()).build();
    let summary = async || jobs.kind_summaries().await.unwrap().into_iter().find(|k| k.kind == CLEAR_UP).unwrap();
    // An hour ago.
    s.sql("INSERT INTO schedule_runs (name, last_run) VALUES ('metadata.pictures_clear_up', 1794996400000)").await;
    let next = 1_794_996_400_000 + i64::try_from(DAY.as_millis()).unwrap();
    assert_eq!((summary().await.next, summary().await.next_check), (Some(next), None));

    jobs.queue(CLEAR_UP, "", jobs::Class::Upkeep, false).await.unwrap();
    let runner = jobs.clone();
    let running = tokio::spawn(async move { runner.run().await.unwrap() });
    for _ in 0..500 {
        if summary().await.last_checked.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    jobs.stop();
    running.await.unwrap();
    let looked = summary().await;
    assert!(looked.last_checked.is_some() && looked.last_run.is_none(), "{looked:?}");
}
