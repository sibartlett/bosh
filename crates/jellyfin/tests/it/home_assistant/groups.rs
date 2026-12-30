//! Real account, coordinator and playback routes with two simulated tabs.

use super::*;

pub(super) mod airplay;
mod syncplay;

const GROUPS: &str = "/api/v1/playback/groups";
const RUNNING: &str = "/api/v1/playback/synchronized-sessions";

impl Server {
    // Rebuild both APIs, the target registry, coordinator and playback
    // over the same database and server key. No sockets survive.
    async fn restart(&mut self) {
        self.api.stop();
        (&mut self.serving).await.unwrap().unwrap();
        self.api = (self.rebuild)();
        self.router = self.api.router();
        let listener = tokio::net::TcpListener::bind(self.address).await.unwrap();
        self.serving = tokio::spawn(self.api.serve(listener));
    }

    async fn web(&self, method: Method, path: &str, body: Option<Value>) -> Value {
        let headers = [("cookie", self.sam.as_str()), ("x-requested-with", "web")];
        let response = self.send(method, path, body, &headers).await;
        if response.status() == StatusCode::NO_CONTENT {
            return Value::Null;
        }
        let status = response.status();
        let value = json(response).await;
        assert!(status.is_success(), "{path} {status}: {value}");
        value
    }

    async fn command(&self, token: &str, id: &str, path: &str, expected: u16) {
        let uri = format!("/Sessions/{id}/{path}");
        let response = self.call(Some(token), Method::POST, &uri, None).await;
        assert_eq!(response.status(), expected, "{path}");
    }

    async fn group(&self, token: &str, id: &str) -> Value {
        let list = self.get(token, &format!("/Sessions?DeviceId={id}")).await;
        assert_eq!(list.as_array().unwrap().len(), 1);
        assert_eq!(list[0]["Id"], id);
        list[0].clone()
    }

    async fn save_pair(&self, token: &str) -> (Tab, Tab, String, String) {
        let a = Tab::open(self, 1, true).await;
        let b = Tab::open(self, 2, true).await;
        let body = json!({"name":"Both rooms","members":[a.id,b.id]});
        let saved = self.web(Method::POST, GROUPS, Some(body)).await;
        let path = format!("{GROUPS}/{}", saved["id"].as_str().unwrap());
        let list = self.get(token, "/Sessions").await;
        let player = list.as_array().unwrap().iter().find(|s| s["DeviceName"] == "Both rooms").unwrap();
        assert_eq!(player["Capabilities"]["SupportsPersistentIdentifier"], true);
        assert_eq!(player["Capabilities"]["SupportsMediaControl"], true);
        assert_eq!(player["DeviceId"], player["Id"]);
        assert_eq!(player["PlayableMediaTypes"], json!(["Video"]));
        assert_eq!(player["SupportedCommands"], json!([]));
        assert!(player.get("NowPlayingItem").is_none());
        (a, b, path, player["Id"].as_str().unwrap().to_owned())
    }
}

struct Tab {
    socket: Socket,
    device: Uuid,
    id: Value,
}

impl Tab {
    async fn open(s: &Server, n: u128, synchronized: bool) -> Self {
        let mut socket = web_socket(s, &s.sam).await;
        let device = Uuid::from_u128(n);
        say(
            &mut socket,
            json!({"type":"hello","device":device,"can":["play","volume","tracks"],"synchronized":synchronized}),
        )
        .await;
        let id = until(&mut socket, |m| m["type"] == "announced").await["id"].clone();
        Self { socket, device, id }
    }

    async fn plan(&mut self, mode: &str) -> Value {
        until(&mut self.socket, |m| m["type"] == "sync" && m["plan"]["mode"] == mode).await["plan"].clone()
    }

    async fn load(&mut self, s: &Server, plan: &Value) -> Value {
        let body = json!({
            "work":plan["work"], "device": self.device, "sync_ticket":plan["ticket"],
            "profile":{"containers":["mp4"], "video":[{"codec":"h264"}], "audio_decode":["aac"],
                "hls":{"segments":["ts","fmp4"],"variants":true},"seamless_switch":false}
        });
        let play = s.web(Method::POST, "/api/v1/play", Some(body)).await;
        self.report(plan, "ready", play["session"].clone()).await;
        play["session"].clone()
    }

