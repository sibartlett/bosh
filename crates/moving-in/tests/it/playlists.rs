//! Playlists moved in again (moving-in.md#moving-in-again): what the report
//! counts, and a smart one brought as a list before, once its filter
//! translates.

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use catalog::Access;
use moving_in::fake::{FakePlaylist, FakePlex};
use moving_in::{BroughtAs, PlaylistBrought, StartRequest};
use uuid::Uuid;

use crate::plex::{Server, films_playlist, four_films, without_sam};

/// A filter with no rule like it here, and one with: Arrival is from 2016.
const UNTRANSLATED: &str = "/library/sections/1/all?type=1&title%3C=The";
const TRANSLATED: &str = "/library/sections/1/all?type=1&year=2016";

fn on_plex(content: Option<&str>, items: &[&str]) -> FakePlaylist {
    let items = items.iter().map(|&i| i.to_owned()).collect();
    FakePlaylist { content: content.map(str::to_owned), ..films_playlist(items) }
}

impl Server {
    /// Moves in, again after the first time: what became of the playlist.
    async fn films_moved(&self, fake: &FakePlex, again: bool) -> PlaylistBrought {
        self.begin(fake, StartRequest { again, ..without_sam() }).await;
        self.care().await.playlists.into_iter().find(|p| p.plex_key == "602").unwrap()
    }
}

/// A title twice in a playlist on Plex is in one made here twice, and one
/// here already gets it once: the report counts them the same way, those
/// not found too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repeats_count_once_in_a_playlist_here_already() {
    let fake = FakePlex::start().await;
    let (s, [up, arrival, ..]) = four_films(&fake).await;
    fake.add_playlist(on_plex(None, &["112", "101", "112", "102", "102"]));
    let made = s.films_moved(&fake, false).await;
    assert_eq!((made.how, made.works, made.not_found), (BroughtAs::Manual, 3, 2));
    assert_eq!(s.playlist(s.profile, "Films").await.1, [up, arrival, up]);

    let again = s.films_moved(&fake, true).await;
    assert_eq!((again.how, again.works, again.not_found), (BroughtAs::FoundAgain, 2, 1));
    assert_eq!(s.playlist(s.profile, "Films").await.1, [up, arrival, up]);
}

/// A smart playlist an earlier move brought as Plex listed it is made smart
/// in place once its filter translates, unless its person changed it since:
/// theirs stays the list it is, and gets the titles it lacks.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_smart_playlist_brought_as_a_list_is_made_smart_unless_changed_here() {
    for changed in [None, Some("titles"), Some("name"), Some("titles, the clock set back")] {
        let fake = FakePlex::start().await;
        let (s, [up, arrival, alien, heat]) = four_films(&fake).await;
        fake.add_playlist(on_plex(Some(UNTRANSLATED), &["112", "101"]));
        let made = s.films_moved(&fake, false).await;
        let id = made.playlist.unwrap();
        assert_eq!((made.how, made.made_smart), (BroughtAs::AsListed, false));

        // Still a list, with one more: the move's change, not theirs.
        fake.change_playlist("602", |p| p.items.push("111".into()));
        let again = s.films_moved(&fake, true).await;
        assert_eq!((again.how, again.playlist, again.made_smart), (BroughtAs::FoundAgain, Some(id), false));
        assert_eq!(s.playlist(s.profile, "Films").await.1, [up, arrival, heat]);

        let everything = Access::everything();
        s.clock.advance(Duration::from_secs(1));
        match changed {
            Some("name") => {
                s.catalog.change_playlist(&everything, s.profile, id, Some("Ours"), None).await.unwrap();
            }
            Some(change) => {
                s.catalog.add_to_playlist(&everything, s.profile, id, &[alien], None).await.unwrap();
                if change != "titles" {
                    s.execute("UPDATE playlists SET updated = updated - 3600000").await;
                }
            }
            None => {}
        }
        fake.change_playlist("602", |p| p.content = Some(TRANSLATED.into()));
        let last = s.films_moved(&fake, true).await;
        assert_eq!(last.playlist, Some(id));
        let (here, works) = s.playlist(s.profile, if changed == Some("name") { "Ours" } else { "Films" }).await;
        match changed {
            None => {
                assert_eq!((last.how, last.made_smart), (BroughtAs::Smart, true), "{last:?}");
                assert!(here.smart());
            }
            Some(change) => {
                assert_eq!((last.how, last.made_smart), (BroughtAs::FoundAgain, false), "{change}");
                assert!(!here.smart(), "{change}");
                let theirs: &[Uuid] = if change == "name" { &[up, arrival, heat] } else { &[up, arrival, heat, alien] };
                assert_eq!(works, theirs, "{change}");
            }
        }
    }
}

