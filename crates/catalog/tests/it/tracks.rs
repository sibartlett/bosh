//! A profile's subtitle choice, kept on the show for its episodes and on a
//! work otherwise.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use catalog::{AudioSetting, AudioWanted, Catalog, SubtitleChoice, SubtitlesShow, SubtitlesWanted, TrackLike};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

const SAM: Uuid = Uuid::from_u128(1);
const ALEX: Uuid = Uuid::from_u128(2);
const SHOW: Uuid = Uuid::from_u128(10);
const SEASON: Uuid = Uuid::from_u128(11);
const EPISODE: Uuid = Uuid::from_u128(12);
const NEXT: Uuid = Uuid::from_u128(13);
const MOVIE: Uuid = Uuid::from_u128(20);
const TRAILER: Uuid = Uuid::from_u128(21);

async fn setup() -> (tempfile::TempDir, db::Db, Catalog) {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let catalog = Catalog::new(Context::new(clock, Arc::new(SeededRandom::new(7))), db.clone());
    let mut tx = db.write().await.unwrap();
    for (id, kind, parent, root) in [
        (SHOW, "show", None, SHOW),
        (SEASON, "season", Some(SHOW), SHOW),
        (EPISODE, "episode", Some(SEASON), SHOW),
        (NEXT, "episode", Some(SEASON), SHOW),
        (MOVIE, "movie", None, MOVIE),
        (TRAILER, "extra", Some(MOVIE), MOVIE),
    ] {
        sqlx::query(
            "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, ?2, ?3, ?4, 'en', 'A title', 'title', 'provider', 0)",
        )
        .bind(id)
        .bind(kind)
        .bind(parent)
        .bind(root)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    (dir, db, catalog)
}

#[tokio::test]
async fn an_episodes_choice_is_the_shows_and_a_movies_its_own() {
    let (_dir, _db, catalog) = setup().await;
    assert_eq!(catalog.subtitles_chosen(SAM, EPISODE).await.unwrap(), None);
    let english = SubtitleChoice::Like(TrackLike {
        language: Some("eng".into()),
        forced: false,
        hearing_impaired: true,
        ..TrackLike::default()
    });
    catalog.choose_subtitles(SAM, EPISODE, &english).await.unwrap();
    assert_eq!(catalog.subtitles_chosen(SAM, NEXT).await.unwrap(), Some(english.clone()), "the next episode");
    assert_eq!(catalog.subtitles_chosen(SAM, SHOW).await.unwrap(), Some(english.clone()));
    assert_eq!(catalog.subtitles_chosen(ALEX, NEXT).await.unwrap(), None, "Sam's alone");
    assert_eq!(catalog.subtitles_chosen(SAM, MOVIE).await.unwrap(), None);

    catalog.choose_subtitles(SAM, MOVIE, &SubtitleChoice::Off).await.unwrap();
    assert_eq!(catalog.subtitles_chosen(SAM, MOVIE).await.unwrap(), Some(SubtitleChoice::Off));
    assert_eq!(catalog.subtitles_chosen(SAM, NEXT).await.unwrap(), Some(english));
    catalog.choose_subtitles(SAM, Uuid::from_u128(99), &SubtitleChoice::Off).await.unwrap();

    // An extra keeps its own: the movie's stays as it was.
    catalog.choose_subtitles(SAM, TRAILER, &SubtitleChoice::Like(TrackLike::default())).await.unwrap();
    assert_eq!(catalog.subtitles_chosen(SAM, MOVIE).await.unwrap(), Some(SubtitleChoice::Off));

    // A listing's, read at once: each work's as it is alone, those with none left out.
    let listed = catalog.subtitles_chosen_of(SAM, &[EPISODE, NEXT, MOVIE, Uuid::from_u128(98)]).await.unwrap();
    assert_eq!(listed.len(), 3, "{listed:?}");
    for work in [EPISODE, NEXT, MOVIE] {
        assert_eq!(listed.get(&work), catalog.subtitles_chosen(SAM, work).await.unwrap().as_ref());
    }
    assert!(catalog.subtitles_chosen_of(ALEX, &[EPISODE, MOVIE]).await.unwrap().is_empty());
    assert!(catalog.subtitles_chosen_of(SAM, &[]).await.unwrap().is_empty());
}

#[tokio::test]
async fn other_track_choices_are_kept_as_they_are() {
    let (_dir, db, catalog) = setup().await;
    let mut tx = db.write().await.unwrap();
    sqlx::query(
        r#"INSERT INTO work_states (profile_id, work_id, tracks, seq) VALUES (?1, ?2, '{"audio":{"language":"jpn"}}', 0)"#,
    )
    .bind(SAM)
    .bind(MOVIE)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    catalog.choose_subtitles(SAM, MOVIE, &SubtitleChoice::Off).await.unwrap();
    let tracks: String = sqlx::query_scalar("SELECT tracks FROM work_states WHERE profile_id = ?1 AND work_id = ?2")
        .bind(SAM)
        .bind(MOVIE)
        .fetch_one(db.read())
        .await
        .unwrap();
    let tracks: serde_json::Value = serde_json::from_str(&tracks).unwrap();
    assert_eq!(tracks["audio"]["language"], "jpn");
    assert_eq!(tracks["subtitles"]["off"], true);
}

#[tokio::test]
async fn the_audio_wanted_follows_the_profile_and_the_works_original_language() {
    let (_dir, db, catalog) = setup().await;
    let mut tx = db.write().await.unwrap();
    sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, 'sam', 0)")
        .bind(Uuid::from_u128(100))
        .execute(&mut *tx)
        .await
        .unwrap();
    // Sam on the original language with French titles; Alex new, with
    // no language of their own: the server's.
    for (profile, language, audio) in [(SAM, Some("fr"), Some("original")), (ALEX, None, None)] {
        sqlx::query(
            "INSERT INTO profiles (id, account_id, name, role, main, created, language, audio_language)
             VALUES (?1, ?2, 'p', 3, 0, 0, ?3, ?4)",
        )
        .bind(profile)
        .bind(Uuid::from_u128(100))
        .bind(language)
        .bind(audio)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    // The show was made in Japanese; the movie's language isn't known.
    sqlx::query(r#"UPDATE works SET details = '{"original_language":"ja"}' WHERE id = ?1"#)
        .bind(SHOW)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let all = catalog::Access::everything();
    for (work, language) in [(EPISODE, Some("ja")), (SHOW, Some("ja")), (MOVIE, None)] {
        let found = catalog.work_to_play(&all, work).await.unwrap().unwrap();
        assert_eq!(found.original_language.as_deref(), language, "an episode takes its show's");
    }

    let wanted = |setting, own: &str| AudioWanted { setting, own: Some(own.into()) };
    assert_eq!(catalog.tracks_wanted(SAM).await.audio, wanted(AudioSetting::Original, "fr"));
    assert_eq!(catalog.tracks_wanted(ALEX).await.audio, wanted(AudioSetting::Own, "en"), "new: its own, the server's");
    assert_eq!(catalog.tracks_wanted(Uuid::from_u128(99)).await.audio, AudioWanted::default(), "no profile");

    // Subtitles: when they show, in the language set, else the profile's own.
    let mut tx = db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET subtitles = 'always', subtitle_language = 'de' WHERE id = ?1")
        .bind(ALEX)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let subtitles = |show, language: &str, own: &str| {
        Some(SubtitlesWanted { show, language: Some(language.into()), own: Some(own.into()) })
    };
    assert_eq!(
        catalog.tracks_wanted(SAM).await.subtitles,
        subtitles(SubtitlesShow::Foreign, "fr", "fr"),
        "a new one's"
    );
    assert_eq!(catalog.tracks_wanted(ALEX).await.subtitles, subtitles(SubtitlesShow::Always, "de", "en"));
    assert_eq!(catalog.tracks_wanted(Uuid::from_u128(99)).await.subtitles, None, "no profile: the file's flags");
}
