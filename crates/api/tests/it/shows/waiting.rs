//! Shows in Needs a match: each listed once, by its folder, however many of
//! its episodes wait, and never counted without being listed.

use super::*;

const LIST: &str = "/api/v1/libraries/needs-match";

/// Adds the files at `paths` as episodes of `title`, a show looked up and
/// not matched, with one candidate.
async fn waiting(s: &Server, title: &str, paths: &[(&str, &[i64])], n: u8) -> Uuid {
    for (at, (path, numbers)) in (0u8..).zip(paths) {
        let (mut part, mut guess) = Server::episode_file(title, 1, numbers, n + at);
        part.file.path = (*path).into();
        let name = scan::episodes::parse_episode(path, 2027);
        let episode = guess.episode.as_mut().unwrap();
        (episode.show_folder, episode.folder) = (name.show_folder, name.folder);
        s.catalog.add_copy(s.location, vec![part], &guess).await.unwrap();
    }
    let show = s.work("show", title).await;
    run(
        s,
        r#"INSERT INTO match_attempts (work_id, tried, provider, candidates)
           VALUES (?1, 0, 'tmdb', '[{"id": "2316", "title": "The Office", "year": 2005, "score": 40}]')"#,
        show,
    )
    .await;
    show
}

async fn run(s: &Server, sql: &'static str, id: Uuid) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(sql).bind(id).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn a_show_waiting_is_listed_once_by_its_folder() {
    let s = server().await;
    let show = waiting(
        &s,
        "Kestrel",
        &[
            ("Kestrel (2021) {tvdb-81189}/Season 1/Kestrel S01E01.mkv", &[1]),
            ("Kestrel (2021) {tvdb-81189}/Season 1/Kestrel S01E02E03.mkv", &[2, 3]),
            ("Kestrel (2021) {tvdb-81189}/Season 1/Kestrel S01E04.mkv", &[4]),
        ],
        20,
    )
    .await;
    for uri in [LIST.to_owned(), format!("{LIST}?library={}", s.library)] {
        let list = s.get(&uri).await;
        assert_eq!(list["total"], 1, "{list}");
        assert_eq!(list["items"].as_array().unwrap().len(), 1, "counted, so listed: {list}");
        let item = &list["items"][0];
        assert_eq!((item["id"].as_str(), item["kind"].as_str()), (Some(show.to_string().as_str()), Some("show")));
        assert_eq!(item["title"], "Kestrel");
        assert_eq!(item["path"], "/shows/Kestrel (2021) {tvdb-81189}", "its folder, not an episode's file");
        assert_eq!(item["parsed"], json!({ "title": "Kestrel", "year": 2021, "tvdb_id": 81189 }));
        assert_eq!(item["files"], 3, "a file of two episodes is one");
        assert_eq!(item["alike"], 0);
        assert_eq!((&item["candidates"][0]["id"], &item["candidates"][0]["kind"]), (&json!("2316"), &json!("show")));
    }
    // Its episodes' files are as far as they go: the scan isn't left
    // waiting for them.
    let scan = s.get(&format!("/api/v1/libraries/{}/scan", s.library)).await;
    assert_eq!(scan["identified"], scan["files"], "{scan}");
}

#[tokio::test]
async fn a_show_without_a_folder_of_its_own_is_its_locations() {
    let s = server().await;
    waiting(&s, "Lantern", &[("Season 1/Lantern S01E01.mkv", &[1])], 20).await;
    let list = s.get(LIST).await;
    assert_eq!(
        (&list["items"][0]["path"], &list["items"][0]["parsed"]["title"]),
        (&json!("/shows"), &json!("Lantern"))
    );
}

#[tokio::test]
async fn a_page_of_shows_is_as_long_as_asked() {
    let s = server().await;
    for (n, title) in (20u8..).zip(["Kestrel", "Lantern", "Orchard"]) {
        let path = format!("{title}/{title} S01E01.mkv");
        waiting(&s, title, &[(path.as_str(), &[1])], n).await;
    }
    let mut seen = Vec::new();
    let mut after = String::new();
    loop {
        let page = s.get(&format!("{LIST}?limit=1{after}")).await;
        assert_eq!((page["total"].as_u64(), page["items"].as_array().unwrap().len()), (Some(3), 1), "{page}");
        seen.push(page["items"][0]["title"].as_str().unwrap().to_owned());
        let Some(next) = page["next"].as_str() else { break };
        after = format!("&after={next}");
    }
    seen.sort();
    assert_eq!(seen, ["Kestrel", "Lantern", "Orchard"]);
}

#[tokio::test]
async fn a_show_whose_files_have_gone_is_neither_counted_nor_listed() {
    let s = server().await;
    let show = waiting(&s, "Kestrel", &[("Kestrel/Kestrel S01E01.mkv", &[1])], 20).await;
    // Kept in its library for a request alone, with nothing to play.
    run(&s, "UPDATE library_works SET copies = 0, reachable = 0, added = NULL WHERE root_id = ?1", show).await;
    assert_eq!(s.get(LIST).await, json!({ "items": [], "total": 0 }));
}

#[tokio::test]
async fn a_show_waiting_is_matched_or_made_the_owners_own_whole() {
    let s = server().await;
    let paths: &[(&str, &[i64])] = &[("Kestrel/Kestrel S01E01.mkv", &[1]), ("Kestrel/Kestrel S01E02.mkv", &[2])];
    let show = waiting(&s, "Kestrel", paths, 20).await;
    let own = format!("{LIST}/{show}/own");
    assert_eq!(s.send(Method::POST, &own, None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.get(LIST).await["total"], 0);
    assert_eq!(s.get(&format!("/api/v1/shows/{show}")).await["origin"], "owners_own");
    let scan = s.get(&format!("/api/v1/libraries/{}/scan", s.library)).await;
    assert_eq!(scan["identified"], scan["files"], "nothing left to look up");
    assert_eq!(scan["fetched"], 2, "its two have nothing to fetch: {scan}");
    assert_eq!(s.send(Method::POST, &own, None).await.status(), StatusCode::NOT_FOUND, "it isn't waiting now");

    let other = waiting(&s, "Orchard", &[("Orchard/Orchard S01E05.mkv", &[5])], 30).await;
    let choice = json!({ "provider": "tmdb", "id": "2316" });
    let matched = s.send(Method::POST, &format!("/api/v1/works/{other}/match"), Some(choice)).await;
    assert_eq!(matched.status(), StatusCode::OK, "{}", json(matched).await);
    assert_eq!(s.get(LIST).await["total"], 0);
}

#[tokio::test]
async fn a_shows_close_call_is_a_shows() {
    let s = server().await;
    let show = s.work("show", "Severance").await;
    run(
        &s,
        r#"INSERT INTO match_close_calls (id, work_id, decided, provider, settled, chosen)
           VALUES (?1, ?1, 1, 'tmdb', 'votes', '{"id": "95396", "title": "Severance"}')"#,
        show,
    )
    .await;
    let calls = s.get("/api/v1/libraries/close-calls").await;
    let call = &calls["items"][0];
    assert_eq!((&call["path"], &call["parsed"]["title"]), (&json!("/shows/Severance"), &json!("Severance")), "{call}");
    assert_eq!(call["chosen"]["kind"], "show");
}
