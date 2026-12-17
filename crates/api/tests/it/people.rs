//! A work's credits and facts, a person's page, and what administrators do
//! from a work's page: fixing its match, editing its details, choosing its
//! artwork and scanning its folder. TMDB is a local stand-in.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use catalog::{NewLibrary, NewLocation};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use integrations::Role;
use metadata_tmdb::fake::{FakeMovie, FakePerson, FakeTmdb};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

const KEY: &str = "0123456789abcdef0123456789abcdef";
const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
const SAM: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };

struct Signed(Option<Viewer>);

impl Auth for Signed {
    fn viewer<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(self.0))
    }
}

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    db: db::Db,
    context: Context,
    catalog: catalog::Catalog,
    connections: integrations::Connections,
    heat: Uuid,
    ronin: Uuid,
}

/// A movie library with Heat and Ronin, matched on TMDB with their credits.
async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let fake = FakeTmdb::start(
        KEY,
        vec![
            FakeMovie {
                imdb: Some("tt0113277"),
                overview: "Bank robbers.",
                genres: &["Crime", "Drama"],
                cast: &[(1158, "Al Pacino", "Lt. Vincent Hanna"), (380, "Robert De Niro", "Neil McCauley")],
                crew: &[(638, "Michael Mann", "Director"), (638, "Michael Mann", "Screenplay")],
                rating: "R",
                ..FakeMovie::new(949, "Heat", "1995-12-15")
            },
            FakeMovie { cast: &[(380, "Robert De Niro", "Sam")], ..FakeMovie::new(8195, "Ronin", "1998-09-25") },
        ],
    )
    .await;
    fake.add_person(FakePerson {
        id: 380,
        name: "Robert De Niro",
        biography: "An American actor.",
        birthday: "1943-08-17",
        place_of_birth: "New York City",
    });
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(metadata_tmdb::Tmdb::at(fake.api()))).unwrap();
    let connections = integrations::Connections::new(
        Context::system(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let local = sources_local::this_computer(&connections).await.unwrap();
    let tmdb = connections.registry().get("tmdb").unwrap().clone();
    let info = connections
        .store()
        .create(tmdb.as_ref(), "TMDB", &[Role::MetadataProvider], json!({ "api_key": KEY }))
        .await
        .unwrap();
    connections.open(info.id).await.unwrap();
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    std::fs::write(media.path().join("Heat (1995).mkv"), b"heat").unwrap();
    std::fs::write(media.path().join("Ronin (1998).mkv"), b"ronin").unwrap();
    let library = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: local, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    scan::Scanner::new(context.clone(), catalog.clone(), connections.clone())
        .scan(library.locations[0].id, || false)
        .await
        .unwrap();
    let matched = metadata::Matcher::new(context.clone(), catalog.clone(), connections.clone())
        .match_library(library.library.id, || false)
        .await
        .unwrap();
    assert_eq!(matched.matched, 2, "{matched:?}");
    let work = |title: &'static str| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, Uuid>("SELECT id FROM works WHERE title = ?1")
                .bind(title)
                .fetch_one(db.read())
                .await
                .unwrap()
        }
    };
    let (heat, ronin) = (work("Heat").await, work("Ronin").await);
    Server { _dir: dir, _media: media, db, context, catalog, connections, heat, ronin }
}

impl Server {
    async fn send(&self, viewer: Option<Viewer>, method: Method, uri: &str, body: Option<Value>) -> Response {
        let jobs = jobs::Jobs::builder(self.context.clone(), self.db.clone()).build();
        let api = Api::new(
            self.context.clone(),
            self.db.clone(),
            accounts::Accounts::new(self.context.clone(), self.db.clone()),
            self.catalog.clone(),
            self.connections.clone(),
            jobs,
            Arc::new(Signed(viewer)),
        );
        let mut request = Request::builder().method(method).uri(uri).header("x-requested-with", "web");
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    async fn json(&self, viewer: Viewer, method: Method, uri: &str, body: Option<Value>) -> Value {
        let response = self.send(Some(viewer), method, uri, body).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        let body = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&body).unwrap()
    }

