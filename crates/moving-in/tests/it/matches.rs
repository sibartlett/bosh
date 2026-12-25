//! Plex's matches, brought with matches and edits (moving-in.md#matches):
//! put on the works before they're fetched, and in place of what a work was
//! matched to here, unless someone chose that here.

#![allow(clippy::unwrap_used)]

use integrations::Role;
use metadata_tmdb::fake::{FakeEpisode, FakeMovie, FakeSeason, FakeShow, FakeTmdb};
use moving_in::fake::{FakeCollection, FakePlex, FakeState, FakeTitle};
use moving_in::{Bring, MOVE, MoveStateName, StartRequest};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::plex::{Server, server_with, without_sam};
use crate::setup::title;

const KEY: &str = "0123456789abcdef0123456789abcdef";

/// The film Bosh takes "Arrival (2016)" for, and the one Plex was told it
/// is.
const BY_NAME: &str = "329865";
const ON_PLEX: &str = "7001";

async fn tmdb() -> FakeTmdb {
    let films = vec![
        FakeMovie {
            imdb: Some("tt2543164"),
            popularity: 50.0,
            votes: 9000,
            ..FakeMovie::new(329_865, "Arrival", "2016-11-10")
        },
        FakeMovie { imdb: Some("tt7001001"), ..FakeMovie::new(7001, "The Arrival of Wang", "2011-09-08") },
        FakeMovie { imdb: Some("tt7002001"), ..FakeMovie::new(7002, "Arrival II", "1998-11-06") },
        FakeMovie { imdb: Some("tt0087182"), votes: 900, ..FakeMovie::new(841, "Dune", "1984-12-14") },
        FakeMovie { imdb: Some("tt1160419"), votes: 9000, ..FakeMovie::new(438_631, "Dune", "2021-09-15") },
    ];
    let fake = FakeTmdb::start(KEY, films).await;
    let season = |name| FakeSeason { number: 1, episodes: vec![FakeEpisode::new(1, name, "2022-02-18")] };
    fake.add_show(FakeShow {
        tvdb: Some(371_980),
        imdb: Some("tt11280740"),
        popularity: 50.0,
        votes: 2000,
        seasons: vec![season("Good News About Hell")],
        ..FakeShow::new(95_396, "Severance", "2022-02-18")
    });
    fake.add_show(FakeShow {
        tvdb: Some(80_001),
        imdb: Some("tt8000100"),
        seasons: vec![season("The Cut")],
        ..FakeShow::new(8001, "Severance: The Cut", "2006-01-01")
    });
    fake
}

/// The film at `Films/Arrival (2016)`, matched on Plex as `guids` say.
fn arrival(guids: &[&str]) -> FakeTitle {
    let file = Some(("/plex/media/Films/Arrival (2016)/Arrival (2016).mkv", 7));
    FakeTitle { guids: guids.iter().map(|g| (*g).to_owned()).collect(), ..title("1", "101", 1, "Arrival", "", file) }
}

/// A film of Plex's in Films, at `Films/{file}` as this server sees it, of
/// `size` bytes.
fn film(key: &str, name: &str, guids: &[&str], file: &str, size: i64) -> FakeTitle {
    let path = format!("/plex/media/Films/{file}");
    FakeTitle {
        guids: guids.iter().map(|g| (*g).to_owned()).collect(),
        ..title("1", key, 1, name, "", Some((&path, size)))
    }
}

/// What Plex says of a film in several `files` in Films, each with its size.
fn files(files: &[(&str, i64)]) -> Value {
    let file =
        |(file, size): &(&str, i64)| json!({ "Part": [{ "file": format!("/plex/media/Films/{file}"), "size": size }] });
    json!({ "Media": files.iter().map(file).collect::<Vec<_>>() })
}

/// The library TV with the first episode of Severance, whose show Plex
/// matched as `guids` say.
fn severance(fake: &FakePlex, guids: &[&str]) {
    fake.add_section("2", "show", "TV", "/plex/media/TV");
    let guids = guids.iter().map(|g| (*g).to_owned()).collect();
    fake.add_title(FakeTitle { guids, ..title("2", "201", 2, "Severance", "", None) });
    let file = Some(("/plex/media/TV/Severance/Season 01/Severance - S01E01.mkv", 3));
    let episode = title("2", "202", 4, "Good News About Hell", "tvdb://8573281", file);
    fake.add_title(FakeTitle { show: Some("201".to_owned()), season: Some(1), episode: Some(1), ..episode });
}

/// Plex with Films, and Arrival in it matched as `guids` say.
async fn plex_with(guids: &[&str]) -> FakePlex {
    let fake = FakePlex::start().await;
    fake.add_section("1", "movie", "Films", "/plex/media/Films");
    fake.add_title(arrival(guids));
    fake
}

/// Matches Arrival to `guid` on Plex, as someone fixing it there does.
fn rematched(fake: &FakePlex, guid: &str) {
    fake.set_extra("101", json!({ "Guid": [{ "id": guid }] }));
}

const ARRIVAL: &str = "Arrival (2016).mkv";
const ARRIVAL_AT: (&str, i64) = ("Arrival (2016)/Arrival (2016).mkv", 7);
const EPISODE: &str = "S01E01.mkv";

impl Server {
    /// Connects TMDB, as an administrator adding its key does.
    async fn connect(&self) {
        let tmdb = self.connections.registry().get("tmdb").unwrap().clone();
        let settings = serde_json::json!({ "api_key": KEY });
        let added = self.connections.store().create(tmdb.as_ref(), "TMDB", &[Role::MetadataProvider], settings);
        self.connections.open(added.await.unwrap().id).await.unwrap();
    }