    // Wait for the server to process the preceding reading before moving the clock.
    async fn barrier(&mut self) {
        say(&mut self.socket, json!({"type":"command","target":Uuid::nil(),"id":73,"command":{"type":"stop"}})).await;
        until(&mut self.socket, |m| m["type"] == "error" && m["id"] == 73).await;
    }

    async fn report(&mut self, plan: &Value, state: &str, playback: Value) {
        say(
            &mut self.socket,
            json!({"type":"sync","reading":{
                "ticket":plan["ticket"], "session":plan["session"], "revision":plan["revision"],
                "at_ms":plan["at_ms"],"position_ms":plan["position_ms"],"state":state,"playback":playback
            }}),
        )
        .await;
    }
}

#[tokio::test]
async fn a_failure_between_scheduling_and_start_cancels_every_room() {
    for failure in ["failed", "disconnect", "buffering"] {
        check_failed_start(failure, false).await;
        check_failed_start(failure, true).await;
    }
    check_failed_start("silent", true).await;
}

async fn check_failed_start(failure: &str, delayed: bool) {
    let s = server().await;
    let (token, _, _) = s.sign_in("sam").await;
    let (mut a, mut b, _, id) = s.save_pair(&token).await;
    s.command(&token, &id, &format!("Playing?ItemIds={}", s.work), 204).await;
    let first = a.plan("prepare").await;
    let second = b.plan("prepare").await;
    let media_a = a.load(&s, &first).await;
    let media_b = b.load(&s, &second).await;
    let start = a.plan("play").await;
    let mut scheduled = b.plan("play").await;
    assert!(scheduled["at_ms"].as_i64().unwrap() > second["at_ms"].as_i64().unwrap());
    if delayed {
        // A's confirmation reaches the server before B's earlier
        // failure. Even a poll in between must not drop B's check.
        s.clock.advance(Duration::from_millis(600));
        a.report(&start, "playing", media_a.clone()).await;
        a.barrier().await;
        s.group(&token, &id).await;
    }
    if failure == "disconnect" {
        drop(b);
    } else if failure == "silent" {
        s.clock.advance(Duration::from_secs(11));
    } else {
        scheduled["at_ms"] = second["at_ms"].clone();
        b.report(&scheduled, failure, media_b).await;
        if failure == "buffering" {
            let again = a.plan("prepare").await;
            a.report(&again, "ready", media_a).await;
            a.barrier().await;
            s.clock.advance(Duration::from_secs(11));
        }
    }
    a.plan("stop").await;
    assert_eq!(s.web(Method::GET, RUNNING, None).await, json!([]));
}

#[tokio::test]
async fn a_rescheduled_start_needs_fresh_confirmations_from_both_rooms() {
    for disconnect in [false, true] {
        let s = server().await;
        let (token, _, _) = s.sign_in("sam").await;
        let (mut a, mut b, _, id) = s.save_pair(&token).await;
        s.command(&token, &id, &format!("Playing?ItemIds={}", s.work), 204).await;
        let first = a.plan("prepare").await;
        let second = b.plan("prepare").await;
        let media_a = a.load(&s, &first).await;
        let media_b = b.load(&s, &second).await;
        let mut old = a.plan("play").await;
        let start_b = b.plan("play").await;
        s.clock.advance(Duration::from_millis(500));
        a.report(&old, "playing", media_a.clone()).await;
        a.barrier().await;
        b.report(&start_b, "buffering", media_b.clone()).await;
        let again_a = a.plan("prepare").await;
        let again_b = b.plan("prepare").await;
        a.report(&again_a, "ready", media_a.clone()).await;
        b.report(&again_b, "ready", media_b.clone()).await;
        let new = a.plan("play").await;
        let new_b = b.plan("play").await;
        s.clock.advance(Duration::from_millis(500));
        // Neither A's earlier start nor a delayed report for that
        // revision with a fresh timestamp confirms the new start.
        assert_ne!(old["revision"], new["revision"]);
        old["at_ms"] = new["at_ms"].clone();
        a.report(&old, "playing", media_a).await;
        a.barrier().await;
        b.report(&new_b, "playing", media_b).await;
        b.barrier().await;
        if disconnect {
            drop(a);
            until(&mut b.socket, |m| m["type"] == "target_gone").await;
        } else {
            s.clock.advance(Duration::from_secs(11));
        }
        assert_eq!(s.web(Method::GET, RUNNING, None).await, json!([]));
    }
}

