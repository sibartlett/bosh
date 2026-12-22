use super::*;
use context::Clock;
use std::time::Duration;

const MEMBER: Viewer = Viewer { admin: false, ..OWNER };
const OTHER: Uuid = Uuid::from_u128(3);
const MINUTE: Duration = Duration::from_secs(60);

async fn household() -> Server {
    household_as(MEMBER).await
}

async fn household_as(viewer: Viewer) -> Server {
    let s = server_as(viewer).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, 'sam', 0)")
        .bind(MEMBER.account)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO profiles (id, account_id, name, role, main, created)
        VALUES (?1, ?2, 'Sam', 3, 1, 0), (?3, ?2, 'Other', 3, 0, 0)",
    )
    .bind(MEMBER.profile)
    .bind(MEMBER.account)
    .bind(OTHER)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    s
}

#[tokio::test]
async fn choices_override_the_list_and_recent_watches_for_one_profile() {
    let s = household().await;
    let show = s.work("show", "Severance").await;
    let episode = s.work("episode", "Half Loop").await;
    let page = format!("/api/v1/shows/{show}");
    let follow = format!("/api/v1/works/{show}/follow");
    let profile = MEMBER.profile;
    assert_eq!(s.get(&page).await["following"], false);
    s.catalog.set_listed(profile, show, true).await.unwrap();
    assert_eq!(s.get(&page).await["following"], true);
    s.catalog.set_listed(profile, show, false).await.unwrap();
    assert_eq!(s.get(&page).await["following"], false);
    s.catalog.mark_watched(profile, episode, catalog::Mark::Watched).await.unwrap();
    s.clock.advance(60 * 24 * 60 * MINUTE);
    assert_eq!(s.get(&page).await["following"], true);
    s.clock.advance(Duration::from_millis(1));
    assert_eq!(s.get(&page).await["following"], false);
    let mut changes = s.catalog.people_changes();
    let choose = |following: Value| s.send(Method::PUT, &follow, Some(json!({ "following": following })));
    for was in [Value::Null, Value::Bool(false)] {
        let response = choose(Value::Bool(false)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(json(response).await, json!({ "following": false, "was_following": was }));
    }
    assert_eq!(changes.recv().await.unwrap().fields, [catalog::DataField::Following]);
    assert!(changes.is_empty());
    s.catalog.set_listed(profile, show, true).await.unwrap();
    assert_eq!(s.get(&page).await["following"], false);
    // Undo puts back no choice, so the list decides again.
    let undone = json(choose(Value::Null).await).await;
    assert_eq!(undone, json!({ "following": null, "was_following": false }));
    assert_eq!(s.get(&page).await["following"], true);
    s.catalog.set_listed(profile, show, false).await.unwrap();
    assert_eq!(s.get(&page).await["following"], false);
    s.catalog.set_listed(profile, show, true).await.unwrap();
    assert_eq!(choose(Value::Bool(true)).await.status(), StatusCode::OK);
    s.catalog.set_listed(profile, show, false).await.unwrap();
    assert_eq!(s.get(&page).await["following"], true);
    assert_eq!(s.get(&format!("/api/v1/works/{show}")).await["following"], true);
    let cards = s.get(&format!("/api/v1/libraries/{}/works", s.library)).await;
    let card = cards["items"].as_array().unwrap().iter().find(|w| w["id"] == show.to_string()).unwrap();
    assert_eq!(card["following"], true);
    assert!(s.catalog.followed_shows(OTHER, &[show]).await.unwrap().is_empty());
    let follow_it = Some(json!({ "following": true }));
    assert_eq!(
        s.send(Method::PUT, &format!("/api/v1/works/{episode}/follow"), follow_it).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(s.send(Method::PUT, &follow, Some(json!({}))).await.status(), StatusCode::BAD_REQUEST);
    s.api.seer().limits().set(profile, limits::Limits { libraries: Some(vec![]), ..Default::default() }).await.unwrap();
    assert_eq!(choose(Value::Bool(false)).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_recording_rule_follows_its_catalog_show_until_removed() {
    let s = household().await;
    let show = s.work("show", "Severance").await;
    let episode = s.work("episode", "Half Loop").await;
    let profile = MEMBER.profile;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO live_rules(id,profile_id,library_id,kind,title,created)
        VALUES(?1,?2,?3,'series','Guide title',0)",
    )
    .bind(OTHER)
    .bind(profile)
    .bind(s.library)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO live_recordings(id,rule_id,profile_id,library_id,work_id,program_key,channel_id,channel_name,
        program_start,program_stop,start,stop,title,state,created)
        VALUES(?1,?1,?2,?3,?4,'one',?1,'One',0,1,0,1,'Pilot','recorded',0)",
    )
    .bind(OTHER)
    .bind(profile)
    .bind(s.library)
    .bind(episode)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert!(s.catalog.followed_shows(profile, &[show]).await.unwrap().contains(&show));
    assert!(
        s.catalog.coming_soon(&catalog::Access::everything(), profile).await.unwrap().iter().any(|e| e.show == show)
    );
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM live_rules").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert!(s.catalog.followed_shows(profile, &[show]).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_season_settles_once_for_followers_and_only_counts_visible_episodes() {
    let s = household().await;
    let show = s.work("show", "Severance").await;
    let profile = MEMBER.profile;
    s.catalog.set_listed(profile, show, true).await.unwrap();
    s.catalog.set_following(OTHER, show, Some(true)).await.unwrap();
    s.add("Severance", 1, &[3], 5).await;
    s.clock.advance(9 * MINUTE);
    s.add("Severance", 2, &[1], 6).await;
    s.catalog.set_following(OTHER, show, Some(false)).await.unwrap();
    let history = "/api/v1/notifications";
    s.clock.advance(MINUTE);
    s.api.notify().await.unwrap();
    assert_eq!(s.get(history).await["unread"], 0);
    s.clock.advance(9 * MINUTE);
    s.api.notify().await.unwrap();
    let page = s.get(history).await;
    assert_eq!(page["unread"], 1, "{page}");
    let notice = &page["items"][0];
    assert_eq!(notice["kind"], "new_episodes");
    assert_eq!(notice["link"], format!("/works/{show}"));
    assert_eq!(notice["count"], 2);
    assert_eq!(notice["body"], "Severance");
    assert!(notifications::inbox::history(&s.db, OTHER, context::unix_ms(s.clock.now())).await.unwrap().is_empty());
    hide_third_episode(&s).await;
    let after = s.get(history).await;
    assert_eq!(after["items"][0]["count"], 1);
    assert_eq!(after["items"][0]["body"], "Severance · S2 E1");
}

#[tokio::test]
async fn returning_files_late_follows_and_hidden_episodes_dont_notify() {
    let s = household().await;
    let show = s.work("show", "Severance").await;
    let profile = MEMBER.profile;
    s.catalog.set_following(profile, show, Some(true)).await.unwrap();
    s.catalog.set_reachable(s.location, false).await.unwrap();
    s.catalog.set_reachable(s.location, true).await.unwrap();
    assert!(
        notifications::inbox::pending(&s.db, context::unix_ms(s.clock.now()))
            .await
            .unwrap()
            .iter()
            .all(|e| e.kind != "new_episodes")
    );
    hide_third_episode(&s).await;
    s.add("Severance", 1, &[3], 5).await;
    s.catalog.set_following(OTHER, show, Some(true)).await.unwrap();
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    assert_eq!(s.get("/api/v1/notifications").await["unread"], 0);
    assert!(notifications::inbox::history(&s.db, OTHER, context::unix_ms(s.clock.now())).await.unwrap().is_empty());
}

async fn hide_third_episode(s: &Server) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO work_tags(work_id,kind,value) SELECT id,'label','hidden' FROM works WHERE title='In Perpetuity'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    s.api
        .seer()
        .limits()
        .set(MEMBER.profile, limits::Limits { hidden: vec!["hidden".into()], ..Default::default() })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_second_library_only_notifies_followers_without_the_first_copy() {
    let s = household().await;
    let show = s.work("show", "Severance").await;
    let episode = s.work("episode", "Half Loop").await;
    let second = s
        .catalog
        .add_library(NewLibrary {
            name: "Second".into(),
            kind: "shows".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/second".into() }],
        })
        .await
        .unwrap();
    s.catalog.set_following(MEMBER.profile, show, Some(true)).await.unwrap();
    s.catalog.set_following(OTHER, show, Some(true)).await.unwrap();
    s.api
        .seer()
        .limits()
        .set(OTHER, limits::Limits { libraries: Some(vec![second.library.id]), ..Default::default() })
        .await
        .unwrap();
    s.catalog.set_reachable(s.location, false).await.unwrap();
    let (part, mut guess) = Server::episode_file("Severance", 1, &[2], 7);
    guess.ids.push(("tmdb", "95396".into()));
    assert_eq!(s.catalog.add_copy(second.locations[0].id, vec![part], &guess).await.unwrap(), episode);
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    let now = context::unix_ms(s.clock.now());
    let episodes = |stories: Vec<notifications::inbox::Story>| {
        stories.into_iter().filter(|story| story.kind == "new_episodes").count()
    };
    assert_eq!(episodes(notifications::inbox::history(&s.db, MEMBER.profile, now).await.unwrap()), 0);
    assert_eq!(episodes(notifications::inbox::history(&s.db, OTHER, now).await.unwrap()), 1);
}

#[tokio::test]
async fn a_rule_preview_never_shows_another_profiles_follows() {
    let s = household_as(OWNER).await;
    let show = s.work("show", "Severance").await;
    s.catalog.set_following(OTHER, show, Some(true)).await.unwrap();
    let rule = json!({"version":1,"kind":"show",
        "match":{"all":[{"field":"title","op":"contains","values":["Severance"]}]},
        "sort":{"by":"title"}});
    for profile in [OWNER.profile, OTHER] {
        let request = json!({"rule":rule, "profile":profile, "library":s.library});
        let response = s.send(Method::POST, "/api/v1/rules/count", Some(request)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let page = json(response).await;
        let card = &page["items"][0];
        assert_eq!(card["id"], show.to_string());
        assert_eq!(card.get("following"), (profile == OWNER.profile).then_some(&Value::Bool(false)));
    }
}

#[tokio::test]
async fn the_bell_shows_a_range_for_one_run_of_episodes() {
    let s = household().await;
    let show = s.work("show", "Severance").await;
    s.catalog.set_following(MEMBER.profile, show, Some(true)).await.unwrap();
    s.add("Severance", 2, &[2], 7).await;
    s.add("Severance", 2, &[1], 6).await;
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    let page = s.get("/api/v1/notifications").await;
    assert_eq!(page["items"][0]["body"], "Severance · S2 E1–2");
}
