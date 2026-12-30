//! Saved selections over HTTP, with fake players on the remote socket.

use super::*;

async fn list(server: &Server, who: &str) -> Value {
    let (status, body) = call(server, who, "GET", GROUPS, None).await;
    assert_eq!(status, 200, "{body}");
    body
}

async fn save(server: &Server, who: &str, name: &str, members: &[String]) -> (u16, Value) {
    call(server, who, "POST", GROUPS, Some(json!({ "name": name, "members": members }))).await
}

async fn players(server: &Server, who: &str, count: u128) -> (Vec<Socket>, Vec<String>) {
    let mut sockets = Vec::new();
    let mut ids = Vec::new();
    for n in 1..=count {
        let mut socket = connect(server, who).await;
        ids.push(tab_hello(&mut socket, n, 1).await);
        sockets.push(socket);
    }
    (sockets, ids)
}

fn path(group: &Value) -> String {
    format!("{GROUPS}/{}", group["id"].as_str().unwrap())
}

#[tokio::test]
async fn groups_keep_browsers_across_tabs_renames_and_disconnects() {
    let server = server_made(Duration::from_secs(30), Devices::Browsers).await;
    let (mut sockets, ids) = players(&server, "sam", 2).await;
    let mut tab = connect(&server, "sam").await;
    assert_eq!(tab_hello(&mut tab, 1, 2).await, ids[0]);
    assert_eq!(list(&server, "sam").await["devices"].as_array().unwrap().len(), 2);
    assert_eq!(save(&server, "sam", "Both", &[ids[0].clone(), ids[0].clone()]).await.0, 422);
    let (status, group) = save(&server, "sam", "  Both  ", &ids).await;
    assert_eq!(status, 201, "{group}");
    assert_eq!(group["name"], "Both");
    assert_eq!(group["members"][0]["id"], ids[0]);
    assert_eq!(group["members"][1]["id"], ids[1]);
    assert_eq!(group["hidden"], 0);
    assert_eq!(list(&server, "sam-too").await["groups"], json!([group]));

    let device = format!("/api/v1/devices/{}", Uuid::from_u128(2));
    assert_eq!(call(&server, "sam", "PATCH", &device, Some(json!({"name":"Desk"}))).await.0, 200);
    assert_eq!(list(&server, "sam").await["groups"][0]["members"][1]["name"], "Desk");
    drop(sockets.pop());
    assert_eq!(next_of(&mut tab, "target_gone").await["id"], ids[1]);
    let mut replacement = connect(&server, "sam").await;
    let other = hello(&mut replacement, "Desk").await;
    let listed = list(&server, "sam").await;
    let offline = &listed["groups"][0]["members"][1];
    assert_eq!(offline, &json!({"id":ids[1], "name":"Desk", "available":false, "apple_tv":false}));
    assert_eq!(save(&server, "sam", "Offline", &ids).await.0, 422);
    let uri = path(&group);
    let rename = json!({"name":"New name", "version":1});
    let (status, renamed) = call(&server, "sam", "PATCH", &uri, Some(rename.clone())).await;
    assert_eq!(status, 200, "{renamed}");
    assert_eq!(renamed["members"][1], *offline);
    // Saving while disconnected must not keep a custom name after it is cleared.
    assert_eq!(call(&server, "sam", "PATCH", &device, Some(json!({"name":null}))).await.0, 200);
    assert_eq!(list(&server, "sam").await["groups"][0]["members"][1]["name"], "Safari on Mac");
    assert_eq!(call(&server, "sam", "PATCH", &uri, Some(rename)).await.0, 409);
    let change = json!({"remove":[ids[1]], "add":[other], "version":2});
    let (status, changed) = call(&server, "sam", "PATCH", &uri, Some(change)).await;
    assert_eq!(status, 200, "{changed}");
    assert_eq!(changed["members"][1]["id"], other);
    assert_eq!(call(&server, "sam", "DELETE", &format!("{uri}?version=1"), None).await.0, 409);
    assert_eq!(call(&server, "sam", "DELETE", &format!("{uri}?version=3"), None).await.0, 204);
    assert_eq!(list(&server, "sam").await["groups"], json!([]));
}