#[tokio::test]
async fn a_stalled_correction_holds_every_room_only_until_all_have_started() {
    let s = server().await;
    let (token, _, _) = s.sign_in("sam").await;
    let (mut a, mut b, _, id) = s.save_pair(&token).await;
    s.command(&token, &id, &format!("Playing?ItemIds={}", s.work), 204).await;
    let first = a.plan("prepare").await;
    let second = b.plan("prepare").await;
    let media_a = a.load(&s, &first).await;
    let media_b = b.load(&s, &second).await;
    for started in [false, true] {
        let mut start_a = a.plan("play").await;
        let start_b = b.plan("play").await;
        s.clock.advance(Duration::from_millis(500));
        if started {
            b.report(&start_b, "playing", media_b.clone()).await;
            b.barrier().await;
        }
        start_a["position_ms"] = json!(start_a["position_ms"].as_i64().unwrap() + 3000);
        a.report(&start_a, "playing", media_a.clone()).await;
        let correction = a.plan("play").await;
        assert_ne!(start_a["revision"], correction["revision"]);
        s.clock.advance(Duration::from_millis(500));
        a.report(&correction, "buffering", media_a.clone()).await;
        let next = until(&mut a.socket, |m| m["type"] == "sync" && m["plan"]["mode"] != "play").await;
        assert_eq!(next["plan"]["mode"], "prepare");
        let sessions = s.web(Method::GET, RUNNING, None).await;
        assert_eq!(sessions[0]["members"].as_array().unwrap().len(), 2);
        if started {
            assert_eq!(sessions[0]["mode"], "play");
        } else {
            assert_eq!(sessions[0]["mode"], "prepare");
            let again_b = b.plan("prepare").await;
            a.report(&next["plan"], "ready", media_a.clone()).await;
            b.report(&again_b, "ready", media_b.clone()).await;
        }
    }
}

#[tokio::test]
async fn a_late_joiner_does_not_cancel_the_complete_saved_selection() {
    let s = server().await;
    let (token, _, _) = s.sign_in("sam").await;
    let (mut a, mut b, _, id) = s.save_pair(&token).await;
    let c = Tab::open(&s, 3, true).await;
    s.command(&token, &id, &format!("Playing?ItemIds={}", s.work), 204).await;
    let session = a.plan("prepare").await["session"].as_str().unwrap().to_owned();
    b.plan("prepare").await;
    s.web(Method::POST, &format!("{RUNNING}/{session}"), Some(json!({"action":"join","target":c.id}))).await;
    for tab in [&mut a, &mut b] {
        let prepare = tab.plan("prepare").await;
        tab.load(&s, &prepare).await;
        tab.barrier().await;
    }
    s.clock.advance(Duration::from_secs(11));
    assert_eq!(a.plan("play").await["at_ms"], b.plan("play").await["at_ms"]);
}