    /// Matches what's waiting, as its job does.
    async fn match_all(&self) {
        let matcher = metadata::Matcher::new(self.context.clone(), self.catalog.clone(), self.connections.clone());
        matcher.match_all(|| false).await.unwrap();
    }

    /// Moves in with everything chosen, to its end: what became of the
    /// matches, as the report says it.
    async fn moved(&self, fake: &FakePlex) -> Value {
        self.moved_with(fake, without_sam()).await
    }

    async fn moved_with(&self, fake: &FakePlex, request: StartRequest) -> Value {
        self.signed_in(fake).await;
        if !request.again {
            let _ = self.plan().await;
        }
        self.moving_in.start(self.account, self.profile, request).await.unwrap();
        self.until(MoveStateName::Finished).await;
        self.moving_in.report().await.unwrap().unwrap()["care"]["matches"].clone()
    }

    /// Waits for `happened`, without passing time.
    async fn soon(&self, what: &str, happened: impl AsyncFn() -> bool) {
        for _ in 0..2000 {
            if happened().await {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        panic!("not in 10 seconds: {what}");
    }

    /// Lets a move go on until it has asked `tmdb` something, in vain, and
    /// waits to ask again.
    async fn until_asked(&self, tmdb: &FakeTmdb) {
        let asked = tmdb.requests();
        for _ in 0..400 {
            if tmdb.requests() > asked {
                let running = async || self.jobs.list(50).await.unwrap().iter().any(|j| j.kind == MOVE && j.running);
                return self.soon("the look ends", async || !running().await).await;
            }
            self.clock.advance(std::time::Duration::from_secs(1));
            self.jobs.wake();
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("TMDB wasn't asked");
    }

    async fn again(&self, fake: &FakePlex) -> Value {
        self.moved_with(fake, StartRequest { again: true, ..StartRequest::default() }).await
    }

    /// Puts `files` (paths and what's in them) in Films and reads them.
    async fn films(&self, files: &[(&str, &str)]) {
        for (file, bytes) in files {
            let path = self.media.path().join("Films").join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        let library = self.catalog.library(self.library_named("Films").await).await.unwrap().unwrap();
        let scanner = scan::Scanner::new(self.context.clone(), self.catalog.clone(), self.connections.clone());
        scanner.scan(library.locations[0].id, || false).await.unwrap();
    }

    /// Matches `work` by hand to TMDB's `id`, as Fix the match does.
    async fn fix(&self, work: Uuid, id: &str) {
        let fixed = metadata::fix::rematch(&self.catalog, &self.connections, work, "tmdb", id).await.unwrap();
        assert_eq!(fixed, metadata::fix::Fixed::Matched);
    }

    /// Marks `work` watched here by the profile moving in.
    async fn watch(&self, work: Uuid) {
        let mut tx = self.db.write().await.unwrap();
        let watched =
            "INSERT INTO work_states (profile_id, work_id, watched, times_watched, seq) VALUES (?1, ?2, 1, 1, 1)";
        sqlx::query(watched).bind(self.profile).bind(work).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn has_watched(&self, work: Uuid) -> bool {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM work_states WHERE work_id = ?1 AND profile_id = ?2 AND watched)",
        )
        .bind(work)
        .bind(self.profile)
        .fetch_one(self.db.read())
        .await
        .unwrap()
    }

    /// The work the file `name` is in, by its show for an episode's: its id
    /// and title, its TMDB id, and whether its match is the owner's.
    async fn matched(&self, name: &str) -> (Uuid, String, Option<String>, bool) {
        sqlx::query_as(
            "SELECT r.id, r.title, (SELECT value FROM work_ids WHERE work_id = r.id AND provider = 'tmdb'),
                    r.match_by_owner OR (r.kind = 'movie' AND c.work_by_owner)
             FROM files f JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id
             JOIN works w ON w.id = c.work_id JOIN works r ON r.id = w.root_id
             WHERE f.path LIKE '%' || ?1",
        )
        .bind(name)
        .fetch_one(self.db.read())
        .await
        .unwrap()
    }
}

/// A film matched by its name here, and to another on Plex, takes Plex's
/// match, as one chosen by hand.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_film_plex_matched_differently_takes_its_match() {
    let (fake, tmdb) = (plex_with(&["imdb://tt7001001", "tmdb://7001"]).await, tmdb().await);
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.connect().await;
    s.match_all().await;
    assert_eq!(s.matched(ARRIVAL).await, (s.arrival, "Arrival".into(), Some(BY_NAME.into()), false));

    let matches = s.moved(&fake).await;
    let now = s.matched(ARRIVAL).await;
    assert_eq!(now, (s.arrival, "The Arrival of Wang".into(), Some(ON_PLEX.into()), true));
    assert_eq!(matches, json!({ "matched": 1, "changed": 1, "kept_here": 0 }));
}

/// A show's match is the show's: its episodes follow, watch state with
/// them, in a library made by the move and in one made before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shows_episodes_follow_its_match() {
    for before in [false, true] {
        let (fake, tmdb) = (plex_with(&["tmdb://329865"]).await, tmdb().await);
        severance(&fake, &["tvdb://80001"]);
        fake.watched("1", "202", FakeState { views: 1, last_viewed: Some(1_790_000_000), ..FakeState::default() });
        let s = server_with(&fake, None, Some(&tmdb)).await;
        s.connect().await;
        if before {
            // Moved in without matches: the show is matched by its name.
            let bring = Bring { matches_and_edits: false, ..Bring::default() };
            let matches = s.moved_with(&fake, StartRequest { bring: Some(bring), ..without_sam() }).await;
            assert_eq!(matches, json!({ "matched": 0, "changed": 0, "kept_here": 0 }), "not chosen, not looked at");
            s.match_all().await;
            assert_eq!(s.matched(EPISODE).await.2.as_deref(), Some("95396"));
            s.execute("DELETE FROM moving_in_runs").await;
        }
        let matches = s.moved(&fake).await;
        let (show, name, id, by_owner) = s.matched(EPISODE).await;
        assert_eq!((name.as_str(), id.as_deref(), by_owner), ("Severance: The Cut", Some("8001"), true), "{before}");
        assert_eq!(matches["matched"], 2, "{before}: {matches}");
        let episode: (Uuid, String) =
            sqlx::query_as("SELECT w.id, w.title FROM works w JOIN copies c ON c.work_id = w.id WHERE w.root_id = ?1")
                .bind(show)
                .fetch_one(s.db.read())
                .await
                .unwrap();
        assert_eq!(episode.1, "The Cut");
        assert!(s.has_watched(episode.0).await, "{before}: watched on Plex, whatever it's matched to");
    }
}

/// Without a key for TMDB, Plex's match waits on the work, and it's
/// fetched by it, not looked for by name, once there's one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_match_waits_for_a_key() {
    let (fake, tmdb) = (plex_with(&["tmdb://7001"]).await, tmdb().await);
    severance(&fake, &["imdb://tt8000100"]);
    let s = server_with(&fake, None, Some(&tmdb)).await;
    let matches = s.moved(&fake).await;
    assert_eq!(matches, json!({ "matched": 2, "changed": 0, "kept_here": 0 }));
    assert_eq!(s.matched(ARRIVAL).await, (s.arrival, "Arrival".into(), Some(ON_PLEX.into()), true));
    assert_eq!(tmdb.requests(), 0);