#[tokio::test]
async fn names_and_members_are_checked_together_within_one_account() {
    let server = server_made(Duration::from_secs(30), Devices::Browsers).await;
    let (_players, ids) = players(&server, "sam", 11).await;
    let (_others, others) = players(&server, "alex", 2).await;
    assert_ne!(ids[0], others[0]);
    for members in [&ids[..1], &ids[..], &others[..]] {
        assert_eq!(save(&server, "sam", "Group", members).await.0, 422);
    }
    for name in ["   ", &"é".repeat(41), "Line\nbreak"] {
        assert_eq!(save(&server, "sam", name, &ids[..2]).await.0, 422);
    }
    let name = "É".repeat(40);
    let (status, group) = save(&server, "sam", &name, &ids[..10]).await;
    assert_eq!(status, 201, "{group}");
    let taken = format!(" {} ", name.to_lowercase());
    assert_eq!(save(&server, "sam", &taken, &ids[..2]).await.0, 422);
    assert_eq!(save(&server, "sam", "Also", &ids[..2]).await.0, 201);
    let uri = path(&group);
    for field in ["add", "remove"] {
        let mut edit = json!({"version":1});
        edit[field] = json!([others[0]]);
        let (status, refused) = call(&server, "sam", "PATCH", &uri, Some(edit)).await;
        assert_eq!(status, 422);
        assert!(refused["details"]["fields"][field].is_string(), "{refused}");
    }
    for change in [
        json!({"name":"also"}),
        json!({"add":[ids[10]]}),
        json!({"remove":&ids[..9]}),
        json!({"add":[ids[0]]}),
        json!({"remove":[ids[0]], "add":[others[0]]}),
    ] {
        let mut edit = change;
        edit["version"] = json!(1);
        assert_eq!(call(&server, "sam", "PATCH", &uri, Some(edit)).await.0, 422);
    }
    assert_eq!(list(&server, "sam").await["groups"][1], group);
    assert_eq!(list(&server, "alex").await["groups"], json!([]));
    assert_eq!(save(&server, "alex", &name, &others).await.0, 201);
    let edit = json!({"version":1, "name":"Other"});
    assert_eq!(call(&server, "alex", "PATCH", &uri, Some(edit)).await.0, 404);
    assert_eq!(call(&server, "alex", "DELETE", &format!("{uri}?version=1"), None).await.0, 404);
    assert_eq!(list(&server, "sam").await["groups"][1], group);
}

#[tokio::test]
async fn only_one_save_can_take_the_last_place_and_edits_still_work() {
    let server = server_made(Duration::from_secs(30), Devices::Browsers).await;
    let (_players, ids) = players(&server, "sam", 2).await;
    let (status, first) = save(&server, "sam", "First", &ids).await;
    assert_eq!(status, 201);
    let mut tx = server.db.write().await.unwrap();
    sqlx::query(
        "WITH RECURSIVE numbers(n) AS (SELECT 2 UNION ALL SELECT n+1 FROM numbers WHERE n+1 < ?1)
         INSERT INTO playback_device_groups (id, account_id, name, name_key, version, members)
         SELECT randomblob(16), account_id, n, n, 1, members FROM numbers, playback_device_groups",
    )
    .bind(playback::groups::GROUPS_AT_MOST)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let (left, right) = tokio::join!(save(&server, "sam", "Left", &ids), save(&server, "sam", "Right", &ids));
    assert!(matches!((left.0, right.0), (201, 422) | (422, 201)));
    let rename = json!({"version":1, "name":"Renamed"});
    assert_eq!(call(&server, "sam", "PATCH", &path(&first), Some(rename)).await.0, 200);
    let (_others, others) = players(&server, "alex", 2).await;
    assert_eq!(save(&server, "alex", "First", &others).await.0, 201);
}

#[tokio::test]
async fn a_browsers_remote_name_survives_going_offline_after_an_edit() {
    let server = server_made(Duration::from_secs(30), Devices::Browsers).await;
    let (mut sockets, ids) = players(&server, "sam", 2).await;
    let (status, group) = save(&server, "sam", "Both", &ids).await;
    assert_eq!(status, 201);
    drop(sockets.pop());
    next_of(&mut sockets[0], "target_gone").await;
    let mut changed = connect(&server, "sam").await;
    say(&mut changed, json!({"type":"hello", "device":Uuid::from_u128(2), "name":"Desk", "can":["play"]})).await;
    assert_eq!(next_of(&mut changed, "announced").await["id"], ids[1]);
    let listed = list(&server, "sam").await;
    assert_eq!(listed["devices"][0]["name"], "Desk");
    let device = format!("/api/v1/devices/{}", Uuid::from_u128(2));
    assert_eq!(call(&server, "sam", "PATCH", &device, Some(json!({"name":"Office"}))).await.0, 200);
    let edit = json!({"version":1, "name":"Renamed"});
    assert_eq!(call(&server, "sam", "PATCH", &path(&group), Some(edit)).await.0, 200);
    drop(changed);
    next_of(&mut sockets[0], "target_gone").await;
    assert_eq!(list(&server, "sam").await["groups"][0]["members"][1]["name"], "Office");
    assert_eq!(call(&server, "sam", "PATCH", &device, Some(json!({"name":null}))).await.0, 200);
    let listed = list(&server, "sam").await;
    assert_eq!(listed["groups"][0]["members"][1]["name"], "Desk");
    assert_eq!(listed["groups"][0]["members"][1]["available"], false);
}

