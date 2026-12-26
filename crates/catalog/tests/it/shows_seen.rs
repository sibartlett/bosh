//! A show is dated, and told as added or changed, by the episodes the
//! profile sees (catalog.md#access).

#![allow(clippy::unwrap_used)]

use catalog::{
    Access, Catalog, EpisodeGuess, FileFacts, Guess, LibraryChanges, NewLibrary, NewLocation, NewPart, Search,
    ShowOwnFacts, WorksFilter,
};
use uuid::Uuid;

use crate::newest_seen::limited;
use crate::tmdb_lists::Bind::{Id, Text};
use crate::tmdb_lists::{ALEX, Fixture, LIBRARY as OTHER, OTHER as SHOWS, fixture};

impl Fixture {
    /// The first, last and next dates of `show`, as `access` has them.
    async fn aired(&self, access: &Access, show: Uuid) -> [Option<String>; 3] {
        let ShowOwnFacts { first_aired, last_aired, next_aired, .. } =
            self.catalog.show_facts(access, show).await.unwrap().unwrap();
        [first_aired, last_aired, next_aired]
    }
}

#[tokio::test]
async fn a_shows_dates_are_of_the_episodes_a_profile_sees() {
    let f = fixture().await;
    let (show, episodes) = f.series(1, &[1, 2, 3, 4, 5, 6]).await;
    f.exec("UPDATE works SET date = NULL WHERE id = ?1", &[Id(&show)]).await;
    // The fixture's day is 2026-11-18.
    let dates = ["2020-01-01", "2021-01-01", "2022-01-01", "2023-01-01", "2027-01-01", "2028-01-01"];
    for (episode, date) in episodes.iter().zip(dates) {
        f.exec("UPDATE works SET date = ?2 WHERE id = ?1", &[Id(episode), Text(date)]).await;
    }
    let all = Access::everything();
    let of = |dates: [&str; 3]| dates.map(|date| (!date.is_empty()).then(|| date.to_owned()));
    for access in [&all, &limited()] {
        assert_eq!(f.aired(access, show).await, of(["2020-01-01", "2023-01-01", "2027-01-01"]));
    }
    for hidden in [0, 3, 4] {
        f.scary(episodes[hidden]).await;
    }
    assert_eq!(f.aired(&limited(), show).await, of(["2021-01-01", "2022-01-01", "2028-01-01"]));
    assert_eq!(f.aired(&all, show).await, of(["2020-01-01", "2023-01-01", "2027-01-01"]));
    for hidden in [1, 2, 5] {
        f.scary(episodes[hidden]).await;
    }
    assert_eq!(f.aired(&limited(), show).await, of(["", "", ""]));
    // Its provider's own date is the show's, whichever episodes are seen.
    f.exec("UPDATE works SET date = '2019-12-31' WHERE id = ?1", &[Id(&show)]).await;
    assert_eq!(f.aired(&limited(), show).await, of(["2019-12-31", "", ""]));
    // Specials have no say in when it began or ended, as for everyone.
    f.exec("DELETE FROM work_tags WHERE work_id = ?1", &[Id(&episodes[2])]).await;
    f.exec("UPDATE works SET \"index\" = 0 WHERE kind = 'season' AND parent_id = ?1", &[Id(&show)]).await;
    f.exec("UPDATE works SET date = NULL WHERE id = ?1", &[Id(&show)]).await;
    assert_eq!(f.aired(&limited(), show).await, of(["", "", ""]));
    assert_eq!(f.aired(&all, show).await, of(["", "", "2027-01-01"]));
}

#[tokio::test]
async fn available_and_the_shows_card_look_in_every_library_the_profile_sees() {
    let f = fixture().await;
    let (first, episodes) = f.series(1, &[1, 2]).await;
    let (second, _) = f.series(2, &[3]).await;
    // One episode plays only elsewhere. The other is here but hidden.
    f.exec("UPDATE library_works SET reachable = 0 WHERE work_id = ?1", &[Id(&episodes[0])]).await;
    f.put(OTHER, first, 1).await;
    f.put(OTHER, episodes[0], 1).await;
    f.scary(episodes[1]).await;
    let filter = WorksFilter { available: true, ..WorksFilter::default() };
    let available = async |access: &Access| {
        let page = f.catalog.library_works_filtered(access, SHOWS, None, 10, &filter).await.unwrap();
        page.items.into_iter().map(|w| (w.id, w.reachable)).collect::<Vec<_>>()
    };
    assert_eq!(available(&limited()).await, [(first, 1), (second, 1)]);
    let here = limited().narrowed(vec![SHOWS]);
    assert_eq!(available(&here).await, [(second, 1)]);
    let cards = f.catalog.work_summaries(&here, &[first, second]).await.unwrap();
    assert_eq!((cards[&first].copies, cards[&first].reachable), (1, 0));
}