#[tokio::test]
async fn queue_edits_can_be_retried_once_the_replacement_takes_over() {
    let s = server().await;
    let (token, _, _) = s.sign_in("sam").await;
    let (mut a, mut b, _, id) = s.save_pair(&token).await;
    let add = format!("Playing?PlayCommand=PlayLast&ItemIds={}", s.work);
    let mut previous = None;
    for work in [s.work, s.episode] {
        s.command(&token, &id, &format!("Playing?ItemIds={work}"), 204).await;
        if let Some(old) = previous {
            s.command(&token, &id, &add, 503).await;
            let queue = s.web(Method::GET, &format!("/api/v1/playback/{old}/queue"), None).await;
            assert_eq!(queue["now"]["work"], json!(s.work));
            assert_eq!(queue["next"], json!([]));
        }
        let first = a.plan("prepare").await;
        previous = Some(first["session"].as_str().unwrap().to_owned());
        let second = b.plan("prepare").await;
        let media_a = a.load(&s, &first).await;
        let media_b = b.load(&s, &second).await;
        let start_a = a.plan("play").await;
        let start_b = b.plan("play").await;
        s.clock.advance(Duration::from_millis(500));
        a.report(&start_a, "playing", media_a).await;
        b.report(&start_b, "playing", media_b).await;
        a.barrier().await;
        b.barrier().await;
    }
    s.command(&token, &id, &add, 204).await;
    assert_eq!(s.group(&token, &id).await["NowPlayingQueue"][1]["Id"], s.work.simple().to_string());
    // After both rooms confirm playback, the usual disconnect rules apply.
    drop(b);
    until(&mut a.socket, |m| m["type"] == "target_gone").await;
    assert_eq!(s.group(&token, &id).await["NowPlayingItem"]["Type"], "Episode");
}

#[tokio::test]
async fn an_open_feed_checks_new_limits_before_listing_the_queue() {
    let s = server().await;
    let (token, profile, _) = s.sign_in("sam").await;
    let (_a, _b, _, id) = s.save_pair(&token).await;
    s.command(&token, &id, &format!("Playing?ItemIds={}", s.work), 204).await;
    let add = format!("Playing?PlayCommand=PlayLast&ItemIds={}", s.episode);
    s.command(&token, &id, &add, 204).await;
    let mut socket =
        tokio_tungstenite::connect_async(format!("ws://{}/socket?ApiKey={token}", s.address)).await.unwrap().0;
    until(&mut socket, |m| m["MessageType"] == "ForceKeepAlive").await;
    restrict(&s, &profile).await;
    let limits = limits::Limits { libraries: Some(vec![s.library]), ..Default::default() };
    s.limits.set(Uuid::parse_str(&profile).unwrap(), limits).await.unwrap();
    say(&mut socket, json!({"MessageType":"SessionsStart","Data":"0,1500"})).await;
    let feed = until(&mut socket, |m| m["MessageType"] == "Sessions").await;
    let player = feed["Data"].as_array().unwrap().iter().find(|p| p["Id"] == id).unwrap();
    assert_eq!(player["NowPlayingItem"]["Name"], "Heat");
    assert!(!player.to_string().contains(&s.episode.simple().to_string()));
    s.command(&token, &id, &add, 404).await;
}

#[tokio::test]
async fn an_unreadable_saved_selection_leaves_ordinary_players_listed() {
    let s = server().await;
    let (token, _, _) = s.sign_in("sam").await;
    let (a, _b, _, id) = s.save_pair(&token).await;
    let mut socket =
        tokio_tungstenite::connect_async(format!("ws://{}/socket?ApiKey={token}", s.address)).await.unwrap().0;
    say(&mut socket, json!({"MessageType":"SessionsStart","Data":"0,1000"})).await;
    let first = until(&mut socket, |m| m["MessageType"] == "Sessions").await;
    assert!(first["Data"].as_array().unwrap().iter().any(|p| p["Id"] == id));
    let members: String =
        sqlx::query_scalar("SELECT members FROM playback_device_groups").fetch_one(s.db.read()).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE playback_device_groups SET members = '[{},{}]'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let response = s.get(&token, "/Sessions").await;
    let feed = until(&mut socket, |m| m["MessageType"] == "Sessions").await;
    for list in [&response, &feed["Data"]] {
        let sessions = list.as_array().unwrap();
        assert!(sessions.iter().any(|p| p["Id"] == a.id.as_str().unwrap().replace('-', "")));
        assert!(sessions.iter().all(|p| p["Id"] != id));
    }
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE playback_device_groups SET members = ?1").bind(members).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let recovered = until(&mut socket, |m| m["MessageType"] == "Sessions").await;
    assert!(recovered["Data"].as_array().unwrap().iter().any(|p| p["Id"] == id));
}

