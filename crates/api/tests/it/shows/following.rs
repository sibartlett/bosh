use super::*;
use context::Clock;
use std::time::Duration;

pub(super) const MEMBER: Viewer = Viewer { admin: false, ..OWNER };
const OTHER: Uuid = Uuid::from_u128(3);
const MINUTE: Duration = Duration::from_secs(60);

pub(super) async fn household() -> Server {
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
        VALUES(?1,?1,?2,?3,?4,'one',?1,'One',0,1,0,1,'Pilot','scheduled',0)",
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
    let state = async |query: &'static str| {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query(query).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        s.catalog.follows_show(profile, show).await.unwrap()
    };
    assert!(!state("UPDATE live_recordings SET state = 'canceled'").await, "none of its recordings are left");
    assert!(state("UPDATE live_recordings SET state = 'recorded'").await);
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
    assert_eq!(notice["title"], "2 new episodes of Severance");
    assert_eq!(notice["body"], "Ready to watch", "two seasons are no one run");
    assert!(notifications::inbox::history(&s.db, OTHER, context::unix_ms(s.clock.now())).await.unwrap().is_empty());
    hide_third_episode(&s).await;
    let after = s.get(history).await;
    assert_eq!(after["items"][0]["count"], 1);
    assert_eq!(after["items"][0]["title"], "1 new episode of Severance", "never counts one it can't see");
    assert_eq!(after["items"][0]["body"], "Season 2, episode 1");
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

pub(super) async fn hide_third_episode(s: &Server) {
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
    s.catalog.set_listed(MEMBER.profile, show, true).await.unwrap();
    s.catalog.set_listed(OTHER, show, true).await.unwrap();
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
    let told = async |profile| -> Vec<String> {
        let stories = notifications::inbox::history(&s.db, profile, now).await.unwrap();
        let mut kinds: Vec<_> = stories.into_iter().map(|story| story.kind).collect();
        kinds.sort();
        kinds
    };
    assert!(told(MEMBER.profile).await.is_empty());
    assert_eq!(told(OTHER).await, ["list_available"]);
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
    assert_eq!(page["items"][0]["title"], "2 new episodes of Severance");
    assert_eq!(page["items"][0]["body"], "Season 2, episodes 1 to 2");
}

/// What's waiting to be told of arrivals.
async fn arrivals(s: &Server) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT kind FROM notification_events WHERE kind IN ('new_episodes', 'list_available') ORDER BY kind",
    )
    .fetch_all(s.db.read())
    .await
    .unwrap()
}

