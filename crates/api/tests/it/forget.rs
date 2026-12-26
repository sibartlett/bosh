//! Files that can't play: a missing file's copy hidden at once unless its
//! folder holds its missing files, a copy that can't play saying whether
//! its file is missing or its folder offline, and forgetting them from a
//! title's page or, for the files a scan held, from Settings.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use catalog::{Catalog, EpisodeGuess, FileFacts, Guess, NewLibrary, NewLocation, NewPart};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use integrations::{Connections, Registry, SecretKey};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;
use crate::told::told_until;

const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
const MEMBER: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };

struct Signed(Viewer);

impl Auth for Signed {
    fn viewer<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(Some(self.0)))
    }
}

struct Server {
    _dir: tempfile::TempDir,
    db: db::Db,
    catalog: Catalog,
    api: Served,
    movies: Uuid,
    /// The movie library's two folders.
    a: Uuid,
    b: Uuid,
    shows: Uuid,
    tv: Uuid,
    /// Heat, with a copy in each folder; Alien in `a`; Brazil in `b`.
    heat: Uuid,
    alien: Uuid,
    brazil: Uuid,
    /// Severance's first two episodes, in `tv`.
    severance: Uuid,
    e1: Uuid,
    e2: Uuid,
}

fn part(path: &str, n: u8) -> Vec<NewPart> {
    vec![NewPart {
        file: FileFacts {
            path: path.into(),
            size: i64::from(n),
            modified: None,
            version: None,
            fingerprint: Some(vec![n; 8]),
        },
        position: 0,
    }]
}

fn movie(title: &str) -> Guess {
    Guess { kind: "movie", title: title.into(), year: Some(1990), ids: Vec::new(), edition: None, episode: None }
}

fn episode(number: i64) -> Guess {
    Guess {
        kind: "episode",
        title: "Severance".into(),
        year: None,
        ids: Vec::new(),
        edition: None,
        episode: Some(EpisodeGuess {
            season: Some(1),
            numbers: vec![number],
            show_folder: "Severance".into(),
            folder: "Severance".into(),
            ..EpisodeGuess::default()
        }),
    }
}

async fn server(viewer: Viewer) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let connections = Connections::new(
        Context::system(),
        db.clone(),
        Registry::new(),
        SecretKey::derive(&[5; 32]),
        dir.path().join("cache"),
    );
    let catalog = Catalog::new(context.clone(), db.clone());
    let added = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![
                NewLocation { connection: Uuid::from_u128(1), root: "/a".into() },
                NewLocation { connection: Uuid::from_u128(1), root: "/b".into() },
            ],
        })
        .await
        .unwrap();
    let (a, b) = (added.locations[0].id, added.locations[1].id);
    let tv = catalog
        .add_library(NewLibrary {
            name: "TV Shows".into(),
            kind: "shows".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/tv".into() }],
        })
        .await
        .unwrap();
    let heat = catalog.add_copy(a, part("Heat (1990)/Heat (1990).mkv", 1), &movie("Heat")).await.unwrap();
    let again = catalog.add_copy(b, part("Heat (1990)/Heat (1990).mkv", 2), &movie("Heat")).await.unwrap();
    assert_eq!(heat, again, "one work, two copies");
    let alien = catalog.add_copy(a, part("Alien (1990)/Alien (1990).mkv", 3), &movie("Alien")).await.unwrap();
    let brazil = catalog.add_copy(b, part("Brazil (1990)/Brazil (1990).mkv", 4), &movie("Brazil")).await.unwrap();
    let location = tv.locations[0].id;
    let e1 = catalog.add_copy(location, part("Severance/Season 1/Severance S01E01.mkv", 5), &episode(1)).await.unwrap();
    let e2 = catalog.add_copy(location, part("Severance/Season 1/Severance S01E02.mkv", 6), &episode(2)).await.unwrap();
    let severance: Uuid =
        sqlx::query_scalar("SELECT root_id FROM works WHERE id = ?1").bind(e1).fetch_one(db.read()).await.unwrap();
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let api = Api::new(context, db.clone(), accounts, catalog.clone(), connections, jobs, Arc::new(Signed(viewer)));
    Server {
        _dir: dir,
        db,
        catalog,
        api: api.into(),
        movies: added.library.id,
        a,
        b,
        shows: tv.library.id,
        tv: location,
        heat,
        alien,
        brazil,
        severance,
        e1,
        e2,
    }
}