#[tokio::test]
async fn idle_player_starts_one_shared_clock_and_queue() {
    let s = server().await;
    let (token, profile, _) = s.sign_in("sam").await;
    let (mut a, mut b, path, id) = s.save_pair(&token).await;
    let filter = format!("/Sessions?DeviceId={id}&ControllableByUserId={profile}");
    assert_eq!(s.get(&token, &filter).await[0]["Id"], id);
    s.command(
        &token,
        &id,
        &format!("Playing?itemIds={}&playCommand=PlayNow&startPositionTicks=120000000", s.work.simple()),
        204,
    )
    .await;
    let first = a.plan("prepare").await;
    let second = b.plan("prepare").await;
    assert_eq!(first["session"], second["session"]);
    assert_ne!(first["ticket"], second["ticket"]);
    assert_eq!(first["position_ms"], 12_000);
    a.load(&s, &first).await;
    b.load(&s, &second).await;
    let start = a.plan("play").await;
    assert_eq!(start["at_ms"], b.plan("play").await["at_ms"]);
    s.clock.advance(Duration::from_millis(1500));
    let active = s.group(&token, &id).await;
    assert_eq!(active["NowPlayingItem"]["Name"], "Heat");
    assert_eq!(active["NowPlayingItem"]["RunTimeTicks"], 60_000_000_000_i64);
    assert!(active["NowPlayingItem"]["ImageTags"]["Primary"].is_string());
    assert_eq!(active["PlayState"]["PositionTicks"], 130_000_000);
    assert!(active["PlayState"].get("VolumeLevel").is_none());
    assert!(active["PlayState"].get("SubtitleStreamIndex").is_none());
    assert!(!active.to_string().contains(first["ticket"].as_str().unwrap()));
    for command in ["Command/VolumeUp", "Command/Mute", "Command/SetSubtitleStreamIndex"] {
        s.command(&token, &id, command, 400).await;
    }
    // Room controls still go down the individual socket.
    let room = a.id.as_str().unwrap();
    for (name, kind, argument) in [("SetVolume", "volume", "Volume"), ("SetAudioStreamIndex", "tracks", "Index")] {
        let path = format!("/Sessions/{room}/Command");
        let body = json!({"Name":name, "Arguments":{(argument): "1"}});
        let request = s.call(Some(&token), Method::POST, &path, Some(body));
        let reply = async {
            let sent = until(&mut a.socket, |m| m["type"] == "command").await;
            assert_eq!(sent["command"]["type"], kind);
            say(&mut a.socket, json!({"type":"answer","id":sent["id"],"ok":true})).await;
        };
        let (answer, ()) = tokio::join!(request, reply);
        assert_eq!(answer.status(), 204);
    }
    s.command(&token, &id, "Playing/Pause", 204).await;
    for tab in [&mut a, &mut b] {
        assert_eq!(tab.plan("pause").await["position_ms"], 13000);
    }
    s.command(&token, &id, "Playing/Seek?seekPositionTicks=420000000", 204).await;
    assert_eq!(s.group(&token, &id).await["PlayState"]["PositionTicks"], 420_000_000);
    s.command(&token, &id, "Playing/FastForward", 204).await;
    assert_eq!(s.group(&token, &id).await["PlayState"]["PositionTicks"], 520_000_000);
    s.command(&token, &id, "Playing/PreviousTrack", 204).await;
    assert_eq!(s.group(&token, &id).await["PlayState"]["PositionTicks"], 0);
    s.command(&token, &id, "Playing/Unpause", 204).await;
    assert_eq!(s.group(&token, &id).await["PlayState"]["IsPaused"], false);
    for (action, work) in [("PlayLast", s.work), ("PlayNext", s.episode)] {
        s.command(&token, &id, &format!("Playing?itemIds={work}&playCommand={action}"), 204).await;
    }
    assert_eq!(s.group(&token, &id).await["NowPlayingQueue"][1]["Id"], s.episode.simple().to_string());
    s.command(&token, &id, "Playing/NextTrack", 204).await;
    let item = s.group(&token, &id).await["NowPlayingItem"].clone();
    assert_eq!(item["Type"], "Episode");
    assert_eq!(item["ParentBackdropItemId"], s.show.simple().to_string());
    let sessions = s.web(Method::GET, RUNNING, None).await;
    assert_eq!(sessions.as_array().unwrap().len(), 1);
    assert_eq!(sessions[0]["id"], first["session"]);
    assert_eq!(sessions[0]["work"], s.episode.to_string());
    s.web(Method::PATCH, &path, Some(json!({"version":1,"name":"Two screens"}))).await;
    assert_eq!(s.group(&token, &id).await["DeviceName"], "Two screens");
    s.command(&token, &id, "Playing/Stop", 204).await;
    assert_eq!(s.web(Method::GET, RUNNING, None).await, json!([]));
    assert!(s.group(&token, &id).await.get("NowPlayingItem").is_none());
}