    s.connect().await;
    s.match_all().await;
    assert_eq!(s.matched(ARRIVAL).await.1, "The Arrival of Wang");
    assert_eq!(s.matched(EPISODE).await.1, "Severance: The Cut");
    assert!(!tmdb.paths().iter().any(|p| p.contains("search")), "{:?}", tmdb.paths());
}

/// What someone chose here stays, on the first move and the next: a match
/// made by hand, and "don't match".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_choice_made_here_stays() {
    let (fake, tmdb) = (plex_with(&["tmdb://7001"]).await, tmdb().await);
    fake.add_title(film("102", "Dune", &["tmdb://438631"], "Dune/Dune.mkv", 4));
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.films(&[("Dune/Dune.mkv", "dune")]).await;
    s.connect().await;
    s.fix(s.arrival, "7002").await;
    let dune = s.matched("Dune.mkv").await.0;
    let waiting = s.catalog.unmatched_works(s.library_named("Films").await, "movie", 0, None, 10).await.unwrap();
    let work = waiting.iter().find(|w| w.id == dune).unwrap();
    assert!(s.catalog.make_owners_own(work).await.unwrap());
    for again in [false, true] {
        let matches = if again { s.again(&fake).await } else { s.moved(&fake).await };
        assert_eq!(matches, json!({ "matched": 0, "changed": 0, "kept_here": 2 }));
        assert_eq!(s.matched(ARRIVAL).await.2.as_deref(), Some("7002"));
        assert_eq!(s.matched("Dune.mkv").await.2, None);
    }
}

/// Moving in again leaves a match changed here since the last move, and
/// brings one changed on Plex since, where the last move's still stands.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moving_in_again_brings_what_changed_on_plex_alone() {
    let (fake, tmdb) = (plex_with(&["tmdb://7001"]).await, tmdb().await);
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.connect().await;
    s.match_all().await;
    s.moved(&fake).await;
    rematched(&fake, "tmdb://7002");
    let matches = s.again(&fake).await;
    assert_eq!(matches, json!({ "matched": 1, "changed": 1, "kept_here": 0 }));
    assert_eq!(s.matched(ARRIVAL).await.2.as_deref(), Some("7002"));
    // Brought already: nothing changes, and TMDB isn't asked of it again.
    let asked = tmdb.requests();
    let matches = s.again(&fake).await;
    assert_eq!(matches, json!({ "matched": 1, "changed": 0, "kept_here": 0 }));
    assert_eq!(tmdb.requests(), asked);

    s.fix(s.arrival, BY_NAME).await;
    for guid in ["tmdb://7002", "tmdb://7001"] {
        rematched(&fake, guid);
        let matches = s.again(&fake).await;
        assert_eq!(matches, json!({ "matched": 0, "changed": 0, "kept_here": 1 }), "{guid}");
        assert_eq!(s.matched(ARRIVAL).await.2.as_deref(), Some(BY_NAME), "{guid}");
    }
}

/// An id TMDB doesn't know leaves a work as it was matched here, or to be
/// matched by its name; another of Plex's ids it does know is enough.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_match_tmdb_doesnt_know_is_told_and_left_to_bosh() {
    for matched in [false, true] {
        for (guids, takes) in
            [(&["tmdb://999"][..], None), (&["tvdb://555"], None), (&["tmdb://999", "imdb://tt7001001"], Some(ON_PLEX))]
        {
            let (fake, tmdb) = (plex_with(guids).await, tmdb().await);
            let s = server_with(&fake, None, Some(&tmdb)).await;
            s.connect().await;
            if matched {
                s.match_all().await;
            }
            let matches = s.moved(&fake).await;
            let (_, _, id, by_owner) = s.matched(ARRIVAL).await;
            let case = format!("{matched} {guids:?}: {matches}");
            match takes {
                Some(takes) => {
                    assert_eq!((id.as_deref(), by_owner), (Some(takes), true), "{case}");
                    assert_eq!(matches["matched"], 1, "{case}");
                }
                None => {
                    let not_kept = json!([{ "why": "unknown", "count": 1, "titles": ["Arrival"] }]);
                    assert_eq!(matches["not_kept"], not_kept, "{case}");
                    s.match_all().await;
                    let (_, _, id, by_owner) = s.matched(ARRIVAL).await;
                    assert_eq!((id.as_deref(), by_owner), (Some(BY_NAME), false), "{case}");
                }
            }
        }
    }
}