impl Server {
    async fn send(&self, method: Method, uri: &str) -> Response {
        let request = Request::builder().method(method).uri(uri).header("x-requested-with", "web");
        self.api.router().oneshot(request.body(Body::empty()).unwrap()).await.unwrap()
    }

    async fn get(&self, uri: &str) -> Value {
        let response = self.send(Method::GET, uri).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        json(response).await
    }

    async fn work(&self, work: Uuid) -> Value {
        self.get(&format!("/api/v1/works/{work}")).await
    }

    /// Each copy of `work`, as why it can't play ("" where it plays).
    async fn copies(&self, work: Uuid) -> Vec<String> {
        let work = self.work(work).await;
        work["copies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.get("unavailable").and_then(Value::as_str).unwrap_or_default().to_owned())
            .collect()
    }

    /// The titles of `library`'s works.
    async fn titles(&self, library: Uuid) -> Vec<String> {
        let page = self.get(&format!("/api/v1/libraries/{library}/works")).await;
        page["items"].as_array().unwrap().iter().map(|w| w["title"].as_str().unwrap().to_owned()).collect()
    }

    /// Marks the file at `path` missing, as a scan that found it gone.
    async fn gone(&self, path: &str) {
        let id: Uuid = sqlx::query_scalar("SELECT id FROM files WHERE path = ?1")
            .bind(path)
            .fetch_one(self.db.read())
            .await
            .unwrap();
        self.catalog.files_missing(&[id]).await.unwrap();
    }

    /// Makes the member's profile, with Alien and Severance labelled Scary.
    async fn member(&self) {
        let mut tx = self.db.write().await.unwrap();
        for (sql, id) in [
            ("INSERT INTO accounts (id, name, created) VALUES (?1, 'kid', 0)", MEMBER.account),
            (
                "INSERT INTO profiles (id, account_id, name, role, main, created)
                 SELECT ?1, id, 'Kid', 3, 1, 0 FROM accounts WHERE name = 'kid'",
                MEMBER.profile,
            ),
            ("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Scary')", self.alien),
            ("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Scary')", self.severance),
        ] {
            sqlx::query(sql).bind(id).execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
    }

    async fn limit(&self, limits: limits::Limits) {
        self.api.seer().limits().set(MEMBER.profile, limits).await.unwrap();
    }

    async fn put(&self, uri: &str, body: Value) -> Response {
        let request = Request::builder().method(Method::PUT).uri(uri).header("x-requested-with", "web");
        let request = request.header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
        self.api.router().oneshot(request).await.unwrap()
    }

    /// Whether the member has watched Alien or either episode.
    async fn any_watched(&self) -> bool {
        let data = self.catalog.people_data(MEMBER.profile, &[self.alien, self.e1, self.e2]).await.unwrap();
        data.values().any(|d| d.watched)
    }

    async fn unplayable(&self, work: Uuid) -> Value {
        self.get(&format!("/api/v1/works/{work}/unplayable")).await
    }

    async fn forget(&self, work: Uuid) -> Value {
        let response = self.send(Method::POST, &format!("/api/v1/works/{work}/forget")).await;
        assert_eq!(response.status(), StatusCode::OK);
        json(response).await
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn a_missing_files_copy_is_hidden_at_once_unless_its_folder_holds_its_missing_files() {
    let s = server(OWNER).await;
    s.gone("Alien (1990)/Alien (1990).mkv").await;
    // As if it had gone: no copy, out of its library.
    let alien = s.work(s.alien).await;
    assert_eq!((alien["copies"].as_array().unwrap().len(), &alien["available"]), (0, &json!(false)));
    assert_eq!(s.titles(s.movies).await, ["Brazil", "Heat"]);
    // Back within the day: as it was.
    let id: Uuid = sqlx::query_scalar("SELECT id FROM files WHERE path = 'Alien (1990)/Alien (1990).mkv'")
        .fetch_one(s.db.read())
        .await
        .unwrap();
    s.catalog.files_returned(&[id]).await.unwrap();
    assert_eq!(s.copies(s.alien).await, [""]);
    assert_eq!(s.titles(s.movies).await, ["Alien", "Brazil", "Heat"]);

    // A folder holding its missing files shows them, as missing.
    s.catalog.set_holding(s.a, true).await.unwrap();
    s.gone("Alien (1990)/Alien (1990).mkv").await;
    assert_eq!(s.copies(s.alien).await, ["missing"]);
    assert_eq!(s.titles(s.movies).await, ["Alien", "Brazil", "Heat"]);
    // Its hold over, the copy is hidden.
    s.catalog.set_holding(s.a, false).await.unwrap();
    assert_eq!(s.copies(s.alien).await, Vec::<String>::new());

    // An episode's: the episode shows as one with no file, and the show
    // with none left goes from its library.
    s.gone("Severance/Season 1/Severance S01E01.mkv").await;
    let season = s.get(&format!("/api/v1/shows/{}/seasons/1", s.severance)).await;
    let first = &season["episodes"][0];
    assert_eq!((&first["copies"], &first["state"]), (&json!(0), &json!("missing")), "{first}");
    s.gone("Severance/Season 1/Severance S01E02.mkv").await;
    assert_eq!(s.titles(s.shows).await, Vec::<String>::new());
}

#[tokio::test]
async fn a_copy_that_cant_play_says_whether_its_file_is_missing_or_its_folder_offline() {
    let s = server(OWNER).await;
    s.catalog.set_holding(s.a, true).await.unwrap();
    s.gone("Alien (1990)/Alien (1990).mkv").await;
    s.catalog.set_reachable(s.b, false).await.unwrap();
    assert_eq!(s.copies(s.alien).await, ["missing"]);
    assert_eq!(s.copies(s.brazil).await, ["offline"]);
    let files = &s.work(s.brazil).await["copies"][0]["files"][0];
    assert_eq!((&files["available"], &files["unavailable"]), (&json!(false), &json!("offline")));
    let files = &s.work(s.alien).await["copies"][0]["files"][0];
    assert_eq!(files["unavailable"], "missing");
    // Heat's copies: one missing, one offline (newest first).
    s.gone("Heat (1990)/Heat (1990).mkv").await;
    let mut heat = s.copies(s.heat).await;
    heat.sort();
    assert_eq!(heat, ["missing", "offline"]);
    let cards = s.get(&format!("/api/v1/libraries/{}/works", s.movies)).await;
    for (id, why) in [(s.alien, "missing"), (s.brazil, "offline"), (s.heat, "mixed")] {
        let card = cards["items"].as_array().unwrap().iter().find(|w| w["id"] == id.to_string()).unwrap();
        assert_eq!(card["unavailable"], why);
    }
    // One that plays says nothing.
    s.catalog.set_reachable(s.b, true).await.unwrap();
    assert!(s.work(s.brazil).await["copies"][0].get("unavailable").is_none());
}

#[tokio::test]
async fn members_cant_forget_a_titles_files() {
    let s = server(MEMBER).await;
    s.catalog.set_reachable(s.b, false).await.unwrap();
    for (method, uri) in [
        (Method::GET, format!("/api/v1/works/{}/unplayable", s.brazil)),
        (Method::POST, format!("/api/v1/works/{}/forget", s.brazil)),
        (Method::POST, format!("/api/v1/libraries/{}/locations/{}/forget-missing", s.movies, s.a)),
    ] {
        assert_eq!(s.send(method, &uri).await.status(), StatusCode::FORBIDDEN, "{uri}");
    }
    assert_eq!(s.copies(s.brazil).await, ["offline"], "nothing forgotten");
}

#[tokio::test]
async fn a_titles_forget_takes_only_its_files_that_cant_play() {
    let s = server(OWNER).await;
    let missing = s.send(Method::GET, &format!("/api/v1/works/{}/unplayable", Uuid::from_u128(99))).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    // Everything plays: nothing to forget.
    assert_eq!(s.unplayable(s.heat).await, json!({ "missing": 0, "offline": 0, "playable": 2 }));
    assert_eq!(s.forget(s.heat).await, json!({ "files": 0 }));
    assert_eq!(s.copies(s.heat).await, ["", ""]);

    // Missing in a folder that holds them; the copy in the other folder
    // plays and stays.
    s.catalog.set_holding(s.a, true).await.unwrap();
    s.gone("Heat (1990)/Heat (1990).mkv").await;
    assert_eq!(s.unplayable(s.heat).await, json!({ "missing": 1, "offline": 0, "playable": 1 }));
    assert_eq!(s.forget(s.heat).await, json!({ "files": 1 }));
    assert_eq!(s.copies(s.heat).await, [""]);

    // Offline: forgotten when asked here, and the title with no copy left
    // goes from its library.
    s.catalog.set_reachable(s.b, false).await.unwrap();
    assert_eq!(s.unplayable(s.brazil).await, json!({ "missing": 0, "offline": 1, "playable": 0 }));
    assert_eq!(s.forget(s.brazil).await, json!({ "files": 1 }));
    assert_eq!(s.copies(s.brazil).await, Vec::<String>::new());
    assert!(!s.titles(s.movies).await.contains(&"Brazil".to_owned()));
    // Alien, missing in `a`, isn't Brazil's or Heat's: it stays.
    s.gone("Alien (1990)/Alien (1990).mkv").await;
    assert_eq!(s.copies(s.alien).await, ["missing"]);
}

#[tokio::test]
async fn a_mix_of_missing_and_offline_goes_together() {
    let s = server(OWNER).await;
    s.catalog.set_holding(s.a, true).await.unwrap();
    s.gone("Heat (1990)/Heat (1990).mkv").await;
    s.catalog.set_reachable(s.b, false).await.unwrap();
    assert_eq!(s.unplayable(s.heat).await, json!({ "missing": 1, "offline": 1, "playable": 0 }));
    assert_eq!(s.forget(s.heat).await, json!({ "files": 2 }));
    assert_eq!(s.copies(s.heat).await, Vec::<String>::new());
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM files").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(left, 4, "Alien, Brazil and both episodes stay");
}

#[tokio::test]
async fn a_shows_forget_takes_its_episodes_files_that_cant_play() {
    let s = server(OWNER).await;
    s.catalog.set_holding(s.tv, true).await.unwrap();
    s.gone("Severance/Season 1/Severance S01E01.mkv").await;
    assert_eq!(s.copies(s.e1).await, ["missing"]);
    assert_eq!(s.unplayable(s.severance).await, json!({ "missing": 1, "offline": 0, "playable": 1 }));
    // An episode's own.
    assert_eq!(s.unplayable(s.e2).await, json!({ "missing": 0, "offline": 0, "playable": 1 }));
    assert_eq!(s.forget(s.severance).await, json!({ "files": 1 }));
    assert_eq!(s.copies(s.e1).await, Vec::<String>::new());
    assert_eq!(s.copies(s.e2).await, [""], "the episode that plays stays");
    assert_eq!(s.titles(s.shows).await, ["Severance"]);
}

#[tokio::test]
async fn a_folders_held_files_show_in_settings_and_can_be_forgotten_while_its_online() {
    let s = server(OWNER).await;
    s.catalog.set_holding(s.a, true).await.unwrap();
    s.gone("Alien (1990)/Alien (1990).mkv").await;
    let library = s.get(&format!("/api/v1/libraries/{}", s.movies)).await;
    let folder = &library["locations"][0];
    assert_eq!(
        (&folder["reachable"], &folder["files"], &folder["missing"], &folder["holding"]),
        (&json!(true), &json!(1), &json!(1), &json!(true)),
        "{folder}"
    );
    let other = &library["locations"][1];
    assert_eq!((&other["missing"], &other["holding"]), (&json!(0), &json!(false)));

    let forget = format!("/api/v1/libraries/{}/locations/{}/forget-missing", s.movies, s.a);
    let answer = s.send(Method::POST, &forget).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json(answer).await, json!({ "files": 1 }));
    let folder = s.get(&format!("/api/v1/libraries/{}", s.movies)).await["locations"][0].clone();
    assert_eq!(
        (&folder["files"], &folder["missing"], &folder["holding"]),
        (&json!(1), &json!(0), &json!(false)),
        "Heat's file there stays: {folder}"
    );
    assert_eq!(s.copies(s.heat).await, ["", ""]);
    assert!(!s.titles(s.movies).await.contains(&"Alien".to_owned()));
    let elsewhere = format!("/api/v1/libraries/{}/locations/{}/forget-missing", s.movies, Uuid::from_u128(8));
    assert_eq!(s.send(Method::POST, &elsewhere).await.status(), StatusCode::NOT_FOUND);
    let wrong = format!("/api/v1/libraries/{}/locations/{}/forget-missing", s.shows, s.a);
    assert_eq!(s.send(Method::POST, &wrong).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn open_pages_are_told_their_titles_changed_when_files_are_forgotten_or_removed() {
    let s = server(OWNER).await;
    let movies = format!("/api/v1/libraries/{}", s.movies);
    let mut stream = s.send(Method::GET, "/api/v1/events").await.into_body();
    // Nothing of Heat's to forget: nothing told, or the first count below is off.
    assert_eq!(s.forget(s.heat).await, json!({ "files": 0 }));
    // A title whose files are hidden already is in no library's list, but its own page is open.
    s.gone("Severance/Season 1/Severance S01E01.mkv").await;
    s.gone("Severance/Season 1/Severance S01E02.mkv").await;
    assert_eq!(s.titles(s.shows).await, Vec::<String>::new());
    s.catalog.set_reachable(s.b, false).await.unwrap();
    s.catalog.set_holding(s.a, true).await.unwrap();
    s.gone("Alien (1990)/Alien (1990).mkv").await;
    // Each leaves fewer titles than the one before.
    for (method, uri, library, left) in [
        (Method::POST, format!("/api/v1/works/{}/forget", s.severance), s.shows, vec!["Alien", "Brazil", "Heat"]),
        // A title's own Forget: Brazil's folder is offline.
        (Method::POST, format!("/api/v1/works/{}/forget", s.brazil), s.movies, vec!["Alien", "Heat"]),
        // A folder's missing files: Alien's.
        (Method::POST, format!("{movies}/locations/{}/forget-missing", s.a), s.movies, vec!["Heat"]),
        // An offline folder's: Heat's copy there. The other stays.
        (Method::POST, format!("{movies}/locations/{}/forget", s.b), s.movies, vec!["Heat"]),
        // A folder taken out, with Heat's other copy, and a library removed.
        (Method::DELETE, format!("{movies}/locations/{}", s.a), s.movies, vec![]),
        (Method::DELETE, format!("/api/v1/libraries/{}", s.shows), s.shows, vec![]),
    ] {
        let answer = s.send(method, &uri).await;
        assert!(answer.status().is_success(), "{uri}: {}", answer.status());
        let told = told_until(&mut stream, "event: works_changed\n").await;
        // The library, for its own page; and once, its titles, for theirs.
        assert_eq!(told.matches("event: ").count(), 2, "{uri}: {told}");
        let changed = format!("event: library_changed\ndata: {{\"files\":true,\"library\":\"{library}\"");
        assert!(told.contains(&changed), "{uri}: {told}");
        assert!(told.contains(&format!(r#""libraries":["{library}"],"library":"{library}""#)), "{uri}: {told}");
        assert_eq!(s.titles(s.movies).await, left, "read again then, they're gone: {uri}");
    }
}

#[tokio::test]
async fn a_hidden_copys_download_stays_and_reports_its_plays_for_the_day() {
    let s = server(OWNER).await;
    // A profile that sees Movies only: a hidden work has no row there.
    let limited = catalog::Access::new(Some(vec![s.movies]), Vec::new());
    s.gone("Alien (1990)/Alien (1990).mkv").await;
    assert!(s.catalog.sees_all(&limited, &[s.alien]).await.unwrap().is_empty());
    assert!(s.catalog.keeps_all(&limited, &[s.alien]).await.unwrap().contains(&s.alien));
    let shown = s.catalog.work_to_play(&limited, s.alien).await.unwrap();
    assert!(shown.is_none_or(|w| w.copies.is_empty()), "not offered to play");
    let kept = s.catalog.work_to_play_kept(&limited, s.alien).await.unwrap().unwrap();
    assert_eq!(kept.copies.len(), 1, "its plays offline still have a copy to go to");
    // One that's elsewhere isn't kept: TV Shows isn't seen.
    s.gone("Severance/Season 1/Severance S01E01.mkv").await;
    assert!(s.catalog.keeps_all(&limited, &[s.e1]).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_held_copy_doesnt_meet_a_want_made_while_it_was_hidden() {
    let s = server(OWNER).await;
    s.gone("Alien (1990)/Alien (1990).mkv").await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO wants (id, work_id, reason, library_id, state, since, seq)
         VALUES (?1, ?2, 'request', ?3, 'wanted', 0, 0)",
    )
    .bind(Uuid::from_u128(77))
    .bind(s.alien)
    .bind(s.movies)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    // So many go that the folder holds them: Alien's copy shows, missing,
    // but nothing has come, and the want is still open.
    s.catalog.set_holding(s.a, true).await.unwrap();
    assert_eq!(s.copies(s.alien).await, ["missing"]);
    let state: String = sqlx::query_scalar("SELECT state FROM wants WHERE work_id = ?1")
        .bind(s.alien)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(state, "wanted");
}

#[tokio::test]
async fn a_stack_missing_a_disc_is_left_by_its_titles_forget_and_counted_as_left() {
    let s = server(OWNER).await;
    let disc = |n: u8| NewPart {
        file: FileFacts {
            path: format!("Kill Bill (1990)/Kill Bill (1990) cd{n}.mkv"),
            size: i64::from(n),
            modified: None,
            version: None,
            fingerprint: Some(vec![40 + n; 8]),
        },
        position: i64::from(n),
    };
    let kill_bill = s.catalog.add_copy(s.a, vec![disc(1), disc(2)], &movie("Kill Bill")).await.unwrap();
    s.catalog.set_holding(s.a, true).await.unwrap();
    s.gone("Kill Bill (1990)/Kill Bill (1990) cd1.mkv").await;
    // The missing disc stays while the other is there: nothing to forget,
    // and the copy stays.
    assert_eq!(s.unplayable(kill_bill).await, json!({ "missing": 0, "offline": 0, "playable": 1 }));
    assert_eq!(s.forget(kill_bill).await, json!({ "files": 0 }));
    assert_eq!(s.copies(kill_bill).await, ["missing"]);
    // Its hold over, the copy is hidden, and isn't counted as one that
    // stays.
    s.catalog.set_holding(s.a, false).await.unwrap();
    assert_eq!(s.copies(kill_bill).await, Vec::<String>::new());
    assert_eq!(s.unplayable(kill_bill).await, json!({ "missing": 0, "offline": 0, "playable": 0 }));
}

#[tokio::test]
async fn hidden_episodes_dont_give_the_show_track_languages_formats_or_durations() {
    let s = server(OWNER).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET duration = 1234 WHERE work_id = ?1").bind(s.e1).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE files SET width = 3840 WHERE path LIKE '%S01E01%'").execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO file_tracks(file_id, stream, kind, language) SELECT id, 1, 'audio', 'fr' FROM files WHERE width = 3840").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let access = catalog::Access::everything();
    for hidden in [false, true] {
        if hidden {
            s.gone("Severance/Season 1/Severance S01E01.mkv").await;
        }
        let formats = s.catalog.show_formats(&access, s.severance).await.unwrap();
        assert_eq!(formats.pictures.is_empty(), hidden);
        assert_eq!(s.catalog.durations(&catalog::Access::everything(), &[s.e1]).await.unwrap().is_empty(), hidden);
        let filters = s.catalog.query_filters(&access, &["show".into()], None).await.unwrap();
        assert_eq!(filters.audio_languages.is_empty(), hidden);
        let query = catalog::WorksQuery {
            kinds: vec!["show".into()],
            audio_languages: vec!["fr".into()],
            limit: 10,
            ..Default::default()
        };
        assert_eq!(s.catalog.query_works(&access, &query).await.unwrap().items.is_empty(), hidden);
    }
}

/// Undo of a watched mark works for the day a file that has gone is kept,
/// for a profile that sees some libraries too: of a title, of a season and
/// of a show. One it doesn't see is refused as before.
#[tokio::test]
async fn a_mark_is_undone_after_its_files_have_gone_by_a_profile_that_saw_them() {
    for at in 0..4 {
        let s = server(MEMBER).await;
        s.member().await;
        let (uri, saw, other) = match at {
            0 => (format!("works/{}", s.alien), s.movies, s.shows),
            1 => (format!("works/{}", s.e2), s.shows, s.movies),
            2 => (format!("shows/{}/seasons/1", s.severance), s.shows, s.movies),
            _ => (format!("shows/{}", s.severance), s.shows, s.movies),
        };
        let uri = format!("/api/v1/{uri}/watched");
        let sees = |library| limits::Limits { libraries: Some(vec![library]), ..Default::default() };
        s.limit(sees(saw)).await;
        let marked = s.put(&uri, json!({ "watched": true })).await;
        assert_eq!(marked.status(), StatusCode::OK, "{uri}");
        let undo = json!({ "watched": false, "restore": json(marked).await["undo"] });
        for path in [
            "Alien (1990)/Alien (1990).mkv",
            "Severance/Season 1/Severance S01E01.mkv",
            "Severance/Season 1/Severance S01E02.mkv",
        ] {
            s.gone(path).await;
        }
        // One it doesn't see, by its library or its labels.
        s.limit(sees(other)).await;
        assert_eq!(s.put(&uri, undo.clone()).await.status(), StatusCode::NOT_FOUND, "{uri}, by its library");
        s.limit(limits::Limits { hidden: vec!["Scary".into()], ..sees(saw) }).await;
        assert_eq!(s.put(&uri, undo.clone()).await.status(), StatusCode::NOT_FOUND, "{uri}, by its label");
        s.limit(sees(saw)).await;
        // A mark anew needs a title that's here.
        assert_eq!(s.put(&uri, json!({ "watched": true })).await.status(), StatusCode::NOT_FOUND, "{uri}, anew");
        assert!(s.any_watched().await, "{uri}: none of those changed it");
        assert_eq!(s.put(&uri, undo).await.status(), StatusCode::OK, "{uri}, undone");
        assert!(!s.any_watched().await, "{uri}");
    }
}