#[tokio::test]
async fn offline_and_incompatible_members_never_start_a_subset() {
    let mut s = server().await;
    let (token, profile, _) = s.sign_in("sam").await;
    let (a, b, path, id) = s.save_pair(&token).await;
    drop((a, b));
    s.restart().await;
    let play = format!("Playing?ItemIds={}", s.work);
    let filter = format!("/Sessions?DeviceId={id}&ControllableByUserId={profile}");
    assert_eq!(s.group(&token, &id).await["SupportsRemoteControl"], false);
    assert_eq!(s.get(&token, &filter).await, json!([]));
    let mut a = Tab::open(&s, 1, true).await;
    s.command(&token, &id, &play, 503).await;
    let b = Tab::open(&s, 2, false).await;
    s.command(&token, &id, &play, 503).await;
    assert_eq!(s.web(Method::GET, RUNNING, None).await, json!([]));
    drop(b);
    until(&mut a.socket, |m| m["type"] == "target_gone").await;
    let mut b = Tab::open(&s, 2, true).await;
    s.command(&token, &id, &play, 204).await;
    let first = a.plan("prepare").await;
    b.plan("prepare").await;
    a.report(&first, "failed", Value::Null).await;
    b.plan("stop").await;
    assert_eq!(s.web(Method::GET, RUNNING, None).await, json!([]));
    s.command(&token, &id, &play, 204).await;
    let second = b.plan("prepare").await;
    b.load(&s, &second).await;
    s.clock.advance(Duration::from_secs(11));
    assert_eq!(s.web(Method::GET, RUNNING, None).await, json!([]));
    b.plan("stop").await;
    s.web(Method::DELETE, &format!("{path}?version=1"), None).await;
    assert_eq!(s.get(&token, &format!("/Sessions?DeviceId={id}")).await, json!([]));
    s.command(&token, &id, &play, 404).await;
}

async fn junior_token(s: &Server, profile: &str) -> String {
    // Make another profile's token, then return to Sam before opening the players.
    let kid = s.web(Method::POST, "/api/v1/account/profiles", Some(json!({"name":"Junior"}))).await;
    s.web(Method::POST, "/api/v1/auth/switch", Some(json!({"profile":kid["id"]}))).await;
    let password = s.web(Method::POST, "/api/v1/account/app-passwords", Some(json!({"name":"Remote"}))).await;
    let login = json!({"username":"sam","Pw":password["password"]});
    let kid_login = json(s.call(None, Method::POST, "/Users/AuthenticateByName", Some(login)).await).await;
    let junior = kid_login["AccessToken"].as_str().unwrap();
    s.web(Method::POST, "/api/v1/auth/switch", Some(json!({"profile":Uuid::parse_str(profile).unwrap()}))).await;
    junior.to_owned()
}