/// The file of an episode of Severance's first season.
async fn file_of(s: &Server, number: i64) -> Uuid {
    sqlx::query_scalar("SELECT id FROM files WHERE path LIKE 'Severance/%E0' || ?1 || '.mkv'")
        .bind(number)
        .fetch_one(s.db.read())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_file_that_returns_or_is_replaced_is_no_news() {
    let s = household().await;
    let show = s.work("show", "Severance").await;
    s.catalog.set_following(MEMBER.profile, show, Some(true)).await.unwrap();
    s.catalog.set_listed(MEMBER.profile, show, true).await.unwrap();
    let files = [file_of(&s, 1).await, file_of(&s, 2).await];
    s.catalog.files_missing(&files).await.unwrap();
    s.clock.advance(MINUTE);
    s.catalog.files_returned(&files).await.unwrap();
    assert!(arrivals(&s).await.is_empty(), "returned");

    s.catalog.files_missing(&files).await.unwrap();
    let (mut part, guess) = Server::episode_file("Severance", 1, &[2], 9);
    part.file.path = part.file.path.replace(".mkv", " 2160p.mkv");
    s.catalog.add_copy(s.location, vec![part], &guess).await.unwrap();
    assert!(arrivals(&s).await.is_empty(), "replaced by a better copy");
}

#[tokio::test]
async fn an_episode_found_while_its_share_is_away_is_told_once_its_back() {
    let s = household().await;
    let show = s.work("show", "Severance").await;
    s.catalog.set_following(MEMBER.profile, show, Some(true)).await.unwrap();
    s.catalog.set_listed(MEMBER.profile, show, true).await.unwrap();
    s.catalog.set_reachable(s.location, false).await.unwrap();
    s.add("Severance", 1, &[3], 5).await;
    assert!(arrivals(&s).await.is_empty());
    for reachable in [true, false, true] {
        s.catalog.set_reachable(s.location, reachable).await.unwrap();
        assert_eq!(arrivals(&s).await, ["new_episodes"], "the show itself was there already");
    }
}

/// The Office, matched by hand to Severance: merged into it.
async fn office_is_severance(s: &Server, office: Uuid) {
    let body = json!({ "provider": "tmdb", "id": "95396" });
    let response = s.send(Method::POST, &format!("/api/v1/works/{office}/match"), Some(body)).await;
    assert_eq!(response.status(), StatusCode::OK, "{}", json(response).await);
}

#[tokio::test]
async fn a_merge_keeps_what_was_told_and_announces_nothing_old() {
    let s = household_as(OWNER).await;
    let (office, severance) = (s.work("show", "The Office").await, s.work("show", "Severance").await);
    for show in [office, severance] {
        s.catalog.set_following(OWNER.profile, show, Some(true)).await.unwrap();
        s.catalog.set_listed(OWNER.profile, show, true).await.unwrap();
    }
    s.add("The Office", 2, &[1], 6).await;
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    let history = "/api/v1/notifications";
    let before = s.get(history).await;
    assert_eq!(before["items"].as_array().unwrap().len(), 1, "{before}");
    assert_eq!(before["items"][0]["link"], format!("/works/{office}"));

    s.clock.advance(2 * 24 * 60 * MINUTE);
    office_is_severance(&s, office).await;
    assert!(arrivals(&s).await.is_empty());
    let after = s.get(history).await;
    assert_eq!(after["items"].as_array().unwrap().len(), 1, "{after}");
    assert_eq!(after["items"][0]["link"], format!("/works/{severance}"));
    assert_eq!(after["items"][0]["title"], "1 new episode of Severance");
}

#[tokio::test]
async fn an_episode_matched_just_after_its_scan_is_news_of_the_show_it_joins() {
    let s = household_as(OWNER).await;
    let (office, severance) = (s.work("show", "The Office").await, s.work("show", "Severance").await);
    s.catalog.set_following(OWNER.profile, severance, Some(true)).await.unwrap();
    // Its other files, days old by then, are no news.
    s.clock.advance(2 * 24 * 60 * MINUTE);
    s.add("The Office", 2, &[1], 6).await;
    s.clock.advance(MINUTE);
    office_is_severance(&s, office).await;
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    let page = s.get("/api/v1/notifications").await;
    assert_eq!(page["items"][0]["title"], "1 new episode of Severance", "{page}");
}

#[tokio::test]
async fn a_push_names_the_show_and_counts_only_what_the_profile_sees() {
    let s = household().await;
    let show = s.work("show", "Severance").await;
    s.catalog.set_following(MEMBER.profile, show, Some(true)).await.unwrap();
    let (fake, push) = crate::push::fake(&s.db, Context::new(s.clock.clone(), Arc::new(SeededRandom::new(4))));
    let _ = s.api.clone().with_push(push.clone());
    let phone = Uuid::from_u128(0xa);
    let subscription = fake.keys("https://push.test/phone", 1);
    push.subscribe(MEMBER.profile, phone, None, &[phone], &subscription).await.unwrap();
    s.add("Severance", 1, &[3], 5).await;
    hide_third_episode(&s).await;
    // Two episodes in one file, and each show told of apart.
    s.add("Severance", 2, &[1, 2], 6).await;
    let office = s.work("show", "The Office").await;
    s.catalog.set_following(MEMBER.profile, office, Some(true)).await.unwrap();
    s.add("The Office", 0, &[1], 7).await;
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    let words = |notice: &Value| [notice["title"].clone(), notice["body"].clone()];
    let mut sent: Vec<_> = fake.messages().iter().map(words).collect();
    sent.sort_by_key(|words| words[0].to_string());
    assert_eq!(
        sent,
        [["1 new episode of The Office", "Special 1"], ["2 new episodes of Severance", "Season 2, episodes 1 to 2"],]
    );
    let page = s.get("/api/v1/notifications").await;
    let mut listed: Vec<_> = page["items"].as_array().unwrap().iter().map(words).collect();
    listed.sort_by_key(|words| words[0].to_string());
    assert_eq!(listed, sent, "the bell says the same");
}

#[tokio::test]
async fn a_push_to_a_browser_on_another_profile_names_no_show() {
    let s = household().await;
    let show = s.work("show", "Severance").await;
    s.catalog.set_following(MEMBER.profile, show, Some(true)).await.unwrap();
    let context = Context::new(s.clock.clone(), Arc::new(SeededRandom::new(4)));
    let now = context.now_ms();
    let (fake, push) = crate::push::fake(&s.db, context);
    let _ = s.api.clone().with_push(push.clone());
    let (tablet, session) = (Uuid::from_u128(0xa), Uuid::from_u128(0x5e));
    // The browser's session, on the other profile since it subscribed.
    for profile in [MEMBER.profile, OTHER] {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO sessions (id, token_hash, account_id, profile_id, created, last_used)
             VALUES (?1, ?1, ?2, ?3, ?4, ?4) ON CONFLICT (id) DO UPDATE SET profile_id = ?3",
        )
        .bind(session)
        .bind(MEMBER.account)
        .bind(profile)
        .bind(now)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        if profile == MEMBER.profile {
            let keys = fake.keys("https://push.test/tablet", 1);
            push.subscribe(MEMBER.profile, tablet, Some(session), &[tablet], &keys).await.unwrap();
        }
    }
    s.add("Severance", 2, &[1, 2], 6).await;
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    let sent = fake.messages();
    assert_eq!(sent.len(), 1);
    assert_eq!((&sent[0]["title"], &sent[0]["body"]), (&json!("2 new episodes"), &json!("Ready to watch")));
}