/// What TMDB didn't know once is asked for again when moving in again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_match_tmdb_learns_of_comes_the_next_time() {
    let (fake, tmdb) = (plex_with(&["tmdb://329865"]).await, tmdb().await);
    severance(&fake, &["tmdb://8002"]);
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.connect().await;
    let matches = s.moved(&fake).await;
    assert_eq!(matches["not_kept"][0]["why"], "unknown", "{matches}");
    s.match_all().await;
    assert_eq!(s.matched(EPISODE).await.2.as_deref(), Some("95396"));
    tmdb.add_show(FakeShow::new(8002, "Severance, Again", "2025-01-17"));
    let matches = s.again(&fake).await;
    assert_eq!(matches, json!({ "matched": 2, "changed": 1, "kept_here": 0 }));
    assert_eq!(s.matched(EPISODE).await.2.as_deref(), Some("8002"));
}

/// Two of Plex's films with one file, as when two of its libraries read a
/// folder, matched differently there: one's match is taken, the work's own
/// first, and the other is told.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_films_with_one_file_take_one_match() {
    for (other, takes, matched) in
        [("tmdb://7002", ON_PLEX, 1), ("tmdb://329865", BY_NAME, 1), ("none://1", ON_PLEX, 1)]
    {
        let (fake, tmdb) = (plex_with(&["tmdb://7001"]).await, tmdb().await);
        fake.add_title(film("102", "Arrival", &[other], "Arrival (2016)/Arrival (2016).mkv", 7));
        let s = server_with(&fake, None, Some(&tmdb)).await;
        s.connect().await;
        s.match_all().await;
        s.watch(s.arrival).await;
        let matches = s.moved(&fake).await;
        assert_eq!(matches["matched"], matched, "{other}: {matches}");
        let why = if other == "none://1" { Value::Null } else { "together".into() };
        assert_eq!(matches["not_kept"][0]["why"], why, "{other}: {matches}");
        let (work, _, id, _) = s.matched(ARRIVAL).await;
        assert_eq!((work, id.as_deref()), (s.arrival, Some(takes)), "{other}");
        assert!(s.has_watched(work).await, "{other}");
    }
}

/// A title whose file isn't here is found by its ids on the works as they
/// are matched after: not on one that had them before, and on one that has
/// them now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_with_no_file_here_is_found_by_the_matches_brought() {
    for (id, found) in [("tmdb://329865", false), ("tmdb://7001", true)] {
        for key in [true, false] {
            let (fake, tmdb) = (plex_with(&["tmdb://7001"]).await, tmdb().await);
            fake.add_title(film("102", "In 4K", &[id], "Elsewhere/In 4K.mkv", 99));
            fake.watched("1", "102", FakeState { views: 1, last_viewed: Some(1_790_000_000), ..FakeState::default() });
            let s = server_with(&fake, None, Some(&tmdb)).await;
            if key {
                s.connect().await;
                s.match_all().await;
            }
            let matches = s.moved(&fake).await;
            assert_eq!(matches["matched"], 1, "{id} {key}: {matches}");
            assert_eq!(s.has_watched(s.matched(ARRIVAL).await.0).await, found, "{id} {key}");
        }
    }
}

/// Two of Plex's films with one match, one work here: each is known as
/// brought, so one matched again on Plex since is told from a choice made
/// here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_title_of_a_work_is_known_as_brought() {
    let (fake, tmdb) = (plex_with(&["tmdb://7001"]).await, tmdb().await);
    let second = "Arrival (2016)/Arrival (2016) - Second.mkv";
    fake.add_title(film("102", "In 4K", &["tmdb://7001"], second, 6));
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.films(&[(second, "second")]).await;
    s.connect().await;
    s.match_all().await;
    assert_eq!(s.moved(&fake).await, json!({ "matched": 2, "changed": 2, "kept_here": 0 }));
    fake.set_extra("102", json!({ "Guid": [{ "id": "tmdb://7002" }] }));
    let matches = s.again(&fake).await;
    assert_eq!((&matches["matched"], &matches["kept_here"]), (&json!(2), &json!(0)), "{matches}");
    assert_eq!(s.matched(ARRIVAL).await.2.as_deref(), Some(ON_PLEX));
    assert_eq!(s.matched("Second.mkv").await.2.as_deref(), Some("7002"));
}

/// A film looked for in vain by an id in its name takes the ids Plex has
/// besides, on its own or joining another that waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_film_looked_for_in_vain_takes_the_rest_of_plexs_ids() {
    for joins in [false, true] {
        let (fake, tmdb) = (plex_with(&["tmdb://7001", "imdb://tt9990001"]).await, tmdb().await);
        let file = "Wang {imdb-tt9990001}/Wang {imdb-tt9990001}.mkv";
        if !joins {
            fake.add_title(film("101", "Wang", &["tmdb://7001", "imdb://tt9990001"], file, 4));
        }
        let s = server_with(&fake, None, Some(&tmdb)).await;
        s.films(&[(file, "wang")]).await;
        let named = "Wang {imdb-tt9990001}.mkv";
        // Looked for in vain, and Arrival not yet.
        s.execute(
            "INSERT INTO match_attempts (work_id, provider, tried, candidates)
             SELECT id, 'tmdb', 9e15, '[]' FROM works WHERE title LIKE 'Wang%'",
        )
        .await;
        let matches = s.moved(&fake).await;
        s.connect().await;
        s.match_all().await;
        assert_eq!(matches["matched"], 1, "{joins}: {matches}");
        assert_eq!(s.matched(named).await.2.as_deref(), Some(ON_PLEX), "{joins}");
    }
}