#[tokio::test]
async fn account_profile_and_work_access_are_checked_on_every_command() {
    let s = server().await;
    let (token, profile, _) = s.sign_in("sam").await;
    let (other, _, _) = s.sign_in("alex").await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE accounts SET home = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let junior_token = junior_token(&s, &profile).await;
    let junior = junior_token.as_str();
    let (a, _b, _path, id) = s.save_pair(&token).await;
    assert_eq!(s.get(&other, &format!("/Sessions?DeviceId={id}")).await, json!([]));
    let play = format!("Playing?ItemIds={}", s.work);
    s.command(&other, &id, &play, 404).await;
    s.command(&token, &id, &play, 204).await;
    s.command(&other, &id, "Playing/Stop", 404).await;
    // Addressing a member still goes through that player's own checks,
    // including for transport that would affect every room.
    let room = a.id.as_str().unwrap();
    for command in ["Playing/Stop", "Command/VolumeUp", &play] {
        s.command(&other, room, command, 404).await;
        s.command(junior, room, command, 403).await;
    }
    assert_eq!(s.group(&token, &id).await["NowPlayingItem"]["Name"], "Heat");
    for viewer in [junior, &token] {
        if viewer == token {
            restrict(&s, &profile).await;
        }
        let hidden = s.group(viewer, &id).await;
        assert!(!hidden.to_string().contains(&s.work.simple().to_string()));
        assert!(hidden.get("NowPlayingItem").is_none());
        assert_eq!(hidden["NowPlayingQueue"], json!([]));
        assert!(hidden["PlayState"].get("PositionTicks").is_none());
        assert_eq!(hidden["SupportsMediaControl"], false);
        s.command(viewer, &id, "Playing/Stop", 404).await;
        s.command(viewer, &id, "Playing/NextTrack", 404).await;
        s.command(viewer, &id, &format!("{play}&PlayCommand=PlayLast"), 404).await;
        s.command(viewer, &id, &play, 503).await;
    }
}

#[tokio::test]
async fn one_time_choices_stay_private_and_deletion_only_removes_the_address() {
    let s = server().await;
    let (token, _, _) = s.sign_in("sam").await;
    let (a, b, path, id) = s.save_pair(&token).await;
    let body = json!({"members":[a.id,b.id],"work":s.work});
    let session = s.web(Method::POST, RUNNING, Some(body.clone())).await;
    assert!(s.group(&token, &id).await.get("NowPlayingItem").is_none());
    s.command(&token, &id, "Playing/Stop", 404).await;
    let route = format!("{RUNNING}/{}", session["id"].as_str().unwrap());
    s.web(Method::POST, &route, Some(json!({"action":"stop"}))).await;
    let mut saved = body;
    saved["group"] = json!(path.rsplit('/').next().unwrap());
    saved["version"] = json!(1);
    let session = s.web(Method::POST, RUNNING, Some(saved)).await;
    s.command(&token, &id, "Playing/Pause", 204).await;
    s.web(Method::DELETE, &format!("{path}?version=1"), None).await;
    s.command(&token, &id, "Playing/Stop", 404).await;
    let running = s.web(Method::GET, RUNNING, None).await;
    assert_eq!(running[0]["id"], session["id"]);
    assert_eq!(running[0]["mode"], "pause");
}