#[tokio::test]
async fn an_episode_that_left_the_show_isnt_counted_as_its() {
    let s = household().await;
    let (show, office) = (s.work("show", "Severance").await, s.work("show", "The Office").await);
    s.catalog.set_following(MEMBER.profile, show, Some(true)).await.unwrap();
    s.add("Severance", 2, &[1], 6).await;
    s.add("Severance", 2, &[2], 7).await;
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    let story = async || s.get("/api/v1/notifications").await["items"][0].clone();
    assert_eq!(story().await["title"], "2 new episodes of Severance");
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "UPDATE works SET root_id = ?1 WHERE kind = 'episode' AND root_id = ?2 AND \"index\" = 2
             AND parent_id IN (SELECT id FROM works WHERE \"index\" = 2)",
    )
    .bind(office)
    .bind(show)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(story().await["title"], "1 new episode of Severance");
    // A show with no title yet.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET title = ' ' WHERE id = ?1").bind(show).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(story().await["title"], "1 new episode");
}

#[tokio::test]
async fn an_episode_told_of_isnt_told_again_when_its_show_merges() {
    let s = household_as(OWNER).await;
    let (office, severance) = (s.work("show", "The Office").await, s.work("show", "Severance").await);
    s.clock.advance(2 * 24 * 60 * MINUTE);
    for show in [office, severance] {
        s.catalog.set_following(OWNER.profile, show, Some(true)).await.unwrap();
    }
    // One Severance's listing has, and one of a season it hasn't.
    s.add("The Office", 2, &[1], 6).await;
    s.add("The Office", 3, &[1], 7).await;
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    office_is_severance(&s, office).await;
    s.clock.advance(20 * MINUTE);
    s.api.notify().await.unwrap();
    let page = s.get("/api/v1/notifications").await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1, "{page}");
    assert_eq!(page["items"][0]["count"], 2);
}

#[tokio::test]
async fn a_new_season_that_joins_a_show_whole_is_news_of_it() {
    let s = household_as(OWNER).await;
    let (office, severance) = (s.work("show", "The Office").await, s.work("show", "Severance").await);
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
    let only_second = limits::Limits { libraries: Some(vec![second.library.id]), ..Default::default() };
    s.api.seer().limits().set(OTHER, only_second).await.unwrap();
    s.catalog.set_following(OTHER, severance, Some(true)).await.unwrap();
    s.catalog.set_listed(OTHER, severance, true).await.unwrap();
    let (part, mut guess) = Server::episode_file("The Office", 3, &[1], 7);
    guess.ids.push(("tmdb", "2316".into()));
    s.catalog.add_copy(second.locations[0].id, vec![part], &guess).await.unwrap();
    assert!(arrivals(&s).await.is_empty());
    office_is_severance(&s, office).await;
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    let stories = notifications::inbox::history(&s.db, OTHER, context::unix_ms(s.clock.now())).await.unwrap();
    let told: Vec<_> = stories.iter().map(|story| (story.kind.as_str(), story.subject)).collect();
    assert_eq!(told, [("list_available", Some(severance))]);
}