    async fn person(&self, name: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM people WHERE name = ?1").bind(name).fetch_one(self.db.read()).await.unwrap()
    }
}

#[tokio::test]
async fn a_work_has_its_facts_and_credits() {
    let s = server().await;
    let heat = s.json(SAM, Method::GET, &format!("/api/v1/works/{}", s.heat), None).await;
    assert_eq!(heat["genres"], json!(["Crime", "Drama"]));
    assert_eq!(heat["content_rating"], "R");
    assert_eq!(heat["date"], "1995-12-15");
    assert_eq!(heat["ids"][1], json!({ "provider": "tmdb", "value": "949" }));
    // What the page's facts show, the score with whose it is.
    assert_eq!(heat["studios"], json!(["A Studio"]));
    assert_eq!(heat["countries"], json!(["US"]));
    assert_eq!(heat["original_language"], "en");
    assert_eq!(
        (&heat["audience_rating"], &heat["audience_votes"], &heat["audience_provider"]),
        (&json!(7.5), &json!(1200), &json!("tmdb"))
    );
    assert!(heat.get("tagline").is_none(), "TMDB gave none");
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET tagline = 'A Los Angeles crime saga' WHERE id = ?1")
        .bind(s.heat)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let tagged = s.json(SAM, Method::GET, &format!("/api/v1/works/{}", s.heat), None).await;
    assert_eq!(tagged["tagline"], "A Los Angeles crime saga");
    // TMDB's 0 for a title nobody has voted on is no score.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET audience_rating = 0, audience_votes = 0 WHERE id = ?1")
        .bind(s.heat)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let unrated = s.json(SAM, Method::GET, &format!("/api/v1/works/{}", s.heat), None).await;
    assert!(["audience_rating", "audience_votes", "audience_provider"].iter().all(|k| unrated.get(k).is_none()));
    let credits: Vec<(&str, &str, Option<&str>)> = heat["credits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["name"].as_str().unwrap(), c["role"].as_str().unwrap(), c["character"].as_str()))
        .collect();
    assert_eq!(
        credits,
        [
            ("Al Pacino", "cast", Some("Lt. Vincent Hanna")),
            ("Robert De Niro", "cast", Some("Neil McCauley")),
            ("Michael Mann", "director", None),
            ("Michael Mann", "writer", None),
        ]
    );
    assert_eq!(heat["credits"][1]["person"], s.person("Robert De Niro").await.to_string());
    assert!(heat["copies"][0].get("files").is_none(), "files are for administrators");

    let theirs = s.json(OWNER, Method::GET, &format!("/api/v1/works/{}", s.heat), None).await;
    let file = &theirs["copies"][0]["files"][0];
    assert!(file["path"].as_str().unwrap().ends_with("/Heat (1995).mkv"), "{file}");
    assert_eq!(file["size"], 4);
}

#[tokio::test]
async fn a_person_has_their_facts_and_the_works_the_profile_sees() {
    let s = server().await;
    let de_niro = s.person("Robert De Niro").await;
    // A work of theirs in no library isn't shown.
    let gone = Uuid::from_u128(77);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (?1, 'movie', ?1, 'en', 'Casino', 'casino', 'provider', 1)",
    )
    .bind(gone)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO credits (work_id, person_id, role, position, source) VALUES (?1, ?2, 'cast', 0, 'provider')",
    )
    .bind(gone)
    .bind(de_niro)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let person = s.json(SAM, Method::GET, &format!("/api/v1/people/{de_niro}"), None).await;
    assert_eq!(person["name"], "Robert De Niro");
    assert_eq!(person["biography"], "An American actor.", "fetched as the page opened");
    assert_eq!(person["born"], "1943-08-17");
    assert_eq!(person["birthplace"], "New York City");
    let works: Vec<(&str, &str, &str)> = person["works"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            (
                w["work"]["title"].as_str().unwrap(),
                w["roles"][0]["role"].as_str().unwrap(),
                w["roles"][0]["character"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(works, [("Ronin", "cast", "Sam"), ("Heat", "cast", "Neil McCauley")], "newest first, Casino left out");

    let mann = s.person("Michael Mann").await;
    let person = s.json(SAM, Method::GET, &format!("/api/v1/people/{mann}"), None).await;
    let roles: Vec<&str> =
        person["works"][0]["roles"].as_array().unwrap().iter().map(|r| r["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["director", "writer"], "one work, both jobs");

    let missing = s.send(Some(SAM), Method::GET, &format!("/api/v1/people/{}", Uuid::from_u128(5)), None).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    // Someone in no work the profile sees isn't there for it.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM credits WHERE person_id = ?1 AND work_id != ?2")
        .bind(de_niro)
        .bind(gone)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let hidden = s.send(Some(SAM), Method::GET, &format!("/api/v1/people/{de_niro}"), None).await;
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        s.send(None, Method::GET, &format!("/api/v1/people/{de_niro}"), None).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let photo = s.send(Some(SAM), Method::GET, &format!("/api/v1/people/{de_niro}/photo"), None).await;
    assert_eq!(photo.status(), StatusCode::NOT_FOUND, "not fetched yet");
}

#[tokio::test]
async fn only_administrators_change_a_work() {
    let s = server().await;
    let heat = s.heat;
    let option = Uuid::from_u128(1);
    let routes: [(Method, String, Option<Value>); 9] = [
        (Method::GET, format!("/api/v1/works/{heat}/fields"), None),
        (Method::PATCH, format!("/api/v1/works/{heat}/fields"), Some(json!({ "set": { "title": "Mine" } }))),
        (Method::POST, format!("/api/v1/works/{heat}/match"), Some(json!({ "provider": "tmdb", "id": "8195" }))),
        (Method::GET, format!("/api/v1/works/{heat}/artwork"), None),
        (Method::GET, format!("/api/v1/works/{heat}/artwork/options/{option}"), None),
        (Method::PUT, format!("/api/v1/works/{heat}/artwork/poster"), Some(json!({ "option": null }))),
        (Method::PATCH, format!("/api/v1/works/{heat}/artwork"), Some(json!({ "choose": { "poster": null } }))),
        (Method::POST, format!("/api/v1/works/{heat}/scan"), None),
        (Method::GET, "/api/v1/metadata/candidates?title=Heat".to_owned(), None),
    ];
    for (method, uri, body) in routes {
        let response = s.send(Some(SAM), method.clone(), &uri, body.clone()).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{method} {uri}");
        let response = s.send(None, method.clone(), &uri, body).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
    let fields = s.json(OWNER, Method::GET, &format!("/api/v1/works/{heat}"), None).await;
    assert_eq!(fields["title"], "Heat", "nothing changed");
}

#[tokio::test]
async fn an_administrator_edits_details_and_goes_back() {
    let s = server().await;
    let uri = format!("/api/v1/works/{}/fields", s.heat);
    let fields = s.json(OWNER, Method::GET, &uri, None).await;
    assert_eq!(fields["provider"], "tmdb");
    let title = &fields["fields"][0];
    assert_eq!(
        (title["field"].as_str(), title["value"].as_str(), title["source"].as_str()),
        (Some("title"), Some("Heat"), Some("provider"))
    );

    let changed = s
        .json(OWNER, Method::PATCH, &uri, Some(json!({ "set": { "title": "Heat (1995)", "genres": ["Thriller"] } })))
        .await;
    let title = &changed["fields"][0];
    assert_eq!((title["value"].as_str(), title["source"].as_str()), (Some("Heat (1995)"), Some("owner")));
    assert_eq!(title["replaced"]["value"], "Heat");
    assert_eq!(title["replaced"]["source"], "provider");
    let work = s.json(SAM, Method::GET, &format!("/api/v1/works/{}", s.heat), None).await;
    assert_eq!((work["title"].as_str(), work["genres"].clone()), (Some("Heat (1995)"), json!(["Thriller"])));

    let back = s.json(OWNER, Method::PATCH, &uri, Some(json!({ "revert": ["title"] }))).await;
    assert_eq!(back["fields"][0]["value"], "Heat");
    assert!(back["fields"][0].get("replaced").is_none());

    let refused = s.send(Some(OWNER), Method::PATCH, &uri, Some(json!({ "set": { "date": "soon" } }))).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = serde_json::from_slice(&refused.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(body["details"]["fields"]["date"].is_string(), "said of its field: {body}");
    let refused = s.send(Some(OWNER), Method::PATCH, &uri, Some(json!({ "set": { "runtime": "1" } }))).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn an_administrator_fixes_the_match_from_candidates() {
    let s = server().await;
    let found = s.json(OWNER, Method::GET, "/api/v1/metadata/candidates?title=Ronin&year=1998", None).await;
    let first = &found["items"][0];
    assert_eq!(
        (first["id"].as_str(), first["score"].as_i64(), first["same_title"].as_bool()),
        (Some("8195"), Some(100), Some(true))
    );

    // Heat is Ronin, says the administrator: Ronin's work is that already,
    // so Heat's copy goes there.
    let uri = format!("/api/v1/works/{}/match", s.heat);
    let result = s.json(OWNER, Method::POST, &uri, Some(json!({ "provider": "tmdb", "id": "8195" }))).await;
    assert_eq!(result, json!({ "work": s.ronin.to_string(), "merged": true, "alike": 0 }));

    let uri = format!("/api/v1/works/{}/match", s.ronin);
    let bad = s.send(Some(OWNER), Method::POST, &uri, Some(json!({ "provider": "tmdb", "id": "../x" }))).await;
    assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let unknown = s.send(Some(OWNER), Method::POST, &uri, Some(json!({ "provider": "tmdb", "id": "5" }))).await;
    assert_eq!(unknown.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let result = s.json(OWNER, Method::POST, &uri, Some(json!({ "provider": "imdb", "id": "tt0113277" }))).await;
    assert_eq!(result, json!({ "work": s.ronin.to_string(), "merged": false, "alike": 0 }));
    let work = s.json(SAM, Method::GET, &format!("/api/v1/works/{}", s.ronin), None).await;
    assert_eq!(work["title"], "Heat");
}

#[tokio::test]
async fn an_administrator_chooses_artwork_and_scans_the_folder() {
    let s = server().await;
    let uri = format!("/api/v1/works/{}/artwork", s.heat);
    let choices = s.json(OWNER, Method::GET, &uri, None).await;
    assert_eq!(choices["kinds"][0]["kind"], "poster");
    assert_eq!(choices["kinds"][0]["by_owner"], false);
    let backdrop = choices["kinds"][1]["options"][0]["id"].as_str().unwrap().to_owned();
    let posters = choices["kinds"][0]["options"].as_array().unwrap();
    assert_eq!(posters[0]["chosen"], true);
    assert!(posters[0]["address"].as_str().unwrap().starts_with(&format!("/api/v1/works/{}/artwork/options/", s.heat)));

    // A backdrop isn't a poster.
    let wrong = s.send(Some(OWNER), Method::PUT, &format!("{uri}/poster"), Some(json!({ "option": backdrop }))).await;
    assert_eq!(wrong.status(), StatusCode::NOT_FOUND);
    let chosen =
        s.send(Some(OWNER), Method::PUT, &format!("{uri}/backdrop"), Some(json!({ "option": backdrop }))).await;
    assert_eq!(chosen.status(), StatusCode::NO_CONTENT);
    let choices = s.json(OWNER, Method::GET, &uri, None).await;
    assert_eq!(choices["kinds"][1]["by_owner"], true);
    let other = s.send(Some(OWNER), Method::PUT, &format!("{uri}/thumb"), Some(json!({ "option": null }))).await;
    assert_eq!(other.status(), StatusCode::NOT_FOUND, "only posters, backdrops and logos");

    let scan = s.send(Some(OWNER), Method::POST, &format!("/api/v1/works/{}/scan", s.heat), None).await;
    assert_eq!(scan.status(), StatusCode::ACCEPTED);
    let none = s.send(Some(OWNER), Method::POST, &format!("/api/v1/works/{}/scan", Uuid::from_u128(5)), None).await;
    assert_eq!(none.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_administrator_chooses_a_poster_and_backdrop_together_or_neither() {
    let s = server().await;
    let uri = format!("/api/v1/works/{}/artwork", s.heat);
    let choices = s.json(OWNER, Method::GET, &uri, None).await;
    let poster = choices["kinds"][0]["options"][0]["id"].as_str().unwrap().to_owned();
    let backdrop = choices["kinds"][1]["options"][0]["id"].as_str().unwrap().to_owned();

    // One picture that isn't there: nothing is chosen, not even the poster.
    let wrong = s
        .send(
            Some(OWNER),
            Method::PATCH,
            &uri,
            Some(json!({ "choose": { "poster": poster, "backdrop": Uuid::from_u128(77) } })),
        )
        .await;
    assert_eq!(wrong.status(), StatusCode::NOT_FOUND);
    let choices = s.json(OWNER, Method::GET, &uri, None).await;
    assert_eq!(choices["kinds"][0]["by_owner"], false, "the poster wasn't chosen");
    assert_eq!(choices["kinds"][1]["by_owner"], false);
    let other = s.send(Some(OWNER), Method::PATCH, &uri, Some(json!({ "choose": { "thumb": null } }))).await;
    assert_eq!(other.status(), StatusCode::NOT_FOUND, "only posters, backdrops and logos");
    let empty = s.send(Some(OWNER), Method::PATCH, &uri, Some(json!({ "choose": {} }))).await;
    assert_eq!(empty.status(), StatusCode::NO_CONTENT, "nothing to choose");
    let none = s.send(Some(OWNER), Method::PATCH, &uri, Some(json!({ "pick": 1 }))).await;
    assert_eq!(none.status(), StatusCode::BAD_REQUEST);

    let chosen = s
        .send(Some(OWNER), Method::PATCH, &uri, Some(json!({ "choose": { "poster": poster, "backdrop": backdrop } })))
        .await;
    assert_eq!(chosen.status(), StatusCode::NO_CONTENT);
    let choices = s.json(OWNER, Method::GET, &uri, None).await;
    assert_eq!(choices["kinds"][0]["by_owner"], true);
    assert_eq!(choices["kinds"][1]["by_owner"], true);

    // Null lets the server choose again.
    let back = s.send(Some(OWNER), Method::PATCH, &uri, Some(json!({ "choose": { "backdrop": null } }))).await;
    assert_eq!(back.status(), StatusCode::NO_CONTENT);
    let choices = s.json(OWNER, Method::GET, &uri, None).await;
    assert_eq!(choices["kinds"][0]["by_owner"], true, "the poster stays");
    assert_eq!(choices["kinds"][1]["by_owner"], false);
}

#[tokio::test]
async fn search_finds_people_by_the_start_of_a_word_of_their_names() {
    let s = server().await;
    let found = s.json(SAM, Method::GET, "/api/v1/search?q=niro", None).await;
    let people = found["people"].as_array().unwrap();
    assert_eq!(people.len(), 1, "{found}");
    assert_eq!(
        (people[0]["name"].as_str(), people[0]["works"].as_i64(), people[0]["role"].as_str()),
        (Some("Robert De Niro"), Some(2), Some("cast"))
    );
    let found = s.json(SAM, Method::GET, "/api/v1/search?q=mich%20man", None).await;
    assert_eq!(found["people"][0]["name"], "Michael Mann");
    assert_eq!(found["people"][0]["role"], "director", "both jobs in one work: directing comes first");
    let found = s.json(SAM, Method::GET, "/api/v1/search?q=ichael", None).await;
    assert_eq!(found["people"], json!([]), "from the start of a word");
}