#[tokio::test]
async fn any_viewing_limit_prevents_changes_including_the_main_profiles() {
    let server = server_made(Duration::from_secs(30), Devices::Browsers).await;
    let (_players, ids) = players(&server, "child", 2).await;
    let (status, group) = save(&server, "child", "First", &ids).await;
    assert_eq!(status, 201, "{group}");
    let uri = path(&group);
    let delete = format!("{uri}?version=1");
    let limits = server.api.seer().limits();
    for profile in [SAMS_CHILD.profile, SAM.profile] {
        limits.set(profile, limits::Limits { hidden: vec!["Older".into()], ..Default::default() }).await.unwrap();
        let listed = list(&server, "child").await;
        assert_eq!(listed["groups"], json!([group]));
        assert_eq!(listed["can_edit"], false);
        assert_eq!(save(&server, "child", "Second", &ids).await.0, 403);
        let edit = json!({"version":1, "name":"Renamed"});
        assert_eq!(call(&server, "child", "PATCH", &uri, Some(edit)).await.0, 403);
        assert_eq!(call(&server, "child", "DELETE", &delete, None).await.0, 403);
        limits.set(profile, Default::default()).await.unwrap();
    }
    let parent = list(&server, "sam").await;
    assert_eq!(parent["can_edit"], true);
    assert_eq!(parent["groups"][0]["members"][0]["available"], false);
    assert_eq!(parent["devices"], json!([]));
    assert_eq!(call(&server, "sam", "DELETE", &delete, None).await.0, 204);
}

struct NoDiscovery;
impl cast::Look for NoDiscovery {
    fn look<'a>(&'a self, _: &'a [std::net::Ipv4Addr]) -> Pin<Box<dyn Future<Output = Vec<cast::Found>> + Send + 'a>> {
        panic!("a saved group must not start discovery")
    }
}