#[tokio::test]
async fn a_listed_shows_first_episodes_come_with_the_news_that_its_here() {
    let s = household_as(OWNER).await;
    let show = s.work("show", "Severance").await;
    let mut tx = s.db.write().await.unwrap();
    for query in ["DELETE FROM files", "DELETE FROM library_works"] {
        sqlx::query(query).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    for profile in [OWNER.profile, OTHER] {
        s.catalog.set_listed(profile, show, true).await.unwrap();
    }
    let add = async |number: i64, n: u8| {
        let (part, mut guess) = Server::episode_file("Severance", 2, &[number], n);
        guess.ids.push(("tmdb", "95396".into()));
        s.catalog.add_copy(s.location, vec![part], &guess).await.unwrap();
    };
    // Without the one, the other still tells.
    let mut prefs = notifications::inbox::recipient(&s.db, OTHER).await.unwrap().unwrap().preferences;
    prefs.kinds.insert("list_available".into(), Default::default());
    notifications::inbox::save(&s.db, OTHER, &prefs).await.unwrap();
    add(1, 6).await;
    s.api.notify().await.unwrap();
    s.clock.advance(5 * MINUTE);
    add(2, 7).await;
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    let told = async |profile| -> Vec<(String, i64)> {
        let now = context::unix_ms(s.clock.now());
        let stories = notifications::inbox::history(&s.db, profile, now).await.unwrap();
        stories.into_iter().map(|story| (story.kind, story.amount)).collect()
    };
    let one = |kind: &str, amount| (kind.to_owned(), amount);
    assert_eq!(told(OWNER.profile).await, [one("list_available", 1)]);
    assert_eq!(told(OTHER).await, [one("new_episodes", 2)]);
    // The next one is news of its own.
    add(3, 5).await;
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    assert_eq!(told(OWNER.profile).await, [one("new_episodes", 1), one("list_available", 1)]);
}

/// A show in OWNER's list with nothing there to watch yet, and what they're
/// told of it from then on.
async fn listed_and_not_here(s: &Server) -> Uuid {
    let show = s.work("show", "Severance").await;
    let mut tx = s.db.write().await.unwrap();
    for query in ["DELETE FROM files", "DELETE FROM library_works"] {
        sqlx::query(query).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    s.catalog.set_listed(OWNER.profile, show, true).await.unwrap();
    show
}

async fn second_season(s: &Server, number: i64, n: u8) -> Uuid {
    let (part, mut guess) = Server::episode_file("Severance", 2, &[number], n);
    guess.ids.push(("tmdb", "95396".into()));
    s.catalog.add_copy(s.location, vec![part], &guess).await.unwrap()
}

async fn told_kinds(s: &Server) -> Vec<String> {
    let now = context::unix_ms(s.clock.now());
    let stories = notifications::inbox::history(&s.db, OWNER.profile, now).await.unwrap();
    let mut kinds: Vec<_> = stories.into_iter().map(|story| story.kind).collect();
    kinds.sort();
    kinds
}

#[tokio::test]
async fn an_episode_just_after_the_news_that_its_show_is_here_isnt_told_apart() {
    let s = household_as(OWNER).await;
    let show = listed_and_not_here(&s).await;
    // The first one tells of the show alone, as one matched into it does.
    s.catalog.set_following(OWNER.profile, show, Some(false)).await.unwrap();
    second_season(&s, 1, 6).await;
    s.api.notify().await.unwrap();
    s.catalog.set_following(OWNER.profile, show, Some(true)).await.unwrap();
    s.clock.advance(MINUTE);
    second_season(&s, 2, 7).await;
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    assert_eq!(told_kinds(&s).await, ["list_available"]);
    second_season(&s, 3, 5).await;
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    assert_eq!(told_kinds(&s).await, ["list_available", "new_episodes"], "the next one is news");
}

#[tokio::test]
async fn a_listed_show_that_was_requested_is_told_of_once_when_the_request_is_ready() {
    let s = household_as(OWNER).await;
    let show = listed_and_not_here(&s).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO requests(id,profile_id,work_id,library_id,connection_id,episodes,seasons,made,seq,title_id)
         VALUES(?1,?2,?3,?4,?1,'seasons','[2]',1,1,1)",
    )
    .bind(Uuid::from_u128(0x71))
    .bind(OWNER.profile)
    .bind(show)
    .bind(s.library)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let want = async |id: u8, episode: Uuid| {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO wants(id,work_id,reason,library_id,state,since,seq) VALUES(?1,?2,'request',?3,'wanted',1,?4)",
        )
        .bind(Uuid::from_u128(id.into()))
        .bind(episode)
        .bind(s.library)
        .bind(i64::from(id))
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO want_requests SELECT ?1, id FROM requests")
            .bind(Uuid::from_u128(id.into()))
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    };
    let ready = async || {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query("UPDATE wants SET state = 'met'").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    // Asked for by an episode the catalog knows already.
    want(0x71, s.work("episode", "Half Loop").await).await;
    second_season(&s, 1, 6).await;
    s.api.notify().await.unwrap();
    assert!(told_kinds(&s).await.is_empty(), "the request will tell of it");
    s.clock.advance(5 * MINUTE);
    second_season(&s, 2, 7).await;
    ready().await;
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    assert_eq!(told_kinds(&s).await, ["requests"]);
    // More asked for later leaves New episodes to tell of what arrives.
    s.clock.advance(60 * MINUTE);
    let third = second_season(&s, 3, 5).await;
    want(0x72, third).await;
    ready().await;
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    assert_eq!(told_kinds(&s).await, ["new_episodes", "requests", "requests"]);
}

#[tokio::test]
async fn a_request_that_isnt_ready_never_keeps_the_episodes_quiet() {
    let s = household_as(OWNER).await;
    let show = listed_and_not_here(&s).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO requests(id,profile_id,work_id,library_id,connection_id,episodes,seasons,made,seq,title_id)
         VALUES(?1,?2,?3,?4,?1,'seasons','[2]',1,1,1)",
    )
    .bind(Uuid::from_u128(0x71))
    .bind(OWNER.profile)
    .bind(show)
    .bind(s.library)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    second_season(&s, 1, 6).await;
    s.api.notify().await.unwrap();
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    assert_eq!(told_kinds(&s).await, ["new_episodes"]);
}