/// A library of shows, filled as a scan does.
struct Scanned {
    f: Fixture,
    library: Uuid,
    location: Uuid,
}

impl Scanned {
    async fn new() -> Self {
        let f = fixture().await;
        let library = NewLibrary {
            name: "TV".into(),
            kind: "shows".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/tv".into() }],
        };
        let added = f.catalog.add_library(library).await.unwrap();
        Self { library: added.library.id, location: added.locations[0].id, f }
    }

    fn catalog(&self) -> &Catalog {
        &self.f.catalog
    }

    /// A file of `show`'s episode `number` of `season`: the episode, its
    /// season and the show.
    async fn found(&self, show: &str, season: i64, number: i64) -> [Uuid; 3] {
        let guess = Guess {
            kind: "episode",
            title: show.into(),
            year: None,
            ids: Vec::new(),
            edition: None,
            episode: Some(EpisodeGuess {
                season: Some(season),
                numbers: vec![number],
                show_folder: show.into(),
                folder: show.into(),
                ..EpisodeGuess::default()
            }),
        };
        let path = format!("{show}/S{season:02}E{number:02}.mkv");
        let file = FileFacts { path, size: 1, modified: None, version: None, fingerprint: None };
        let parts = vec![NewPart { file, position: 0 }];
        let episode = self.catalog().add_copy(self.location, parts, &guess).await.unwrap();
        let (season, show) = self.catalog().parents(&[episode]).await.unwrap()[&episode];
        [episode, season, show]
    }

    async fn mark(&self) -> i64 {
        self.catalog().change_number().await.unwrap()
    }

    /// What an app is told of the library's changes after `since`: those
    /// added and those updated, sorted, and whether something else changed.
    async fn told(&self, access: &Access, since: i64) -> (Vec<Uuid>, Vec<Uuid>, bool) {
        let changes = self.catalog().library_changes(access, self.library, since, 100).await.unwrap();
        let LibraryChanges { mut added, mut updated, more, unlisted } = changes;
        assert!(!more);
        added.sort();
        updated.sort();
        (added, updated, unlisted)
    }
}

#[tokio::test]
async fn a_visible_season_keeps_its_place_even_with_no_visible_episodes() {
    let s = Scanned::new().await;
    let [hidden, first, show] = s.found("Low Water", 1, 1).await;
    let [seen, second, _] = s.found("Low Water", 2, 1).await;
    let [later, _, _] = s.found("Low Water", 2, 2).await;
    let [_, third, _] = s.found("Low Water", 3, 1).await;
    let [_, specials, _] = s.found("Low Water", 0, 1).await;
    s.f.scary(hidden).await;
    s.f.scary(third).await;
    s.f.watched(seen, s.f.now_ms()).await;
    s.f.exec("UPDATE works SET date = '2027-01-01' WHERE id = ?1", &[Id(&later)]).await;
    s.f.exec("UPDATE works SET date = '2020-01-01' WHERE id = ?1", &[Id(&hidden)]).await;

    let seasons = s.catalog().show_seasons(&limited(), ALEX, show).await.unwrap();
    assert_eq!(seasons.iter().map(|s| s.id).collect::<Vec<_>>(), [first, second, specials]);
    let empty = &seasons[0];
    assert_eq!(empty.date, None);
    assert_eq!((empty.episodes, empty.aired, empty.copied, empty.reachable), (0, 0, 0, 0));
    assert_eq!((empty.missing, empty.watched, empty.left), (0, 0, 0));
    let next = &seasons[1];
    assert_eq!(next.date.as_deref(), Some("2027-01-01"));
    assert_eq!((next.episodes, next.aired, next.copied, next.reachable), (2, 1, 2, 2));
    assert_eq!((next.missing, next.watched, next.left), (0, 1, 0));
}

fn sorted<const N: usize>(mut works: [Uuid; N]) -> Vec<Uuid> {
    works.sort();
    works.to_vec()
}

const NONE: Vec<Uuid> = Vec::new();

/// A show that came with only episodes the profile doesn't see is told to it
/// once one it sees comes, as added; and so is a season.
#[tokio::test]
async fn a_show_is_added_with_the_first_episode_a_profile_sees() {
    let s = Scanned::new().await;
    let all = Access::everything();
    let start = s.mark().await;
    let [first, season, show] = s.found("Tide Table", 1, 1).await;
    s.f.scary(first).await;
    assert_eq!(s.told(&all, start).await, (sorted([first, season, show]), NONE, false));
    assert_eq!(s.told(&limited(), start).await, (NONE, NONE, true));

    let since = s.mark().await;
    let [second, _, _] = s.found("Tide Table", 1, 2).await;
    assert_eq!(s.told(&all, since).await, (vec![second], NONE, false));
    assert_eq!(s.told(&limited(), since).await, (sorted([second, season, show]), NONE, false));
    // In both, whenever it's asked from.
    assert_eq!(s.told(&limited(), start).await, (sorted([second, season, show]), NONE, true));

    // The next is new alone, and one in a season of its own brings that.
    let since = s.mark().await;
    let [third, _, _] = s.found("Tide Table", 1, 3).await;
    assert_eq!(s.told(&limited(), since).await, (vec![third], NONE, false));
    let since = s.mark().await;
    let [fourth, next, _] = s.found("Tide Table", 2, 1).await;
    assert_eq!(s.told(&limited(), since).await, (sorted([fourth, next]), NONE, false));
}

