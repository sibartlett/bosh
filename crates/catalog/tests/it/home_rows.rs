//! Home's Because you watched and Coming soon
//! (catalog.md#because-you-watched-and-coming-soon): worked out on each
//! visit, of what's here only, as the profile's Access lets it see.

#![allow(clippy::unwrap_used)]

use std::collections::HashSet;

use catalog::Access;
use uuid::Uuid;

use crate::tmdb_lists::Bind::{Id, Int, Text};
use crate::tmdb_lists::{ALEX, Fixture, LIBRARY, OTHER, fixture, title};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

impl Fixture {
    /// A show in the shows library, with an episode airing on each of
    /// `airs` (`YYYY-MM-DD`), numbered from 1 in season 1.
    async fn show(&self, n: u128, airs: &[&str]) -> (Uuid, Vec<Uuid>) {
        let show = Uuid::from_u128(50_000 + n * 100);
        let name = format!("Show {n}");
        self.exec(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'show', ?1, 'en', ?2, ?2, 'provider', 0)",
            &[Id(&show), Text(&name)],
        )
        .await;
        let mut episodes = Vec::new();
        for (at, date) in airs.iter().enumerate() {
            let episode = Uuid::from_u128(show.as_u128() + 1 + at as u128);
            let number = i64::try_from(at).unwrap() + 1;
            self.exec(
                "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, date, \"index\", origin, seq)
                 VALUES (?1, 'episode', ?2, ?2, 'en', 'Next', 'Next', ?3, ?4, 'provider', 0)",
                &[Id(&episode), Id(&show), Text(date), Int(number)],
            )
            .await;
            episodes.push(episode);
        }
        self.exec(
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable)
             VALUES (?1, ?2, ?2, 'show', 1, 1)",
            &[Id(&OTHER), Id(&show)],
        )
        .await;
        (show, episodes)
    }

    /// `show` in Alex's My List, which follows it.
    async fn listed(&self, show: Uuid) {
        self.exec(
            "INSERT INTO work_states (profile_id, work_id, listed, seq) VALUES (?1, ?2, ?3, 1)",
            &[Id(&ALEX), Id(&show), Int(self.now_ms())],
        )
        .await;
    }
}

#[tokio::test]
async fn because_you_watched_follows_tmdbs_recommendations_then_more_like_this() {
    let f = fixture().await;
    let films = f.films(1..=10).await;
    f.watched(films[0], f.now_ms() - 1000).await;
    f.exec(
        "INSERT INTO work_related (work_id, list, position, provider, value) VALUES
             (?1, 'recommended', 0, 'tmdb', '401'), (?1, 'recommended', 1, 'tmdb', '5')",
        &[Id(&films[0])],
    )
    .await;
    f.catalog.keep_titles(&[title("movie", 401, "2020-01-01")]).await.unwrap();
    let because = f
        .catalog
        .because_you_watched(&Access::everything(), &Access::everything(), ALEX, &HashSet::new())
        .await
        .unwrap()
        .unwrap();
    assert_eq!((because.work, because.title.as_str()), (films[0], "Film 1"));
    assert_eq!(because.works[0], films[4], "TMDB's recommendation here first; the one not here never");
    assert!(!because.works.contains(&films[0]), "never the work itself");
    assert_eq!(because.works.len(), 9, "the rest, as More like this ranks them");
}

#[tokio::test]
async fn because_you_watched_leaves_out_whats_watched_left_out_or_cant_play() {
    let f = fixture().await;
    let films = f.films(1..=10).await;
    f.watched(films[0], f.now_ms() - 1000).await;
    // Watched long ago: watched still, though not what the row is of.
    f.watched(films[1], f.now_ms() - 90 * DAY_MS).await;
    f.exec("UPDATE library_works SET reachable = 0 WHERE work_id = ?1", &[Id(&films[2])]).await;
    // Left out only when the caller names it (the web's Home, for its
    // carousel); with nothing named, it's there.
    let everything = f
        .catalog
        .because_you_watched(&Access::everything(), &Access::everything(), ALEX, &HashSet::new())
        .await
        .unwrap();
    assert!(everything.unwrap().works.contains(&films[3]), "no carousel");
    let carousel = HashSet::from([films[3]]);
    let because = f
        .catalog
        .because_you_watched(&Access::everything(), &Access::everything(), ALEX, &carousel)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(because.work, films[0]);
    for (left, why) in [(films[1], "watched"), (films[2], "can't play"), (films[3], "on the carousel")] {
        assert!(!because.works.contains(&left), "{why}");
    }
    assert_eq!(because.works.len(), 6);
    // Nothing else to show: no row.
    for film in &films[4..] {
        f.exec("UPDATE library_works SET reachable = 0 WHERE work_id = ?1", &[Id(film)]).await;
    }
    assert_eq!(
        f.catalog.because_you_watched(&Access::everything(), &Access::everything(), ALEX, &carousel).await.unwrap(),
        None
    );
}