#[tokio::test]
async fn a_list_told_of_a_show_isnt_told_again_when_it_merges() {
    let s = household_as(OWNER).await;
    let (office, severance) = (s.work("show", "The Office").await, s.work("show", "Severance").await);
    // As it was once its last copies had gone for good.
    let mut tx = s.db.write().await.unwrap();
    for query in ["DELETE FROM files", "DELETE FROM library_works"] {
        sqlx::query(query).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    for show in [office, severance] {
        s.catalog.set_listed(OWNER.profile, show, true).await.unwrap();
    }
    let (part, mut guess) = Server::episode_file("The Office", 3, &[1], 7);
    guess.ids.push(("tmdb", "2316".into()));
    s.catalog.add_copy(s.location, vec![part], &guess).await.unwrap();
    assert_eq!(arrivals(&s).await, ["list_available", "new_episodes"]);
    s.clock.advance(10 * MINUTE);
    s.api.notify().await.unwrap();
    s.clock.advance(30 * MINUTE);
    office_is_severance(&s, office).await;
    assert!(arrivals(&s).await.is_empty());
}

#[tokio::test]
async fn a_new_season_that_joins_a_show_while_offline_is_told_once_its_back() {
    let s = household_as(OWNER).await;
    let (office, severance) = (s.work("show", "The Office").await, s.work("show", "Severance").await);
    s.catalog.set_following(OWNER.profile, severance, Some(true)).await.unwrap();
    s.clock.advance(2 * 24 * 60 * MINUTE);
    s.add("The Office", 3, &[1], 7).await;
    s.catalog.set_reachable(s.location, false).await.unwrap();
    office_is_severance(&s, office).await;
    assert!(arrivals(&s).await.is_empty());
    s.catalog.set_reachable(s.location, true).await.unwrap();
    assert_eq!(arrivals(&s).await, ["new_episodes"]);
}