/// An older agent's guid is a match; one of no agent's isn't, and leaves
/// the work to Bosh, without a word.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_an_agents_guid_is_a_match() {
    for (guid, takes) in [
        ("com.plexapp.agents.imdb://tt7001001?lang=en", Some(ON_PLEX)),
        ("com.plexapp.agents.themoviedb://7001?lang=en", Some(ON_PLEX)),
        ("local://101", None),
        ("com.plexapp.agents.none://abc?lang=xn", None),
        ("tv.plex.agents.none://101", None),
    ] {
        let (fake, tmdb) = (plex_with(&[]).await, tmdb().await);
        fake.set_extra("101", json!({ "guid": guid }));
        let s = server_with(&fake, None, Some(&tmdb)).await;
        s.connect().await;
        s.match_all().await;
        let matches = s.moved(&fake).await;
        assert_eq!(s.matched(ARRIVAL).await.2.as_deref(), Some(takes.unwrap_or(BY_NAME)), "{guid}");
        assert_eq!(
            matches,
            json!({ "matched": i32::from(takes.is_some()), "changed": i32::from(takes.is_some()), "kept_here": 0 }),
            "{guid}"
        );
    }
}

/// Two of Plex's films that are one here part, each with who watched it;
/// with a key for TMDB and without.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_films_that_are_one_here_part() {
    for key in [true, false] {
        let (fake, tmdb) = (plex_with(&["tmdb://329865"]).await, tmdb().await);
        let second = "Arrival (2016)/Arrival (2016) - Second.mkv";
        fake.add_title(film("102", "The Arrival of Wang", &["tmdb://7001"], second, 6));
        fake.watched("1", "102", FakeState { views: 1, last_viewed: Some(1_790_000_000), ..FakeState::default() });
        fake.add_collection(FakeCollection {
            section: "1".into(),
            rating_key: "501".into(),
            title: "Wang".into(),
            items: vec!["102".into()],
            ..FakeCollection::default()
        });
        let s = server_with(&fake, None, Some(&tmdb)).await;
        s.films(&[(second, "second")]).await;
        if key {
            s.connect().await;
            s.match_all().await;
        }
        assert_eq!(s.matched("Second.mkv").await.0, s.arrival, "one film here");
        let kids = "INSERT INTO work_tags (work_id, kind, value, position) SELECT id, 'label', 'Kids', 0 FROM works
                    WHERE kind = 'movie'";
        s.execute(kids).await;

        let matches = s.moved(&fake).await;
        assert_eq!(matches["matched"], 2, "{key}: {matches}");
        let (first, second) = (s.matched(ARRIVAL).await, s.matched("Second.mkv").await);
        assert_eq!((first.2.as_deref(), second.2.as_deref()), (Some(BY_NAME), Some(ON_PLEX)), "{key}");
        assert_eq!((s.has_watched(first.0).await, s.has_watched(second.0).await), (false, true), "{key}");
        let listed: Vec<Uuid> =
            sqlx::query_scalar("SELECT work_id FROM collection_works").fetch_all(s.db.read()).await.unwrap();
        assert_eq!(listed, [second.0], "{key}");
        let labelled: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM work_tags WHERE kind = 'label' AND value = 'Kids'")
                .fetch_one(s.db.read())
                .await
                .unwrap();
        assert_eq!(labelled, 2, "{key}: the one that leaves keeps it");
    }
}

/// One of Plex's films that's two here joins, and what was here of both is
/// kept; so do two of Plex's with one match.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_film_that_is_two_here_joins() {
    for one in [true, false] {
        let (fake, tmdb) = (FakePlex::start().await, tmdb().await);
        fake.add_section("1", "movie", "Films", "/plex/media/Films");
        let other = "Wang/Wang.mkv";
        if one {
            fake.add_title(FakeTitle { extra: files(&[ARRIVAL_AT, (other, 4)]), ..arrival(&["tmdb://7001"]) });
        } else {
            fake.add_title(arrival(&["tmdb://7001"]));
            fake.add_title(film("102", "Wang", &["imdb://tt7001001", "tmdb://7001"], other, 4));
        }
        let s = server_with(&fake, None, Some(&tmdb)).await;
        s.films(&[(other, "wang")]).await;
        s.connect().await;
        s.match_all().await;
        assert_ne!(s.matched("Wang.mkv").await.0, s.arrival, "two here");
        let matches = s.moved(&fake).await;
        let (first, second) = (s.matched(ARRIVAL).await, s.matched("Wang.mkv").await);
        assert_eq!((first.0, first.2.as_deref()), (second.0, Some(ON_PLEX)), "{one}");
        assert_eq!(matches["matched"], if one { 1 } else { 2 }, "{one}: {matches}");
        assert_eq!(matches["changed"], 1, "the other waited for its match: {one}: {matches}");
        let films: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM works WHERE kind = 'movie'").fetch_one(s.db.read()).await.unwrap();
        assert_eq!(films, 1, "{one}");
    }
}

