//! Home's carousel (catalog.md#homes-carousel): the profile's libraries
//! take turns with their latest arrivals, without what it has watched or is
//! watching.

#![allow(clippy::unwrap_used)]

use catalog::{Access, HomeArrival, Rule};
use uuid::Uuid;

use crate::tmdb_lists::Bind::{Id, Int, Text};
use crate::tmdb_lists::{ALEX, Fixture, LIBRARY as MOVIES, OTHER as SHOWS, fixture};

/// Continue Watching's cards on Home, and the carousel's titles.
const ROW: u32 = 20;
const SLIDES: usize = 6;

impl Fixture {
    /// Film `n`, in the movies library since `added`.
    pub(crate) async fn movie(&self, n: u32, added: i64) -> Uuid {
        let film = self.film(n).await;
        self.exec("UPDATE library_works SET added = ?2 WHERE work_id = ?1", &[Id(&film), Int(added)]).await;
        film
    }

    /// `work` in `library`, playing, since `added`; with a copy.
    pub(crate) async fn put(&self, library: Uuid, work: Uuid, added: i64) {
        self.exec(
            "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable, added)
             SELECT ?1, id, parent_id, root_id, kind, 1, 1, ?3 FROM works WHERE id = ?2",
            &[Id(&library), Id(&work), Int(added)],
        )
        .await;
        self.exec(
            "INSERT OR IGNORE INTO copies (id, work_id, origin, added, seq) VALUES (?1, ?1, 'scanned', 0, 0)",
            &[Id(&work)],
        )
        .await;
    }

    /// Show `n` in the shows library, with an episode of season 1 that came
    /// at each of `added`, in order: it, and they.
    pub(crate) async fn series(&self, n: u128, added: &[i64]) -> (Uuid, Vec<Uuid>) {
        let show = Uuid::from_u128(1_000_000 + n * 1000);
        let season = Uuid::from_u128(show.as_u128() + 1);
        let mut works = vec![(show, "show", None, 0), (season, "season", Some(show), 1)];
        let numbers = 1..=i64::try_from(added.len()).unwrap();
        works.extend(
            numbers.map(|n| {
                (Uuid::from_u128(show.as_u128() + 1 + u128::try_from(n).unwrap()), "episode", Some(season), n)
            }),
        );
        for (id, kind, parent, index) in &works {
            self.exec(
                "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, date, \"index\", origin, seq)
                 VALUES (?1, ?2, nullif(?3, zeroblob(16)), ?4, 'en', 'A show', 'a show', '2020-01-01', ?5, 'provider', 0)",
                &[Id(id), Text(kind), Id(&parent.unwrap_or_default()), Id(&show), Int(*index)],
            )
            .await;
        }
        let episodes: Vec<Uuid> = works[2..].iter().map(|(id, ..)| *id).collect();
        self.put(SHOWS, show, added.iter().copied().max().unwrap()).await;
        for (episode, added) in episodes.iter().zip(added) {
            self.put(SHOWS, *episode, *added).await;
        }
        (show, episodes)
    }

    /// Alex stopped part way through `work`.
    async fn begun(&self, work: Uuid) {
        self.exec(
            "INSERT INTO progress (profile_id, work_id, position, duration, updated, seq) VALUES (?1, ?2, 600000, 6000000, ?3, 1)",
            &[Id(&ALEX), Id(&work), Int(self.now_ms() - 1000)],
        )
        .await;
    }

    /// Alex's carousel over `libraries`, as `access` sees them.
    async fn carousel(&self, access: &Access, libraries: &[Uuid]) -> Vec<HomeArrival> {
        let continuing = self.catalog.continue_watching(access, access, ALEX, ROW).await.unwrap();
        self.catalog.home_arrivals(access, ALEX, libraries, &continuing, SLIDES).await.unwrap()
    }

    /// Its works, seeing everything.
    async fn slides(&self) -> Vec<Uuid> {
        works(&self.carousel(&Access::everything(), &[MOVIES, SHOWS]).await)
    }
}

fn works(arrivals: &[HomeArrival]) -> Vec<Uuid> {
    arrivals.iter().map(|arrival| arrival.work).collect()
}