/// Run with the pinned Home Assistant environment in docs/jellyfin-clients.md.
/// The child gets a disposable app password on stdin and only the test port.
#[tokio::test]
#[ignore = "requires Home Assistant Core"]
async fn group_player_in_home_assistant_core() {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let mut s = server().await;
    let (token, profile, _) = s.sign_in("sam").await;
    let (mut a, mut b, path, id) = s.save_pair(&token).await;
    let password = s.web(Method::POST, "/api/v1/account/app-passwords", Some(json!({"name":"Automation"}))).await;
    let fixture = json!({"port":s.address.port(),"password":password["password"],"id":id,
                         "work":s.work.simple().to_string(),"episode":s.episode.simple().to_string()});
    let mut child = tokio::process::Command::new(std::env::var_os("BOSH_HA_PYTHON").unwrap())
        .arg("../../tools/jellyfin/group_players.py")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    input.write_all(format!("{fixture}\n").as_bytes()).await.unwrap();
    let mut step = async |name: &str| {
        let line = tokio::time::timeout(Duration::from_secs(45), output.next_line()).await.unwrap().unwrap();
        assert_eq!(line.as_deref(), Some(name));
    };
    step("load").await;
    for tab in [&mut a, &mut b] {
        let plan = tab.plan("prepare").await;
        tab.load(&s, &plan).await;
    }
    a.plan("play").await;
    b.plan("play").await;
    input.write_all(b"ok\n").await.unwrap();
    step("rename").await;
    a.plan("stop").await;
    b.plan("stop").await;
    s.web(Method::PATCH, &path, Some(json!({"name":"Two screens","version":1}))).await;
    input.write_all(b"ok\n").await.unwrap();
    step("restart").await;
    drop((a, b));
    s.restart().await;
    input.write_all(b"ok\n").await.unwrap();
    step("reconnect").await;
    let _a = Tab::open(&s, 1, true).await;
    let _b = Tab::open(&s, 2, true).await;
    input.write_all(b"ok\n").await.unwrap();
    step("restrict").await;
    restrict(&s, &profile).await;
    input.write_all(b"ok\n").await.unwrap();
    step("delete").await;
    s.limits.set(Uuid::parse_str(&profile).unwrap(), limits::Limits::default()).await.unwrap();
    s.web(Method::DELETE, &format!("{path}?version=2"), None).await;
    input.write_all(b"ok\n").await.unwrap();
    assert!(tokio::time::timeout(Duration::from_secs(45), child.wait()).await.unwrap().unwrap().success());
}

#[tokio::test]
async fn a_hidden_tv_never_appears_on_the_sessions_feed_or_allows_a_partial_play() {
    let s = server().await;
    let (token, _, _) = s.sign_in("sam").await;
    let (_a, _b, _, id) = s.save_pair(&token).await;
    let me = s.web(Method::GET, "/api/v1/me", None).await;
    let account = Uuid::parse_str(me["account"]["id"].as_str().unwrap()).unwrap();
    // Simulate a previously paired TV with casting now disabled.
    let mut group = playback::groups::list(&s.db, account).await.unwrap().pop().unwrap();
    let tv = Uuid::from_u128(91);
    group.members.push(playback::groups::Member { id: tv, name: "Hidden TV".into(), apple_tv: true });
    let mut tx = s.db.write().await.unwrap();
    playback::groups::save(&mut tx, account, &mut group).await.unwrap();
    tx.commit().await.unwrap();
    let mut socket =
        tokio_tungstenite::connect_async(format!("ws://{}/socket?ApiKey={token}", s.address)).await.unwrap().0;
    say(&mut socket, json!({"MessageType":"SessionsStart","Data":"0,1500"})).await;
    let feed = until(&mut socket, |m| m["MessageType"] == "Sessions").await;
    let player = feed["Data"].as_array().unwrap().iter().find(|p| p["Id"] == id).unwrap();
    assert_eq!(player["SupportsRemoteControl"], false);
    assert!(!feed.to_string().contains("Hidden TV"));
    assert!(!feed.to_string().contains(&tv.simple().to_string()));
    s.command(&token, &id, &format!("Playing?ItemIds={}", s.work), 503).await;
    assert_eq!(s.web(Method::GET, RUNNING, None).await, json!([]));
}

#[tokio::test]
async fn a_limited_profile_cannot_start_a_hidden_work() {
    let s = server().await;
    let (token, profile, _) = s.sign_in("sam").await;
    let (_a, _b, _, id) = s.save_pair(&token).await;
    restrict(&s, &profile).await;
    s.command(&token, &id, &format!("Playing?ItemIds={}", s.work), 404).await;
    assert_eq!(s.web(Method::GET, RUNNING, None).await, json!([]));
}