/// Films matched to each other's match here end as Plex has them, never as
/// one, each with who watched it here; so does one whose match is on a film
/// that's to change first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn films_that_swap_matches_stay_two() {
    for (dune, arrives_as) in [("329865", "438631"), ("7002", "438631")] {
        let (fake, tmdb) = (plex_with(&[&format!("tmdb://{arrives_as}")]).await, tmdb().await);
        let file = "Dune (2021)/Dune (2021).mkv";
        fake.add_title(film("102", "Dune", &[&format!("tmdb://{dune}")], file, 4));
        let s = server_with(&fake, None, Some(&tmdb)).await;
        s.films(&[(file, "dune")]).await;
        s.connect().await;
        s.match_all().await;
        let (work, _, was, _) = s.matched("Dune (2021).mkv").await;
        assert_eq!(was.as_deref(), Some("438631"));
        s.watch(work).await;
        let matches = s.moved(&fake).await;
        assert_eq!(matches["matched"], 2, "{matches}");
        let (first, second) = (s.matched(ARRIVAL).await, s.matched("Dune (2021).mkv").await);
        assert_eq!((first.2.as_deref(), second.2.as_deref()), (Some(arrives_as), Some(dune)));
        assert_eq!((s.has_watched(first.0).await, s.has_watched(second.0).await), (false, true), "{dune}");
    }
}

/// Shows matched to each other's match here end as Plex has them, too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shows_that_swap_matches_stay_two() {
    let (fake, tmdb) = (plex_with(&["tmdb://329865"]).await, tmdb().await);
    severance(&fake, &["tmdb://8001"]);
    fake.add_title(title("2", "301", 2, "Severance: The Cut", "tmdb://95396", None));
    let file = "/plex/media/TV/Severance The Cut/Season 01/The Cut - S01E01.mkv";
    let episode = title("2", "302", 4, "The Cut", "tvdb://1", Some((file, 3)));
    fake.add_title(FakeTitle { show: Some("301".to_owned()), season: Some(1), episode: Some(1), ..episode });
    let s = server_with(&fake, None, Some(&tmdb)).await;
    let folder = s.media.path().join("TV/Severance The Cut/Season 01");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("The Cut - S01E01.mkv"), b"cut").unwrap();
    s.connect().await;
    let bring = Bring { matches_and_edits: false, ..Bring::default() };
    s.moved_with(&fake, StartRequest { bring: Some(bring), ..without_sam() }).await;
    s.match_all().await;
    let ids = async || {
        let (first, second) = (s.matched("Severance - S01E01.mkv").await, s.matched("The Cut - S01E01.mkv").await);
        assert_ne!(first.0, second.0);
        (first.2.unwrap(), second.2.unwrap())
    };
    assert_eq!(ids().await, ("95396".into(), "8001".into()));
    s.execute("DELETE FROM moving_in_runs").await;
    let matches = s.moved(&fake).await;
    assert_eq!((&matches["matched"], &matches["changed"]), (&json!(3), &json!(2)), "{matches}");
    assert_eq!(ids().await, ("8001".into(), "95396".into()));
}

/// Of films that have each other's match, one TMDB can't be asked for keeps
/// both as they were, whole.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn films_that_swap_matches_do_so_together_or_not() {
    let (fake, tmdb) = (plex_with(&["tmdb://438631"]).await, tmdb().await);
    let file = "Dune (2021)/Dune (2021).mkv";
    fake.add_title(film("102", "Dune", &["tmdb://329865"], file, 4));
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.films(&[(file, "dune")]).await;
    s.connect().await;
    s.match_all().await;
    let before = (s.matched(ARRIVAL).await, s.matched("Dune (2021).mkv").await);
    tmdb.fail("329865");
    let matches = s.moved(&fake).await;
    assert_eq!((&matches["matched"], &matches["not_kept"][0]["count"]), (&json!(0), &json!(2)), "{matches}");
    assert_eq!((s.matched(ARRIVAL).await, s.matched("Dune (2021).mkv").await), before);
}

/// A film matched by hand here stays so when another whose match on Plex is
/// the same joins it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_choice_made_here_stays_as_another_film_joins_it() {
    let (fake, tmdb) = (plex_with(&["tmdb://7001"]).await, tmdb().await);
    let file = "Dune (2021)/Dune (2021).mkv";
    fake.add_title(film("102", "Dune", &["tmdb://438631"], file, 4));
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.films(&[(file, "dune")]).await;
    s.connect().await;
    s.match_all().await;
    s.fix(s.matched("Dune (2021).mkv").await.0, "7001").await;
    for again in [false, true] {
        let matches = if again { s.again(&fake).await } else { s.moved(&fake).await };
        assert_eq!((&matches["matched"], &matches["kept_here"]), (&json!(1), &json!(1)), "{again}: {matches}");
        let (first, second) = (s.matched(ARRIVAL).await, s.matched("Dune (2021).mkv").await);
        assert_eq!((first.0, first.2.as_deref()), (second.0, Some(ON_PLEX)), "{again}");
    }
}

/// One of Plex's films that's two here, one of them matched by hand: the
/// other takes Plex's match.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_choice_made_here_is_for_its_own_work() {
    let (fake, tmdb) = (FakePlex::start().await, tmdb().await);
    fake.add_section("1", "movie", "Films", "/plex/media/Films");
    let other = "Wang/Wang.mkv";
    fake.add_title(FakeTitle { extra: files(&[ARRIVAL_AT, (other, 4)]), ..arrival(&["tmdb://7001"]) });
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.films(&[(other, "wang")]).await;
    s.connect().await;
    s.match_all().await;
    s.fix(s.arrival, "7002").await;
    let matches = s.moved(&fake).await;
    assert_eq!(s.matched(ARRIVAL).await.2.as_deref(), Some("7002"), "{matches}");
    assert_eq!(s.matched("Wang.mkv").await.2.as_deref(), Some(ON_PLEX), "{matches}");
}