/// One brought before moves kept whether it's as they left it is told by
/// when it was made and last changed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_list_an_earlier_version_brought_is_made_smart_unless_changed_here() {
    for changed in [false, true] {
        let fake = FakePlex::start().await;
        let (s, [_, arrival, _, heat]) = four_films(&fake).await;
        fake.add_playlist(on_plex(Some(UNTRANSLATED), &["101"]));
        let id = s.films_moved(&fake, false).await.playlist.unwrap();
        s.execute("UPDATE moving_in_brought SET value = json_remove(value, '$.unedited') WHERE kind = 'playlist'")
            .await;
        if changed {
            s.clock.advance(Duration::from_secs(1));
            s.catalog.add_to_playlist(&Access::everything(), s.profile, id, &[heat], None).await.unwrap();
        }
        fake.change_playlist("602", |p| p.content = Some(TRANSLATED.into()));
        let again = s.films_moved(&fake, true).await;
        assert_eq!((again.playlist, again.made_smart), (Some(id), !changed), "{again:?}");
        let (here, works) = s.playlist(s.profile, "Films").await;
        assert_eq!(here.smart(), !changed);
        if changed {
            assert_eq!(works, [arrival, heat]);
        }
    }
}

/// A title its person adds while Plex is asked about it is kept: it stays a
/// list.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_playlist_changed_as_plex_is_asked_stays_a_list() {
    let fake = FakePlex::start().await;
    let (s, [_, arrival, _, heat]) = four_films(&fake).await;
    fake.add_playlist(on_plex(Some(UNTRANSLATED), &["101"]));
    let id = s.films_moved(&fake, false).await.playlist.unwrap();
    fake.change_playlist("602", |p| p.content = Some(TRANSLATED.into()));
    fake.hold_path(Some("playlists/602/items"));
    s.begin(&fake, StartRequest { again: true, ..without_sam() }).await;
    s.asked_held(&fake).await;
    s.clock.advance(Duration::from_secs(1));
    s.catalog.add_to_playlist(&Access::everything(), s.profile, id, &[heat], None).await.unwrap();
    fake.hold_path(None);
    let care = s.care().await;
    let brought = care.playlists.iter().find(|p| p.plex_key == "602").unwrap();
    assert_eq!((brought.how, brought.made_smart), (BroughtAs::FoundAgain, false));
    let (here, works) = s.playlist(s.profile, "Films").await;
    assert_eq!((here.smart(), works), (false, vec![arrival, heat]));
    // Theirs now, so the next leaves it so too.
    assert!(!s.films_moved(&fake, true).await.made_smart);
}

/// One its person makes with the same name while Plex is asked for the
/// titles is found, and gets them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_playlist_made_here_as_plex_is_asked_is_found() {
    let fake = FakePlex::start().await;
    let (s, [up, _, _, heat]) = four_films(&fake).await;
    fake.add_playlist(on_plex(None, &["112"]));
    fake.hold_path(Some("playlists/602/items"));
    s.begin(&fake, without_sam()).await;
    s.asked_held(&fake).await;
    let theirs = s.catalog.add_playlist(&Access::everything(), s.profile, "Films", None, &[heat]).await.unwrap();
    fake.hold_path(None);
    let care = s.care().await;
    let brought = care.playlists.iter().find(|p| p.plex_key == "602").unwrap();
    assert_eq!((brought.how, brought.playlist), (BroughtAs::FoundAgain, Some(theirs.id)));
    assert_eq!(s.playlist(s.profile, "Films").await.1, [heat, up]);
}