#[tokio::test]
async fn libraries_take_turns_with_their_newest_and_fill_one_anothers_empty_ones() {
    let f = fixture().await;
    let film = f.movie(1, 10).await;
    let mut shows = Vec::new();
    for n in 1..=8 {
        shows.push(f.series(n, &[100 + i64::try_from(n).unwrap()]).await.0);
    }
    shows.reverse();
    // Every show came after the one film: it has a turn, and shows the rest.
    assert_eq!(f.slides().await, [film, shows[0], shows[1], shows[2], shows[3], shows[4]]);
    let (second, third) = (f.movie(2, 11).await, f.movie(3, 12).await);
    let turns = [third, shows[0], second, shows[1], film, shows[2]];
    let found = f.carousel(&Access::everything(), &[MOVIES, SHOWS]).await;
    assert_eq!(works(&found), turns);
    assert_eq!((found[0].library, found[0].season), (MOVIES, None));
    assert_eq!((found[1].library, found[1].season), (SHOWS, Some(1)));
    assert_eq!(f.carousel(&Access::everything(), &[MOVIES, SHOWS]).await, found, "the same each time");
    // The profile's own order of its libraries, and only those it shows.
    let shows_first = works(&f.carousel(&Access::everything(), &[SHOWS, MOVIES]).await);
    assert_eq!(shows_first, [shows[0], third, shows[1], second, shows[2], film]);
    assert_eq!(works(&f.carousel(&Access::everything(), &[MOVIES]).await), [third, second, film]);
}

#[tokio::test]
async fn a_title_in_several_libraries_is_shown_once() {
    let f = fixture().await;
    let more = Uuid::from_u128(1002);
    f.exec(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'Movies 4K', 'movies', 3, 'en', 'US', 0, 0)",
        &[Id(&more)],
    )
    .await;
    let mut films = Vec::new();
    for n in 1..=4 {
        let film = f.movie(n, i64::from(n)).await;
        f.put(more, film, i64::from(n)).await;
        films.push(film);
    }
    let found = f.carousel(&Access::everything(), &[MOVIES, more]).await;
    assert_eq!(works(&found), [films[3], films[2], films[1], films[0]]);
    assert_eq!(found.iter().map(|a| a.library).collect::<Vec<_>>(), [MOVIES, more, MOVIES, more], "in turn");
}

#[tokio::test]
async fn whats_watched_or_being_watched_takes_no_turn() {
    let f = fixture().await;
    let (seen, begun, taken_off, film) =
        (f.movie(4, 40).await, f.movie(3, 30).await, f.movie(2, 20).await, f.movie(1, 10).await);
    let (finished, episodes) = f.series(5, &[100, 101]).await;
    let (going, first) = f.series(4, &[90, 91]).await;
    let (put_aside, aside) = f.series(3, &[80, 81]).await;
    let (show, _) = f.series(2, &[70]).await;
    assert_eq!(f.slides().await, [seen, finished, begun, going, taken_off, put_aside], "nothing watched yet");

    f.watched(seen, f.now_ms() - 1000).await;
    f.begun(begun).await;
    f.begun(taken_off).await;
    f.watched(first[0], f.now_ms() - 1000).await;
    f.watched(aside[0], f.now_ms() - 1000).await;
    f.watched(episodes[0], f.now_ms() - 2000).await;
    f.watched(episodes[1], f.now_ms() - 1000).await;
    for work in [taken_off, put_aside] {
        f.catalog.hide_from_continue(ALEX, work, true).await.unwrap();
    }
    let all = Access::everything();
    let row = f.catalog.continue_watching(&all, &all, ALEX, ROW).await.unwrap();
    let on_it: Vec<Uuid> = row.iter().map(|c| c.show.unwrap_or(c.work)).collect();
    assert!(on_it.contains(&begun) && on_it.contains(&going) && on_it.len() == 2, "{row:?}");
    assert_eq!(f.slides().await, [film, show]);

    // A finished show's new episode is its next one, on Continue Watching.
    let next = Uuid::from_u128(finished.as_u128() + 50);
    f.exec(
        "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, date, \"index\", origin, seq)
         SELECT ?1, 'episode', parent_id, root_id, 'en', 'New', 'new', '2020-01-02', 3, 'provider', 0 FROM works WHERE id = ?2",
        &[Id(&next), Id(&episodes[1])],
    )
    .await;
    f.put(SHOWS, next, 500).await;
    let all = Access::everything();
    let row = f.catalog.continue_watching(&all, &all, ALEX, ROW).await.unwrap();
    assert!(row.iter().any(|c| c.work == next && c.next));
    assert_eq!(f.slides().await, [film, show]);

    // Another profile has watched nothing.
    let sam = Uuid::from_u128(0xb0);
    let other = f.catalog.home_arrivals(&Access::everything(), sam, &[MOVIES, SHOWS], &[], SLIDES).await.unwrap();
    assert_eq!(works(&other)[..2], [seen, finished]);
}

#[tokio::test]
async fn shows_past_a_long_run_of_watched_ones_still_get_their_turns() {
    let f = fixture().await;
    let (older, _) = f.series(500, &[1]).await;
    for n in 0..60 {
        let (_, episodes) = f.series(n, &[1000 + i64::try_from(n).unwrap()]).await;
        f.watched(episodes[0], f.now_ms() - 1000).await;
    }
    assert_eq!(f.slides().await, [older]);
}