pub(super) async fn home(db: &db::Db, yes: bool) {
    let mut tx = db.write().await.unwrap();
    sqlx::query("UPDATE accounts SET home = ? WHERE id = ?")
        .bind(yes)
        .bind(SAM.account)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

pub(super) async fn with_tvs(
    api: Api,
    context: Context,
    db: &db::Db,
    catalog: catalog::Catalog,
    playback: playback::Playback,
    screens: Option<cast::airplay::player::fake::Receivers>,
) -> Api {
    use cast::Protocol::{AirPlay, Cast};
    home(db, true).await;
    if screens.is_some() {
        let mut tx = db.write().await.unwrap();
        sqlx::query("UPDATE accounts SET home=1 WHERE id=?").bind(ALEX.account).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }
    for (n, id, protocol, model) in [
        (1, "tv", AirPlay, "AppleTV14,1"),
        (2, "unpaired", AirPlay, "AppleTV5,3"),
        (3, "receiver", AirPlay, "Receiver"),
        (4, "cast", Cast, "Chromecast"),
        (5, "old-key", AirPlay, "AppleTV14,1"),
        (6, "den", AirPlay, "AppleTV5,3"),
    ] {
        if n == 6 && screens.is_none() {
            continue;
        }
        let found = cast::Found {
            id: id.into(),
            name: format!("Screen {n}"),
            protocol,
            model: Some(model.into()),
            address: std::net::SocketAddr::from(([127, 0, 0, n], 7000)),
            video: true,
        };
        cast::store::add(db, context.new_id(), &found, 0).await.unwrap();
        if protocol == AirPlay && id != "unpaired" {
            let paired = cast::airplay::pairing::Paired { id: context.new_id().to_string(), public_key: vec![3; 32] };
            let key = if id == "old-key" { [2; 32] } else { [1; 32] };
            cast::store::save_pairing(
                db,
                &cast::store::Sealer::derive(&key),
                context.random(),
                id,
                &found.name,
                &paired,
                0,
            )
            .await
            .unwrap();
        }
    }
    let mut options = cast::Options::new(cast::Listening {
        address: std::net::SocketAddr::from(([127, 0, 0, 1], 8096)),
        loopback: true,
    });
    options.look = Box::new(NoDiscovery);
    let casting = cast::Casting::new(context, db.clone(), catalog, playback, &[1; 32], options);
    casting.simulate_receivers(screens.unwrap_or_default());
    casting.load().await.unwrap();
    let api = api.with_casting(casting.clone());
    casting.set_casting(true).await.unwrap();
    api
}

#[tokio::test]
async fn tv_access_and_pairing_are_checked_again_and_hidden_members_survive_edits() {
    let server = server_made(Duration::from_secs(30), Devices::BrowsersAndTvs).await;
    let (_players, mut ids) = players(&server, "sam", 10).await;
    let tv = cast::target_id("airplay:tv").to_string();
    let listed = list(&server, "sam").await;
    assert_eq!(listed["devices"].as_array().unwrap().len(), 11);
    for key in ["airplay:unpaired", "airplay:old-key", "airplay:receiver", "cast:cast"] {
        let pair = [ids[0].clone(), cast::target_id(key).to_string()];
        assert_eq!(save(&server, "sam", "Screens", &pair).await.0, 422);
    }
    ids.insert(0, tv.clone());
    let (status, group) = save(&server, "sam", "Screens", &ids[..10]).await;
    assert_eq!(status, 201, "{group}");
    assert_eq!(
        group["members"][0],
        json!({"id":tv, "name":"Screen 1", "apple_tv":true, "available":true, "synchronized":true})
    );
    let uri = path(&group);
    home(&server.db, false).await;
    let listed = list(&server, "sam").await;
    assert_eq!(listed["groups"][0]["hidden"], 1);
    assert!(!listed.to_string().contains(&tv));
    assert!(!listed.to_string().contains("Screen 1"));
    assert_eq!(save(&server, "sam", "Other", &ids[..2]).await.0, 422);
    for edit in [json!({"version":1,"remove":[tv]}), json!({"version":1,"add":[ids[10]]})] {
        assert_eq!(call(&server, "sam", "PATCH", &uri, Some(edit)).await.0, 422);
    }
    let edit = json!({"version":1, "name":"Here", "remove":[ids[1]], "add":[ids[10]]});
    let (status, changed) = call(&server, "sam", "PATCH", &uri, Some(edit)).await;
    assert_eq!(status, 200, "{changed}");
    assert_eq!(changed["hidden"], 1);
    assert!(!changed.to_string().contains(&tv));
    home(&server.db, true).await;
    cast::store::forget_pairing(&server.db, "tv").await.unwrap();
    let again = list(&server, "sam").await;
    assert_eq!(again["groups"][0]["members"][0]["id"], tv);
    assert_eq!(again["groups"][0]["members"][0]["available"], false);
    assert_eq!(save(&server, "sam", "Other", &ids[..2]).await.0, 422);
}

#[tokio::test]
async fn simultaneous_changes_cannot_overwrite_each_other() {
    let server = server_made(Duration::from_secs(30), Devices::Browsers).await;
    let (_players, ids) = players(&server, "sam", 2).await;
    let (status, group) = save(&server, "sam", "First", &ids).await;
    assert_eq!(status, 201, "{group}");
    let uri = path(&group);
    let (left, right) = tokio::join!(
        call(&server, "sam", "PATCH", &uri, Some(json!({"version":1, "name":"Left"}))),
        call(&server, "child", "PATCH", &uri, Some(json!({"version":1, "name":"Right"}))),
    );
    let (saved, refused) = if left.0 == 200 { (left, right) } else { (right, left) };
    assert_eq!((saved.0, refused.0), (200, 409));
    assert_eq!(saved.1["version"], 2);
    assert_eq!(list(&server, "sam").await["groups"], json!([saved.1]));
}

#[tokio::test]
async fn a_group_neither_carries_state_nor_sends_a_command() {
    let server = server_made(Duration::from_secs(30), Devices::Browsers).await;
    let (mut sockets, ids) = players(&server, "sam", 2).await;
    let mut observer = connect(&server, "sam").await;
    next(&mut observer).await;
    let work = Uuid::from_u128(999);
    say(
        &mut sockets[0],
        json!({"type":"state","state":{"playing":"playing", "work":work,
        "title":"Private", "position_ms":1000}}),
    )
    .await;
    assert_eq!(next_of(&mut observer, "target").await["target"]["state"]["title"], "Private");
    let mut remote = connect(&server, "sam").await;
    say(&mut remote, json!({"type":"hello", "device":Uuid::from_u128(90), "name":"Pause only", "can":["pause"]})).await;
    let id = next_of(&mut remote, "announced").await["id"].as_str().unwrap().to_owned();
    assert_eq!(save(&server, "sam", "Pair", &[ids[0].clone(), id]).await.0, 422);
    for socket in &mut sockets {
        next_of(socket, "target").await;
        drain(socket).await;
    }
    let (status, group) = save(&server, "sam", "Pair", &ids).await;
    assert_eq!(status, 201, "{group}");
    for who in ["sam", "child"] {
        let listed = list(&server, who).await;
        assert_eq!(
            listed["groups"][0]["members"][0],
            json!({
                "id":ids[0], "name":"Safari on Mac", "apple_tv":false, "available":who == "sam"
            })
        );
        assert!(!listed.to_string().contains("Private"));
        assert!(!listed.to_string().contains(&work.to_string()));
    }
    for socket in &mut sockets {
        quiet(socket).await;
    }
}