/// A library left off Home still says whether a show has been started
/// (catalog.md#a-shows-watch-state).
#[tokio::test]
async fn because_you_watched_leaves_out_a_show_started_in_a_library_home_hides() {
    let f = fixture().await;
    let (finished, _) = f.show(1, &[]).await;
    let (started, episodes) = f.show(2, &["2026-01-01", "2026-01-08"]).await;
    let hidden = Uuid::from_u128(1002);
    f.exec(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'Shows 4K', 'shows', 3, 'en', 'US', 0, 0)",
        &[Id(&hidden)],
    )
    .await;
    f.exec(
        "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable) VALUES (?1, ?2, ?2, 'show', 1, 1)",
        &[Id(&hidden), Id(&started)],
    )
    .await;
    // Its first episode is in both, its second in the hidden one alone.
    for (library, episode) in [(OTHER, episodes[0]), (hidden, episodes[0]), (hidden, episodes[1])] {
        f.exec(
            "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable)
             VALUES (?1, ?2, ?3, ?3, 'episode', 1, 1)",
            &[Id(&library), Id(&episode), Id(&started)],
        )
        .await;
        f.exec(
            "INSERT OR IGNORE INTO copies (id, work_id, origin, added, seq) VALUES (?1, ?1, 'scanned', 0, 0)",
            &[Id(&episode)],
        )
        .await;
    }
    f.exec("INSERT INTO work_ids (provider, kind, value, work_id) VALUES ('tmdb', 'show', '502', ?1)", &[Id(&started)])
        .await;
    f.exec(
        "INSERT INTO work_related (work_id, list, position, provider, value) VALUES (?1, 'recommended', 0, 'tmdb', '502')",
        &[Id(&finished)],
    )
    .await;
    let (_, seen) = f.show(3, &["2026-01-01"]).await;
    f.exec("UPDATE works SET parent_id = ?2, root_id = ?2 WHERE id = ?1", &[Id(&seen[0]), Id(&finished)]).await;
    f.watched(seen[0], f.now_ms() - 1000).await;
    let shown = Access::new(Some(vec![LIBRARY, OTHER]), Vec::new());
    let all = Access::everything();
    let row = f.catalog.because_you_watched(&shown, &all, ALEX, &HashSet::new()).await.unwrap().unwrap();
    assert_eq!(row.work, finished);
    assert!(row.works.contains(&started), "not started");
    // Its drive away in the library shown, it plays from the hidden one.
    f.exec("UPDATE library_works SET reachable = 0 WHERE library_id = ?1", &[Id(&OTHER)]).await;
    let row = f.catalog.because_you_watched(&shown, &all, ALEX, &HashSet::new()).await.unwrap();
    assert!(row.is_some_and(|row| row.works.contains(&started)), "plays");
    f.watched(episodes[1], f.now_ms() - 90 * DAY_MS).await;
    let row = f.catalog.because_you_watched(&shown, &all, ALEX, &HashSet::new()).await.unwrap();
    assert!(!row.is_some_and(|row| row.works.contains(&started)), "started where Home hides it");
}

#[tokio::test]
async fn because_you_watched_needs_something_finished_lately_that_the_profile_sees() {
    let f = fixture().await;
    let films = f.films(1..=3).await;
    assert_eq!(
        f.catalog
            .because_you_watched(&Access::everything(), &Access::everything(), ALEX, &HashSet::new())
            .await
            .unwrap(),
        None
    );
    f.watched(films[0], f.now_ms() - 61 * DAY_MS).await;
    assert_eq!(
        f.catalog
            .because_you_watched(&Access::everything(), &Access::everything(), ALEX, &HashSet::new())
            .await
            .unwrap(),
        None,
        "60 days"
    );
    f.watched(films[1], f.now_ms() - 1000).await;
    let shows_only = Access::new(Some(vec![OTHER]), Vec::new());
    assert_eq!(
        f.catalog.because_you_watched(&shows_only, &shows_only, ALEX, &HashSet::new()).await.unwrap(),
        None,
        "not seen"
    );
    let because = f
        .catalog
        .because_you_watched(&Access::everything(), &Access::everything(), ALEX, &HashSet::new())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(because.works, [films[2]], "neither film watched");
}