/// A film split in two on Plex since the last move is split here too: the
/// mark on its copy is that move's, not someone's here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_film_split_on_plex_since_parts_here() {
    let (fake, tmdb) = (FakePlex::start().await, tmdb().await);
    fake.add_section("1", "movie", "Films", "/plex/media/Films");
    let second = "Arrival (2016)/Arrival (2016) - Second.mkv";
    fake.add_title(FakeTitle { extra: files(&[ARRIVAL_AT, (second, 6)]), ..arrival(&["tmdb://7001"]) });
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.films(&[(second, "second")]).await;
    s.connect().await;
    s.match_all().await;
    s.moved(&fake).await;
    assert_eq!(s.matched("Second.mkv").await.2.as_deref(), Some(ON_PLEX));
    let mut alone = files(&[ARRIVAL_AT]);
    alone["Guid"] = json!([{ "id": "tmdb://7001" }]);
    fake.set_extra("101", alone);
    fake.add_title(film("102", "Arrival II", &["tmdb://7002"], second, 6));
    let matches = s.again(&fake).await;
    assert_eq!((&matches["matched"], &matches["kept_here"]), (&json!(2), &json!(0)), "{matches}");
    assert_eq!(s.matched(ARRIVAL).await.2.as_deref(), Some(ON_PLEX));
    assert_eq!(s.matched("Second.mkv").await.2.as_deref(), Some("7002"));
}

/// A film that's one with another here, whose match is on a third TMDB
/// can't be asked about, stays where it is, and so does the third.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_film_waits_for_the_one_that_has_its_match() {
    let (fake, tmdb) = (plex_with(&["tmdb://329865"]).await, tmdb().await);
    let (dune, second) = ("Dune (2021)/Dune (2021).mkv", "Arrival (2016)/Arrival (2016) - Second.mkv");
    fake.add_title(film("102", "Dune", &["tmdb://438631"], second, 6));
    fake.add_title(film("103", "Dune", &["tmdb://841"], dune, 4));
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.films(&[(dune, "dune"), (second, "second")]).await;
    s.connect().await;
    s.match_all().await;
    let now = async || (s.matched("Second.mkv").await, s.matched("Dune (2021).mkv").await);
    let before = now().await;
    assert_eq!((before.0.0, before.1.2.as_deref()), (s.arrival, Some("438631")));
    tmdb.fail("841");
    let matches = s.moved(&fake).await;
    assert_eq!((&matches["matched"], &matches["not_kept"][0]["count"]), (&json!(1), &json!(2)), "{matches}");
    assert_eq!(now().await, before);
}

/// A copy someone here matched stays with its match, as the film it was one
/// of takes Plex's; another film with that match joins it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_matched_here_stays_as_its_film_leaves() {
    let (fake, tmdb) = (plex_with(&["tmdb://438631"]).await, tmdb().await);
    let (dune, second) = ("Dune (2021)/Dune (2021).mkv", "Arrival (2016)/Arrival (2016) - Second.mkv");
    fake.add_title(film("102", "Dune", &["tmdb://329865"], dune, 4));
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.films(&[(dune, "dune"), (second, "second")]).await;
    s.connect().await;
    s.match_all().await;
    s.execute(
        "UPDATE copies SET work_by_owner = 1 WHERE id IN
         (SELECT p.copy_id FROM copy_parts p JOIN files f ON f.id = p.file_id WHERE f.path LIKE '%Second.mkv')",
    )
    .await;
    let matches = s.moved(&fake).await;
    assert_eq!(matches["matched"], 2, "{matches}");
    let ids = async |name| s.matched(name).await.2.unwrap();
    assert_eq!(ids(ARRIVAL).await, "438631");
    assert_eq!((ids("Second.mkv").await, ids("Dune (2021).mkv").await), (BY_NAME.into(), BY_NAME.into()));
}

/// What people have of a film waits for its match, not to go on what it
/// was matched to while TMDB is away.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_was_watched_waits_for_the_match() {
    let (fake, tmdb) = (plex_with(&["tmdb://7001"]).await, tmdb().await);
    fake.watched("1", "101", FakeState { views: 1, last_viewed: Some(1_790_000_000), ..FakeState::default() });
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.connect().await;
    s.match_all().await;
    tmdb.set_down(true);
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until_asked(&tmdb).await;
    assert!(!s.has_watched(s.arrival).await);
    tmdb.set_down(false);
    s.until(MoveStateName::Finished).await;
    let now = s.matched(ARRIVAL).await;
    assert_eq!(now.2.as_deref(), Some(ON_PLEX));
    assert!(s.has_watched(now.0).await);
}

/// TMDB away: the move waits a while for it, then goes on, and says which
/// titles keep the match they had; moving in again brings them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_match_tmdb_cant_be_asked_for_comes_the_next_time() {
    let (fake, tmdb) = (plex_with(&["tmdb://7001"]).await, tmdb().await);
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.connect().await;
    s.match_all().await;
    tmdb.set_down(true);
    let matches = s.moved(&fake).await;
    let not_kept = json!([{ "why": "not_asked", "count": 1, "titles": ["Arrival"] }]);
    assert_eq!(matches, json!({ "matched": 0, "changed": 0, "kept_here": 0, "not_kept": not_kept }));
    assert_eq!(s.matched(ARRIVAL).await, (s.arrival, "Arrival".into(), Some(BY_NAME.into()), false));
    tmdb.set_down(false);
    assert_eq!(s.again(&fake).await, json!({ "matched": 1, "changed": 1, "kept_here": 0 }));
}