/// A show whose number moved with an episode the profile doesn't see hasn't
/// changed for it; one whose own title did has.
#[tokio::test]
async fn a_show_changes_with_the_episodes_a_profile_sees() {
    let s = Scanned::new().await;
    let all = Access::everything();
    let [seen, season, show] = s.found("Low Water", 1, 1).await;
    let [hidden, _, _] = s.found("Low Water", 1, 2).await;
    s.f.scary(hidden).await;
    let moved = async |works: &[Uuid]| {
        s.f.exec("UPDATE catalog_seq SET value = value + 1 WHERE id = 1", &[]).await;
        for work in works {
            s.f.exec("UPDATE works SET seq = (SELECT value FROM catalog_seq WHERE id = 1) WHERE id = ?1", &[Id(work)])
                .await;
        }
    };
    let since = s.mark().await;
    moved(&[hidden, season, show]).await;
    assert_eq!(s.told(&all, since).await, (NONE, sorted([hidden, season, show]), false));
    assert_eq!(s.told(&limited(), since).await, (NONE, NONE, true));
    let since = s.mark().await;
    moved(&[seen, hidden, season, show]).await;
    assert_eq!(s.told(&limited(), since).await, (NONE, sorted([seen, season, show]), true));
    // Whether that episode changed again since, or one it sees before.
    let since = s.mark().await;
    moved(&[hidden, season, show]).await;
    moved(&[hidden]).await;
    assert_eq!(s.told(&limited(), since).await, (NONE, NONE, true));
    let since = s.mark().await;
    moved(&[seen, season, show]).await;
    moved(&[hidden, season, show]).await;
    assert_eq!(s.told(&limited(), since).await, (NONE, sorted([seen, season, show]), true));
    let since = s.mark().await;
    moved(&[show]).await;
    assert_eq!(s.told(&limited(), since).await, (NONE, vec![show], false));
    // With every episode of it hidden, the library is read again instead.
    s.f.scary(seen).await;
    let since = s.mark().await;
    moved(&[show]).await;
    assert_eq!(s.told(&all, since).await, (NONE, vec![show], false));
    assert_eq!(s.told(&limited(), since).await, (NONE, NONE, true));
}

/// More than are listed says so, those a profile's own first episodes add
/// among them.
#[tokio::test]
async fn shows_added_by_a_first_episode_seen_count_among_those_listed() {
    let s = Scanned::new().await;
    for show in ["One", "Two"] {
        let [first, _, _] = s.found(show, 1, 1).await;
        s.f.scary(first).await;
    }
    let since = s.mark().await;
    for show in ["One", "Two"] {
        s.found(show, 1, 2).await;
    }
    for (at_most, more) in [(1, true), (3, true), (5, true), (6, false)] {
        let changes = s.catalog().library_changes(&limited(), s.library, since, at_most).await.unwrap();
        assert_eq!((changes.added.len(), changes.more), (at_most as usize, more));
    }
}

/// A search has a show play by the episodes the profile sees, and puts one
/// that plays first among equals.
#[tokio::test]
async fn a_search_puts_the_shows_that_play_for_a_profile_first() {
    let s = Scanned::new().await;
    let [hidden, _, first] = s.found("Harbour Lights", 1, 1).await;
    let [_, _, second] = s.found("Harbour Nights", 1, 1).await;
    s.f.scary(hidden).await;
    let search = Search::new(s.catalog().clone(), jobs::CpuPool::new(1));
    search.build().await.unwrap();
    // As typed, and alike enough through slips.
    for words in ["harbour", "harbuor"] {
        let found = async |access: &Access, limit| {
            let found = search.works(words, Uuid::from_u128(7), access, limit).await.unwrap();
            found.into_iter().map(|f| (f.id, f.available)).collect::<Vec<_>>()
        };
        assert_eq!(found(&Access::everything(), 10).await, [(first, true), (second, true)], "{words}");
        assert_eq!(found(&limited(), 10).await, [(second, true), (first, false)], "{words}");
        assert_eq!(found(&limited(), 1).await, [(second, true)], "{words}");
    }
}