#[tokio::test]
async fn coming_soon_has_the_next_episode_of_each_show_followed() {
    let f = fixture().await;
    let (show, episodes) = f.show(1, &["2026-12-01", "2026-11-25", "2027-06-01"]).await;
    let (other, others) = f.show(2, &["2026-11-20"]).await;
    let (later, _) = f.show(3, &["2027-03-01"]).await;
    assert!(f.catalog.coming_soon(&Access::everything(), ALEX).await.unwrap().is_empty(), "none followed");
    for followed in [show, other, later] {
        f.listed(followed).await;
    }
    let coming = f.catalog.coming_soon(&Access::everything(), ALEX).await.unwrap();
    let shown: Vec<(Uuid, Uuid, &str)> = coming.iter().map(|c| (c.show, c.episode, c.airs.as_str())).collect();
    // The soonest first, a show once; past 90 days, nothing.
    assert_eq!(shown, [(other, others[0], "2026-11-20"), (show, episodes[1], "2026-11-25")]);
    assert_eq!((coming[1].season, coming[1].number), (None, Some(2)));
    let shows_only = Access::new(Some(vec![OTHER]), Vec::new());
    assert_eq!(f.catalog.coming_soon(&shows_only, ALEX).await.unwrap(), coming, "the shows' library, episodes in none");
    let movies_only = Access::new(Some(vec![LIBRARY]), Vec::new());
    assert!(f.catalog.coming_soon(&movies_only, ALEX).await.unwrap().is_empty(), "shows not seen");
}

#[tokio::test]
async fn coming_soon_has_a_show_requested_before_any_episode_is_here() {
    let f = fixture().await;
    let (show, episodes) = f.show(1, &["2026-11-25"]).await;
    f.exec("UPDATE library_works SET copies = 0, reachable = 0 WHERE work_id = ?1", &[Id(&show)]).await;
    f.listed(show).await;
    let coming = f.catalog.coming_soon(&Access::everything(), ALEX).await.unwrap();
    assert_eq!(coming.iter().map(|c| c.episode).collect::<Vec<_>>(), [episodes[0]], "in a library, no copy yet");
}

#[tokio::test]
async fn coming_soon_has_each_shows_first_episode_the_profiles_limits_let_through() {
    let f = fixture().await;
    let (show, episodes) = f.show(1, &["2026-11-20", "2026-11-25"]).await;
    f.listed(show).await;
    f.exec("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Scary')", &[Id(&episodes[0])]).await;
    let limited = Access::new(
        Some(vec![OTHER]),
        vec![catalog::Rule { hidden: vec!["Scary".into()], ..catalog::Rule::default() }],
    );
    let coming = f.catalog.coming_soon(&limited, ALEX).await.unwrap();
    assert_eq!(coming.iter().map(|c| c.episode).collect::<Vec<_>>(), [episodes[1]], "the next it may see");
    let coming = f.catalog.coming_soon(&Access::everything(), ALEX).await.unwrap();
    assert_eq!(coming.iter().map(|c| c.episode).collect::<Vec<_>>(), [episodes[0]]);
}

#[tokio::test]
async fn coming_soon_counts_today_in_the_servers_time_zone() {
    let f = fixture().await;
    // It's 11:06 on 2026-11-18 in UTC, and already the 19th on Kiritimati.
    let (show, _) = f.show(1, &["2026-11-18"]).await;
    f.listed(show).await;
    assert_eq!(f.catalog.coming_soon(&Access::everything(), ALEX).await.unwrap().len(), 1, "today, in UTC");
    f.context.set_zone(context::Zone::named("Pacific/Kiritimati").unwrap());
    assert!(f.catalog.coming_soon(&Access::everything(), ALEX).await.unwrap().is_empty(), "yesterday there");
}