/// Two of Plex's shows that are one here stay one, matched as they were,
/// and the report says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_shows_that_are_one_here_stay_one() {
    let (fake, tmdb) = (plex_with(&["tmdb://329865"]).await, tmdb().await);
    severance(&fake, &["tmdb://95396"]);
    fake.add_title(title("2", "301", 2, "Severance: The Cut", "tmdb://8001", None));
    let file = "/plex/media/TV/Severance/Season 01/Severance - S01E02.mkv";
    let episode = title("2", "302", 4, "The Cut", "tvdb://1", Some((file, 4)));
    fake.add_title(FakeTitle { show: Some("301".to_owned()), season: Some(1), episode: Some(1), ..episode });
    let s = server_with(&fake, None, Some(&tmdb)).await;
    std::fs::write(s.media.path().join("TV/Severance/Season 01/Severance - S01E02.mkv"), b"sev2").unwrap();
    s.connect().await;
    let matches = s.moved(&fake).await;
    assert_eq!(matches["not_kept"][0]["why"], "together", "{matches}");
    assert_eq!(s.matched("S01E02.mkv").await.0, s.matched(EPISODE).await.0);
}

/// A film kept apart here from the one that has its match stays apart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn films_kept_apart_stay_apart() {
    for matched in [false, true] {
        let (fake, tmdb) = (plex_with(&["tmdb://438631"]).await, tmdb().await);
        let file = "Dune (2021) {tmdb-438631}/Dune (2021) {tmdb-438631}.mkv";
        let s = server_with(&fake, None, Some(&tmdb)).await;
        s.films(&[(file, "dune")]).await;
        if matched {
            s.connect().await;
            s.match_all().await;
        }
        let dune = s.matched("Dune (2021) {tmdb-438631}.mkv").await.0;
        s.execute("INSERT INTO works_apart (work_a, work_b) SELECT MIN(id), MAX(id) FROM works WHERE kind = 'movie'")
            .await;
        let matches = s.moved(&fake).await;
        assert_eq!(matches["not_kept"][0]["why"], "apart", "{matched}: {matches}");
        assert_ne!(s.matched(ARRIVAL).await.0, dune);
    }
}

/// Stopped while TMDB is asked, the move leaves the film as it was or as
/// Plex has it, whole; picked up, it goes on, each match brought once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_stopped_at_its_matches_goes_on_from_there() {
    let (fake, tmdb) = (plex_with(&["tmdb://7001"]).await, tmdb().await);
    let file = "Dune (2021)/Dune (2021).mkv";
    fake.add_title(film("102", "Dune", &["tmdb://841"], file, 4));
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.films(&[(file, "dune")]).await;
    s.connect().await;
    s.match_all().await;
    tmdb.set_down(true);
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until_asked(&tmdb).await;
    s.moving_in.stop().await.unwrap();
    assert_eq!(s.matched(ARRIVAL).await.2.as_deref(), Some(BY_NAME));
    tmdb.set_down(false);
    let matches = s.again(&fake).await;
    assert_eq!(matches, json!({ "matched": 2, "changed": 2, "kept_here": 0 }));
    assert_eq!(s.matched(ARRIVAL).await.2.as_deref(), Some(ON_PLEX));
    assert_eq!(s.matched("Dune (2021).mkv").await.2.as_deref(), Some("841"));
}

/// Stopping doesn't wait for TMDB's answer, and an answer that comes after
/// changes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_doesnt_wait_for_tmdb() {
    let (fake, tmdb) = (plex_with(&["tmdb://7001"]).await, tmdb().await);
    let s = server_with(&fake, None, Some(&tmdb)).await;
    s.connect().await;
    s.match_all().await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    let slow = std::time::Duration::from_secs(3);
    tmdb.set_delay(slow);
    let asked = tmdb.arrived();
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.soon("TMDB is asked", async || tmdb.arrived() > asked).await;
    tokio::time::timeout(slow / 2, s.moving_in.stop()).await.expect("it waited for TMDB").unwrap();
    let ended = async || !s.jobs.list(50).await.unwrap().iter().any(|j| j.kind == MOVE && j.running);
    s.soon("its job ends, with TMDB's answer", ended).await;
    assert_eq!(s.matched(ARRIVAL).await.2.as_deref(), Some(BY_NAME));
    tmdb.set_delay(std::time::Duration::ZERO);
    assert_eq!(s.again(&fake).await, json!({ "matched": 1, "changed": 1, "kept_here": 0 }));
}

/// An edit and a watched state go on the work the film is in once it has
/// Plex's match: its own, or the one it joined.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_plex_has_of_a_film_follows_its_match() {
    for joins in [false, true] {
        let (fake, tmdb) = (plex_with(&["tmdb://7001"]).await, tmdb().await);
        fake.watched("1", "101", FakeState { views: 1, last_viewed: Some(1_790_000_000), ..FakeState::default() });
        let edited = json!({
            "Guid": [{ "id": "tmdb://7001" }],
            "title": "Wang arrives",
            "Field": [{ "name": "title", "locked": true }],
        });
        fake.set_extra("101", edited);
        let s = server_with(&fake, None, Some(&tmdb)).await;
        if joins {
            s.films(&[("Wang {tmdb-7001}/Wang {tmdb-7001}.mkv", "wang")]).await;
        }
        s.connect().await;
        s.match_all().await;
        let matches = s.moved(&fake).await;
        assert_eq!(matches["changed"], 1, "{joins}: {matches}");
        let (work, name, id, _) = s.matched(ARRIVAL).await;
        assert_eq!((name.as_str(), id.as_deref()), ("Wang arrives", Some(ON_PLEX)), "{joins}");
        assert!(s.has_watched(work).await, "{joins}");
        assert_eq!(work != s.arrival, joins);
    }
}