#[tokio::test]
async fn a_title_the_profiles_limits_hide_takes_no_turn() {
    let f = fixture().await;
    let (scary, film) = (f.movie(2, 20).await, f.movie(1, 10).await);
    let (hidden, _) = f.series(3, &[300]).await;
    // Its newest episode hidden, a show is as new as the one before it.
    let (partly, episodes) = f.series(2, &[100, 250]).await;
    let (show, _) = f.series(1, &[200]).await;
    for work in [scary, hidden, episodes[1]] {
        f.exec("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Scary')", &[Id(&work)]).await;
    }
    let limited = Access::new(None, vec![Rule { hidden: vec!["Scary".into()], ..Rule::default() }]);
    assert_eq!(works(&f.carousel(&limited, &[MOVIES, SHOWS]).await), [film, show, partly]);
    // However many come between them: here, six shows as new as they look.
    let mut others = Vec::new();
    for n in 10..16 {
        others.push(f.series(n, &[210 + i64::try_from(n).unwrap()]).await.0);
    }
    others.reverse();
    assert_eq!(works(&f.carousel(&limited, &[SHOWS]).await), others);
    // A library it doesn't see has no turn, though it's asked for.
    let movies_only = Access::new(Some(vec![MOVIES]), limited.rules().to_vec());
    assert_eq!(works(&f.carousel(&movies_only, &[MOVIES, SHOWS]).await), [film]);
}

#[tokio::test]
async fn a_shows_arrival_uses_its_newest_visible_episode_in_that_library() {
    let f = fixture().await;
    let (show, episodes) = f.series(1, &[10, 30]).await;
    let (other, _) = f.series(2, &[20]).await;
    let more = Uuid::from_u128(1002);
    f.exec(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'TV 4K', 'shows', 3, 'en', 'US', 0, 0)",
        &[Id(&more)],
    )
    .await;
    f.put(more, show, 40).await;
    f.put(more, episodes[0], 40).await;
    f.scary(episodes[1]).await;
    let limited = Access::new(Some(vec![SHOWS]), crate::newest_seen::limited().rules().to_vec());
    let found = f.carousel(&limited, &[SHOWS, more]).await;
    assert_eq!(works(&found), [other, show]);
    assert_eq!((found[1].library, found[1].added), (SHOWS, 10));
}

#[tokio::test]
async fn later_libraries_take_a_turn_before_an_earlier_one_takes_a_second() {
    let f = fixture().await;
    let mut libraries = vec![MOVIES];
    let first = f.movie(1, 100).await;
    let second = f.movie(2, 90).await;
    let third = f.movie(3, 80).await;
    let mut expected = vec![first];
    for n in 1_u32..=12 {
        let library = Uuid::from_u128(2000 + u128::from(n));
        f.exec(
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, ?2, 'movies', ?3, 'en', 'US', 0, 0)",
            &[Id(&library), Text(&format!("Movies {n}")), Int(2 + i64::from(n))],
        )
        .await;
        libraries.push(library);
        // Some are empty, others hold only the same first choice.
        if n % 2 == 0 {
            f.put(library, first, 100).await;
        }
        if n % 3 == 0 {
            let other = f.movie(n + 3, 0).await;
            f.put(library, other, 10).await;
            expected.push(other);
        }
    }
    expected.push(second);
    let access = Access::everything();
    let arrivals = f.carousel(&access, &libraries).await;
    assert_eq!(works(&arrivals), expected);
    let more = f.catalog.home_arrivals(&access, ALEX, &libraries, &[], 7).await.unwrap();
    expected.push(third);
    assert_eq!(works(&more), expected);
    assert!(f.catalog.home_arrivals(&access, ALEX, &libraries, &[], 0).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_movie_rows_limit_comes_after_access_and_ties_use_the_work_id() {
    let f = fixture().await;
    let mut expected = Vec::new();
    for n in 1..=40 {
        let movie = f.movie(n, 10).await;
        if n % 5 == 0 {
            f.scary(movie).await;
        } else {
            expected.push(movie);
        }
    }
    expected.reverse();
    expected.truncate(30);
    let access = crate::newest_seen::limited();
    let recent = f.catalog.recently_added(&access, MOVIES, None, 30).await.unwrap();
    assert_eq!(recent.into_iter().map(|w| w.id).collect::<Vec<_>>(), expected);
    let shows_only = Access::new(Some(vec![SHOWS]), access.rules().to_vec());
    assert!(f.catalog.recently_added(&shows_only, MOVIES, None, 30).await.unwrap().is_empty());
}
