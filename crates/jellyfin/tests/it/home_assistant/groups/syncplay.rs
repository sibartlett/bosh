//! Real socket and HTTP routes, two browser players on a saved group,
//! a Jellyfin player and a separate client of the internal player API.
use super::*;
use context::Clock;
use targets::joining::Connection;
use targets::{Command, SyncMode, SyncReading, SyncState};

struct Room {
    s: Server,
    token: String,
    remote: String,
    media: Vec<Value>,
    a: Tab,
    b: Tab,
    offer: Value,
    socket: Socket,
}

async fn socket(s: &Server, token: &str) -> Socket {
    let url = format!("ws://{}/socket?ApiKey={token}", s.address);
    let mut ws = tokio_tungstenite::connect_async(url).await.unwrap().0;
    update(&mut ws, "NotInGroup").await;
    ws
}

async fn update(ws: &mut Socket, kind: &str) -> Value {
    until(ws, |m| m["MessageType"] == "SyncPlayGroupUpdate" && m["Data"]["Type"] == kind).await["Data"]["Data"].clone()
}

async fn command(ws: &mut Socket, kind: &str) -> Value {
    let msg = until(ws, |m| m["MessageType"] == "SyncPlayCommand").await;
    assert_eq!(msg["Data"]["Command"], kind, "{msg}");
    msg["Data"].clone()
}

async fn post(s: &Server, token: &str, action: &str, data: Value, status: u16) {
    let uri = format!("/SyncPlay/{action}");
    let res = s.call(Some(token), Method::POST, &uri, Some(data)).await;
    assert_eq!(res.status(), status, "{uri}");
}

impl Room {
    async fn new() -> Self {
        Self::with_server(server().await).await
    }

    async fn with_server(s: Server) -> Self {
        let (token, _, _) = s.sign_in("sam").await;
        assert_eq!(s.get(&token, "/Users/Me").await["Policy"]["SyncPlayAccess"], "JoinGroups");
        let socket = socket(&s, &token).await;
        let (mut a, mut b, _, remote) = s.save_pair(&token).await;
        assert_eq!(s.get(&token, "/SyncPlay/List").await, json!([]));
        s.command(&token, &remote, &format!("Playing?ItemIds={}&StartPositionTicks=650000000", s.work), 204).await;
        let mut media = vec![];
        for tab in [&mut a, &mut b] {
            let plan = tab.plan("prepare").await;
            media.push(tab.load(&s, &plan).await);
        }
        let plans = [a.plan("play").await, b.plan("play").await];
        s.clock.advance(Duration::from_millis(500));
        for ((tab, id), plan) in [&mut a, &mut b].into_iter().zip(media.iter().cloned()).zip(plans) {
            tab.report(&plan, "playing", id).await;
            tab.barrier().await;
        }
        let list = s.get(&token, "/SyncPlay/List").await;
        assert_eq!(list[0]["GroupName"], "Both rooms", "{list}");
        assert_ne!(list[0]["GroupId"], remote);
        assert_eq!(list[0]["Participants"], json!(["sam"]));
        let offer = list[0]["GroupId"].clone();
        Self { s, token, remote, a, b, offer, socket, media }
    }

    async fn post(&self, action: &str, data: Value, status: u16) {
        post(&self.s, &self.token, action, data, status).await;
    }

    async fn join(&mut self) -> Value {
        self.post("Join", json!({"GroupId":self.offer}), 204).await;
        let joined = update(&mut self.socket, "GroupJoined").await;
        assert_eq!(joined["GroupId"], self.offer);
        let queue = update(&mut self.socket, "PlayQueue").await;
        assert_eq!(queue["Playlist"].as_array().unwrap().len(), 1);
        assert_eq!(queue["Reason"], "NewPlaylist");
        assert_eq!(queue["IsPlaying"], false);
        assert_eq!(queue["Playlist"][0]["ItemId"], self.s.work.simple().to_string());
        assert!(!queue.to_string().contains("ticket"));
        queue
    }

    async fn load(&self) -> Value {
        let path = format!("/Items/{}/PlaybackInfo?StartTimeTicks=999999999999", self.s.work);
        let response = self.s.call(Some(&self.token), Method::POST, &path, Some(json!({}))).await;
        assert_eq!(response.status(), 200);
        let info = json(response).await;
        let play = info["PlaySessionId"].as_str().unwrap();
        assert_eq!(self.stream(play).await, 200);
        json!(play)
    }

    async fn stream(&self, play: &str) -> StatusCode {
        let path = format!("/Videos/{}/stream.mp4?PlaySessionId={play}", self.s.work);
        self.s.call(Some(&self.token), Method::GET, &path, None).await.status()
    }

    async fn report(&self, play: &Value, suffix: &str, position: i64) {
        let data =
            json!({"ItemId":self.s.work,"PlaySessionId":play,"PositionTicks":position*TICKS_PER_MS,"IsPaused":false});
        let path = format!("/Sessions/Playing{suffix}");
        assert_eq!(self.s.call(Some(&self.token), Method::POST, &path, Some(data)).await.status(), 204);
    }

    fn sample(&self, queue: &Value, position: i64, playing: bool) -> Value {
        let when = context::time::rfc3339_ticks(context::unix_ms(self.s.clock.now()));
        json!({"PlaylistItemId":queue["Playlist"][0]["PlaylistItemId"],"When":when,
            "PositionTicks":position*TICKS_PER_MS,"IsPlaying":playing})
    }

    async fn start(&mut self) -> (Value, Value) {
        let queue = self.join().await;
        let play = self.load().await;
        self.report(&play, "", 66_000).await;
        self.post("Pause", json!({}), 409).await;
        self.post("Ready", self.sample(&queue, 66_000, true), 409).await;
        self.s.clock.advance(Duration::from_millis(300));
        self.post("Ready", self.sample(&queue, 66_300, false), 204).await;
        let release = command(&mut self.socket, "Unpause").await;
        assert_eq!(release["PositionTicks"], 663_000_000);
        self.s.clock.advance(Duration::from_millis(1000));
        assert_eq!(release["When"], self.sample(&queue, 0, false)["When"]);
        self.post("Ready", self.sample(&queue, 66_300, true), 204).await;
        (queue, play)
    }
}

#[tokio::test]
async fn home_assistant_and_two_independent_joiners_share_the_clock() {
    let mut r = Room::new().await;
    let (queue, play) = r.start().await;
    let s = &r.s;
    let (sign_in, account, profile): (Uuid, Uuid, Uuid) =
        sqlx::query_as("SELECT id,account_id,profile_id FROM sessions LIMIT 1").fetch_one(s.db.read()).await.unwrap();
    let (changed, _rx) = tokio::sync::watch::channel(());
    let c = Connection {
        who: targets::Who { account, profile },
        sign_in,
        device: Uuid::from_u128(555),
        extra_prepare_ms: 0,
        resume_ms: 0,
        changed,
    };
    let api = s.api.joining();
    let offer = api.list(&c).await.unwrap().remove(0);
    assert_eq!(offer.id.simple().to_string(), r.offer);
    let member = api.join(&c, offer.id).await.unwrap();
    let p = api.current(&c, member).await.unwrap();
    let body = json!({"work":s.work,"device":c.device,"sync_ticket":p.plan.ticket,
        "profile":{"containers":["mp4"],"video":[{"codec":"h264"}],"audio_decode":["aac"],"seamless_switch":false}});
    let media = s.web(Method::POST, "/api/v1/play", Some(body)).await;
    let media = media["session"].as_str().unwrap().parse().unwrap();
    let reading = |plan: &targets::SyncPlan, state, elapsed| SyncReading {
        ticket: plan.ticket.unwrap(),
        revision: plan.revision,
        session: plan.session,
        playback: Some(media),
        state,
        at_ms: plan.at_ms + elapsed,
        position_ms: plan.position_ms + elapsed,
        delay_ms: None,
        rate_per_mille: Some(1000),
    };
    for state in [SyncState::Ready, SyncState::Playing] {
        let plan = api.current(&c, member).await.unwrap().plan;
        if state == SyncState::Playing {
            s.clock.advance(Duration::from_millis(500));
        }
        api.report(&c, member, reading(&plan, state, 0)).await.unwrap();
    }
    let plan = api.current(&c, member).await.unwrap().plan;
    for elapsed in [1000, 2000, 3000, 4000] {
        s.clock.advance(Duration::from_secs(1));
        api.report(&c, member, reading(&plan, SyncState::Playing, elapsed)).await.unwrap();
    }
    assert_eq!(api.current(&c, member).await.unwrap().plan.status, targets::SyncStatus::InSync);
    let rows = s.web(Method::GET, RUNNING, None).await;
    assert!(rows[0]["members"].as_array().unwrap().iter().any(|m| m["status"] == "waiting"));
    r.post("Pause", json!({}), 204).await;
    assert_eq!(api.current(&c, member).await.unwrap().plan.mode, SyncMode::Pause);
    command(&mut r.socket, "Seek").await;
    api.control(&c, member, p.entry, Command::Seek { position_ms: 44_000 }).await.unwrap();
    assert_eq!(command(&mut r.socket, "Seek").await["PositionTicks"], 440_000_000);
    r.post("Ready", r.sample(&queue, 44_000, false), 204).await;
    api.leave(&c, member);
    s.command(&r.token, &r.remote, "Playing/Unpause", 204).await;
    for (tab, id) in [&mut r.a, &mut r.b].into_iter().zip(r.media.iter().cloned()) {
        let prepare = tab.plan("prepare").await;
        tab.report(&prepare, "ready", id).await;
    }
    command(&mut r.socket, "Unpause").await;
    r.post("Leave", json!({}), 204).await;
    update(&mut r.socket, "GroupLeft").await;
    r.report(&play, "/Stopped", 50_000).await;
    assert_eq!(r.stream(play.as_str().unwrap()).await, 404);
    let list = s.web(Method::GET, RUNNING, None).await;
    assert_eq!(list[0]["members"].as_array().unwrap().len(), 2);
    assert_eq!(list[0]["position_ms"], 44000);
}

#[tokio::test]
async fn matching_device_names_never_bridge_accounts_tabs_or_sessions() {
    let mut r = Room::new().await;
    let (_, play) = r.start().await;
    let (other, _, _) = r.s.sign_in("alex").await;
    let mut theirs = socket(&r.s, &other).await;
    assert_eq!(r.s.get(&other, "/SyncPlay/List").await, json!([]));
    let path = format!("/SyncPlay/{}", r.offer.as_str().unwrap());
    assert_eq!(r.s.call(Some(&other), Method::GET, &path, None).await.status(), 404);
    post(&r.s, &other, "Join", json!({"GroupId":r.offer}), 404).await;
    assert_eq!(update(&mut theirs, "GroupDoesNotExist").await, Value::Null);
    post(&r.s, &other, "Ping", json!({"Ping":10}), 404).await;
    update(&mut theirs, "NotInGroup").await;
    let other_stream = format!("/Videos/{}/stream?PlaySessionId={}", r.s.work, play.as_str().unwrap());
    assert_eq!(r.s.call(Some(&other), Method::GET, &other_stream, None).await.status(), 404);
    let (same, _, _) = r.s.sign_in("sam").await;
    let mut separate = socket(&r.s, &same).await;
    assert_ne!(same, r.token);
    post(&r.s, &same, "Join", json!({"GroupId":r.offer}), 204).await;
    update(&mut separate, "PlayQueue").await;
    assert_eq!(r.s.call(Some(&same), Method::GET, &other_stream, None).await.status(), 404);
    post(&r.s, &same, "Leave", json!({}), 204).await;
    update(&mut separate, "GroupLeft").await;
    assert_eq!(r.stream(play.as_str().unwrap()).await, 200);
    let mut second = socket(&r.s, &r.token).await;
    update(&mut r.socket, "GroupLeft").await;
    assert_eq!(r.stream(play.as_str().unwrap()).await, 404);
    let old = play.as_str().unwrap().to_uppercase();
    assert_eq!(r.stream(&old).await, 404);
    let path = format!("/Items/{}/PlaybackInfo?PlaySessionId={old}", r.s.work);
    assert_eq!(r.s.call(Some(&r.token), Method::GET, &path, None).await.status(), 404);
    r.post("Join", json!({"GroupId":r.offer}), 409).await;
    for ws in [&mut r.socket, &mut second] {
        assert_eq!(update(ws, "JoinGroupDenied").await, Value::Null);
    }
    drop(second);
    r.post("New", json!({}), 405).await;
    r.post("SetNewQueue", json!({}), 405).await;
    assert_eq!(r.s.web(Method::GET, RUNNING, None).await[0]["members"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn losing_access_and_disconnecting_close_only_the_reserved_stream() {
    for revoke in [false, true] {
        let mut r = Room::new().await;
        r.join().await;
        r.post("Join", json!({"GroupId":r.offer}), 204).await;
        let play = r.load().await;
        if revoke {
            let user = r.s.get(&r.token, "/Users/Me").await;
            restrict(&r.s, user["Id"].as_str().unwrap()).await;
            r.post("Ping", json!({"Ping":12}), 404).await;
            update(&mut r.socket, "GroupLeft").await;
        } else {
            r.socket.close(None).await.unwrap();
            while r.socket.next().await.is_some() {}
            r.socket = socket(&r.s, &r.token).await;
            r.post("Leave", json!({}), 204).await;
            update(&mut r.socket, "NotInGroup").await;
        }
        assert_eq!(r.stream(play.as_str().unwrap()).await, 404);
    }
}

#[tokio::test]
async fn an_expired_join_clears_the_pending_playlist_before_leaving() {
    let mut r = Room::new().await;
    let queued = r.join().await;
    r.s.clock.advance(Duration::from_secs(11));
    let _ = r.s.web(Method::GET, RUNNING, None).await;
    let next = until(&mut r.socket, |m| matches!(m["Data"]["Type"].as_str(), Some("PlayQueue" | "GroupLeft"))).await;
    assert_eq!(next["Data"]["Type"], "PlayQueue");
    assert_eq!(next["Data"]["GroupId"], r.offer);
    let cleared = &next["Data"]["Data"];
    assert_eq!(cleared["Reason"], "Queue");
    assert_eq!(cleared["Playlist"], json!([]));
    assert_eq!(cleared["PlayingItemIndex"], -1);
    assert!(cleared["LastUpdate"].as_str().unwrap() > queued["LastUpdate"].as_str().unwrap());
    update(&mut r.socket, "GroupLeft").await;
}

#[tokio::test]
async fn an_immediate_rejoin_supersedes_the_empty_queue_even_in_the_same_millisecond() {
    let mut r = Room::new().await;
    r.join().await;
    r.post("Leave", json!({}), 204).await;
    let cleared = update(&mut r.socket, "PlayQueue").await;
    update(&mut r.socket, "GroupLeft").await;
    let again = r.join().await;
    assert!(again["LastUpdate"].as_str().unwrap() > cleared["LastUpdate"].as_str().unwrap());
}

#[tokio::test]
async fn bad_first_clock_is_retried_once_and_a_missing_confirmation_expires() {
    let mut r = Room::new().await;
    let queue = r.join().await;
    let play = r.load().await;
    let mut sample = r.sample(&queue, 66_000, false);
    sample["When"] = json!("2000-01-01T00:00:00Z");
    r.post("Ready", sample.clone(), 204).await;
    let seek = command(&mut r.socket, "Seek").await;
    r.post("Ready", sample, 409).await;
    r.post("Ready", r.sample(&queue, seek["PositionTicks"].as_i64().unwrap() / TICKS_PER_MS, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    r.s.clock.advance(Duration::from_millis(13_900));
    r.report(&play, "", 78_000).await;
    r.post("Pause", json!({}), 409).await;
    r.s.clock.advance(Duration::from_millis(301));
    let _ = r.s.web(Method::GET, RUNNING, None).await;
    update(&mut r.socket, "GroupLeft").await;
    assert_eq!(r.stream(play.as_str().unwrap()).await, 404);
}

#[tokio::test]
async fn local_stop_preserves_the_queue_across_a_repeat_and_resume_loads_once() {
    for stopped in [false, true] {
        let mut r = Room::new().await;
        let (queue, play) = r.start().await;
        if stopped {
            r.report(&play, "/Stopped", 66_300).await;
        } else {
            r.post("SetIgnoreWait", json!({"IgnoreWait":true}), 204).await;
        }
        let suspended = update(&mut r.socket, "PlayQueue").await;
        assert_eq!(suspended["Reason"], "Queue");
        r.post("SetIgnoreWait", json!({"IgnoreWait":true}), 204).await;
        assert_ne!(r.stream(play.as_str().unwrap()).await, 200);
        r.post("Pause", json!({}), 409).await;
        r.s.command(&r.token, &r.remote, &format!("Playing?itemIds={}&playCommand=PlayNext", r.s.work), 204).await;
        r.s.command(&r.token, &r.remote, "Playing/NextTrack", 204).await;
        let next = update(&mut r.socket, "PlayQueue").await;
        assert_eq!(next["Reason"], "Queue");
        assert_ne!(next["Playlist"], queue["Playlist"]);
        assert_eq!(next["Playlist"][0]["ItemId"], queue["Playlist"][0]["ItemId"]);
        assert_ne!(next["LastUpdate"], suspended["LastUpdate"]);
        r.s.command(&r.token, &r.remote, "Playing/Pause", 204).await;
        update(&mut r.socket, "PlayQueue").await;
        r.s.clock.advance(Duration::from_secs(55));
        r.s.command(&r.token, &r.remote, "Playing/Seek?seekPositionTicks=59990000000", 204).await;
        update(&mut r.socket, "PlayQueue").await;
        r.s.command(&r.token, &r.remote, "Playing/Seek?seekPositionTicks=120000000", 204).await;
        let place = update(&mut r.socket, "PlayQueue").await;
        assert_eq!(place["StartPositionTicks"], 120_000_000);
        let path = format!("/SyncPlay/{}", r.offer.as_str().unwrap());
        assert_eq!(r.s.get(&r.token, &path).await["State"], "Paused");
        r.post("SetIgnoreWait", json!({"IgnoreWait":false}), 204).await;
        r.post("SetIgnoreWait", json!({"IgnoreWait":false}), 204).await;
        let stale = format!(
            "/Items/{}/PlaybackInfo?PlaylistItemId={}",
            r.s.work,
            queue["Playlist"][0]["PlaylistItemId"].as_str().unwrap()
        );
        assert_eq!(r.s.call(Some(&r.token), Method::POST, &stale, None).await.status(), 409);
        let fresh = r.load().await;
        assert_ne!(fresh, play);
        let msg =
            until(&mut r.socket, |m| m["MessageType"] == "SyncPlayCommand" || m["Data"]["Type"] == "PlayQueue").await;
        assert_eq!(msg["Data"]["Command"], "Seek", "{msg}");
        assert_eq!(msg["Data"]["PositionTicks"], 120_000_000);
        r.report(&play, "/Stopped", 66_000).await;
        r.post("Ready", r.sample(&next, 12_000, false), 204).await;
        r.post("Stop", json!({}), 204).await;
        update(&mut r.socket, "GroupLeft").await;
        assert_eq!(r.s.web(Method::GET, RUNNING, None).await, json!([]));
    }
}

#[tokio::test]
async fn sparse_progress_confirms_but_a_quarter_second_in_transit_never_seeks() {
    let mut r = Room::new().await;
    let queue = r.join().await;
    let play = r.load().await;
    r.post("Ready", r.sample(&queue, 66_000, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    r.post("Ping", json!({"Ping":20}), 204).await;
    r.s.clock.advance(Duration::from_secs(1));
    for position in [75_750, 85_750, 95_750] {
        r.s.clock.advance(Duration::from_secs(10));
        r.report(&play, "/Progress", position).await;
    }
    let time = r.s.get(&r.token, "/GetUtcTime").await;
    assert_eq!(time["ResponseTransmissionTime"], r.sample(&queue, 0, false)["When"]);
    r.post("Pause", json!({}), 204).await;
    assert_eq!(command(&mut r.socket, "Seek").await["PositionTicks"], 960_000_000);
}

#[tokio::test]
async fn late_untimed_progress_can_trigger_a_seek_but_cannot_advance_release() {
    let mut r = Room::new().await;
    let queue = r.join().await;
    let play = r.load().await;
    r.post("Ready", r.sample(&queue, 66_000, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    r.post("Ping", json!({"Ping":20}), 204).await;
    r.s.clock.advance(Duration::from_secs(1));
    for position in [75_000, 85_000] {
        r.s.clock.advance(Duration::from_secs(10));
        r.report(&play, "/Progress", position).await;
    }
    let seek = command(&mut r.socket, "Seek").await;
    assert_eq!(seek["PositionTicks"], 882_000_000);
    r.post("Ready", r.sample(&queue, 88_200, false), 204).await;
    let release = command(&mut r.socket, "Unpause").await;
    r.s.clock.advance(Duration::from_millis(2200));
    assert_eq!(release["When"], r.sample(&queue, 0, false)["When"]);
}

#[tokio::test]
async fn racing_next_advances_once_and_a_retired_offer_cannot_be_reused() {
    let mut r = Room::new().await;
    let (queue, play) = r.start().await;
    for work in [r.s.work, r.s.episode] {
        r.s.command(&r.token, &r.remote, &format!("Playing?itemIds={work}&playCommand=PlayLast"), 204).await;
    }
    let arg = json!({"PlaylistItemId":queue["Playlist"][0]["PlaylistItemId"]});
    let next = || r.s.call(Some(&r.token), Method::POST, "/SyncPlay/NextItem", Some(arg.clone()));
    let (a, b) = tokio::join!(next(), next());
    let mut statuses = [a.status().as_u16(), b.status().as_u16()];
    statuses.sort();
    assert_eq!(statuses, [204, 409]);
    let repeated = update(&mut r.socket, "PlayQueue").await;
    assert_ne!(queue["Playlist"], repeated["Playlist"]);
    assert_eq!(repeated["Reason"], "NewPlaylist");
    r.report(&play, "/Stopped", 6_000_000).await;
    r.post("Leave", json!({}), 204).await;
    update(&mut r.socket, "GroupLeft").await;
    let mut media = vec![];
    for tab in [&mut r.a, &mut r.b] {
        let plan = tab.plan("prepare").await;
        media.push(tab.load(&r.s, &plan).await);
    }
    async fn start(tab: &mut Tab, id: &Value) -> Value {
        loop {
            let message = until(&mut tab.socket, |m| m["type"] == "sync").await;
            let plan = &message["plan"];
            if plan["mode"] == "play" {
                return plan.clone();
            }
            assert_eq!(plan["mode"], "prepare");
            tab.report(plan, "ready", id.clone()).await;
        }
    }
    let (a, b) = tokio::join!(start(&mut r.a, &media[0]), start(&mut r.b, &media[1]));
    let plans = [a, b];
    r.s.clock.advance(Duration::from_millis(500));
    for ((tab, id), plan) in [&mut r.a, &mut r.b].into_iter().zip(media).zip(plans) {
        tab.report(&plan, "playing", id).await;
        tab.barrier().await;
    }
    let fresh = r.s.get(&r.token, "/SyncPlay/List").await;
    assert!(fresh[0]["GroupId"].is_string());
    assert_ne!(fresh[0]["GroupId"], r.offer);
    r.post("Join", json!({"GroupId":r.offer}), 404).await;
    update(&mut r.socket, "GroupDoesNotExist").await;
}

impl Room {
    async fn ready_peers(&mut self) {
        for (tab, id) in [&mut self.a, &mut self.b].into_iter().zip(&self.media) {
            let plan = tab.plan("prepare").await;
            tab.report(&plan, "ready", id.clone()).await;
            tab.barrier().await;
        }
    }
}

#[tokio::test]
async fn chrome_web_gets_a_decoder_lead_after_a_hold_but_not_on_first_load() {
    // Exercise both the minimum 500 ms notice and a start with room to spare.
    for (device, prepare, load, lead) in
        [("Chrome", 1250, 750, 35), ("Chrome", 1250, 600, 35), ("Chrome Android", 1000, 300, 0)]
    {
        let mut r = Room::new().await;
        // Keep the device id the fixture sends on every subsequent request.
        let auth = HOME_ASSISTANT
            .replace("Home Assistant", "Jellyfin Web")
            .replace("'Home'", device)
            .replace("2026.11.4", "12.4.0");
        let request = Request::post("/Users/AuthenticateByName")
            .header("authorization", auth)
            .header("content-type", "application/json")
            .body(Body::from(json!({"Username":"sam","Pw":PASSWORD}).to_string()))
            .unwrap();
        let response = r.s.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 200);
        r.token = json(response).await["AccessToken"].as_str().unwrap().to_owned();
        r.socket = socket(&r.s, &r.token).await;
        let queue = r.join().await;
        let position = 65_000 + prepare;
        assert_eq!(queue["StartPositionTicks"], position * TICKS_PER_MS);
        r.load().await;
        r.s.clock.advance(Duration::from_millis(load));
        r.post("Ready", r.sample(&queue, position, false), 204).await;
        let first = command(&mut r.socket, "Unpause").await;
        assert_eq!(first["PositionTicks"], position * TICKS_PER_MS);
        r.s.clock.advance(Duration::from_millis(prepare as u64 - load));
        assert_eq!(first["When"], r.sample(&queue, 0, false)["When"]);
        r.post("Ready", r.sample(&queue, position, true), 204).await;
        r.s.clock.advance(Duration::from_millis(100));
        r.post("Buffering", r.sample(&queue, position + 100, false), 204).await;
        command(&mut r.socket, "Seek").await;
        r.ready_peers().await;
        r.post("Ready", r.sample(&queue, position + 100, false), 204).await;
        let release = command(&mut r.socket, "Unpause").await;
        let anchor = r.a.plan("play").await;
        let now = context::ms(r.s.clock.elapsed());
        assert_eq!(anchor["at_ms"], now + 500 + lead);
        r.s.clock.advance(Duration::from_millis(500));
        assert_eq!(release["When"], r.sample(&queue, 0, false)["When"]);
    }
}

#[tokio::test]
async fn a_stall_holds_the_group_but_a_persistent_release_delay_gets_two_local_seeks() {
    let mut r = Room::new().await;
    let (queue, _) = r.start().await;
    r.s.clock.advance(Duration::from_millis(800));
    r.post("Buffering", r.sample(&queue, 61_000, false), 204).await;
    let held = command(&mut r.socket, "Seek").await;
    assert_eq!(held["PositionTicks"], 671_000_000);
    r.ready_peers().await;
    assert_eq!(r.s.web(Method::GET, RUNNING, None).await[0]["mode"], "prepare");
    r.post("Ready", r.sample(&queue, 67_100, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    r.s.clock.advance(Duration::from_millis(1000));
    for (position, lead) in [(67_600, 1_900), (69_800, 1_600)] {
        r.post("Ready", r.sample(&queue, position - 300, true), 204).await;
        let seek = command(&mut r.socket, "Seek").await;
        assert_eq!(seek["PositionTicks"], (position + 2200) * TICKS_PER_MS);
        r.post("Ready", r.sample(&queue, position + 2200, false), 204).await;
        let release = command(&mut r.socket, "Unpause").await;
        r.s.clock.advance(Duration::from_millis(lead));
        assert_eq!(release["When"], r.sample(&queue, 0, false)["When"]);
        r.s.clock.advance(Duration::from_millis(2200 - lead));
    }
    r.post("Ready", r.sample(&queue, 71_700, true), 204).await;
    assert_eq!(r.s.web(Method::GET, RUNNING, None).await[0]["mode"], "play");
    r.post("Pause", json!({}), 204).await;
    assert_eq!(command(&mut r.socket, "Seek").await["PositionTicks"], 720_000_000);
}

#[tokio::test]
async fn replacing_a_release_restarts_confirmation_but_never_extends_the_whole_join() {
    let mut r = Room::new().await;
    let queue = r.join().await;
    let play = r.load().await;
    r.post("Ready", r.sample(&queue, 66_000, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    for place in [12_000, 30_000] {
        r.s.clock.advance(Duration::from_secs(10));
        let stale = r.sample(&queue, place, false);
        r.s.clock.advance(Duration::from_millis(1));
        r.s.command(&r.token, &r.remote, &format!("Playing/Seek?SeekPositionTicks={}", place * TICKS_PER_MS), 204)
            .await;
        command(&mut r.socket, "Seek").await;
        r.post("Ready", r.sample(&queue, place, false), 204).await;
        r.ready_peers().await;
        command(&mut r.socket, "Unpause").await;
        r.post("Ready", stale, 409).await;
        r.post("Pause", json!({}), 409).await;
    }
    r.s.clock.advance(Duration::from_millis(9997));
    r.post("Ping", json!({"Ping":20}), 204).await;
    r.s.clock.advance(Duration::from_millis(1));
    let list = r.s.web(Method::GET, RUNNING, None).await;
    assert_eq!(list[0]["members"].as_array().unwrap().len(), 2);
    update(&mut r.socket, "GroupLeft").await;
    assert_eq!(r.stream(play.as_str().unwrap()).await, 404);
}

async fn make_previews(r: &Room) {
    let catalog =
        catalog::Catalog::new(Context::new(r.s.clock.clone(), Arc::new(SeededRandom::new(1))), r.s.db.clone());
    let (_, file) = catalog.work_files_to_preview(r.s.work, 1).await.unwrap()[0];
    let key = catalog.file_to_preview(file, 1).await.unwrap().unwrap().key();
    let made = catalog::PreviewsMade {
        version: 1,
        width: 320,
        height: 180,
        interval_ms: 10_000,
        columns: 10,
        rows: 10,
        count: 100,
        sheets: 1,
        bytes: 1000,
    };
    catalog.previews_made(&key, &made).await.unwrap();
}

#[tokio::test]
async fn joined_previews_follow_a_local_stop_and_resume_of_the_same_entry() {
    let mut r = Room::new().await;
    make_previews(&r).await;
    let (_, play) = r.start().await;
    r.report(&play, "/Stopped", 66_300).await;
    update(&mut r.socket, "PlayQueue").await;
    r.post("SetIgnoreWait", json!({"IgnoreWait": false}), 204).await;
    let item = r.s.get(&r.token, &format!("/Items/{}", r.s.work)).await;
    let resumed = r.load().await;
    assert_ne!(resumed, play);
    assert!(item["Trickplay"][resumed.as_str().unwrap()]["320"].is_object());
    assert!(item["Trickplay"][play.as_str().unwrap()].is_null());
}

#[tokio::test]
async fn joined_previews_are_keyed_by_the_playing_source_even_before_playback_info() {
    let mut r = Room::new().await;
    make_previews(&r).await;
    r.join().await;
    let path = format!("/Items/{}", r.s.work);
    let before = r.s.get(&r.token, &path).await;
    let first = r.load().await;
    let id = first.as_str().unwrap();
    let catalog_id = before["MediaSources"][0]["Id"].as_str().unwrap();
    assert!(before["Trickplay"][catalog_id]["320"].is_object());
    assert_eq!(before["Trickplay"][id], before["Trickplay"][catalog_id]);
    let after = r.s.get(&r.token, &path).await;
    assert_eq!(after["Trickplay"], before["Trickplay"]);
    let tiles = format!("/Videos/{}/Trickplay/320/tiles.m3u8?MediaSourceId={id}", r.s.work);
    assert_eq!(r.s.call(Some(&r.token), Method::GET, &tiles, None).await.status(), 200);
    let second = r.load().await;
    assert_ne!(second, first);
    // An intervening item read must not displace ids the player cached.
    r.s.get(&r.token, &path).await;
    let third = r.load().await;
    assert_ne!(third, second);
    assert_ne!(third, first);
    for play in [&second, &third] {
        assert_eq!(before["Trickplay"][play.as_str().unwrap()], before["Trickplay"][catalog_id]);
    }
    let retry = r.s.get(&r.token, &path).await;
    assert!(retry["Trickplay"][id].is_null());
    assert!(retry["Trickplay"][second.as_str().unwrap()].is_null());
    assert_eq!(retry["Trickplay"][third.as_str().unwrap()], before["Trickplay"][catalog_id]);
    assert_eq!(r.s.call(Some(&r.token), Method::GET, &tiles, None).await.status(), 404);
    r.post("Leave", json!({}), 204).await;
    assert_eq!(r.s.get(&r.token, &path).await["Trickplay"].as_object().unwrap().len(), 1);
}

#[tokio::test]
async fn web_reports_the_joined_source_without_a_play_session_id() {
    let mut r = Room::new().await;
    let queue = r.join().await;
    let old = r.load().await;
    let path = format!("/Items/{}/PlaybackInfo", r.s.work);
    let guid = |id: &Value| json!(Uuid::parse_str(id.as_str().unwrap()).unwrap().to_string().to_uppercase());
    let retry = json!({"MediaSourceId":guid(&old), "PlaySessionId":old});
    let response = r.s.call(Some(&r.token), Method::POST, &path, Some(retry.clone())).await;
    assert_eq!(response.status(), 200);
    let info = json(response).await;
    let source = &info["MediaSources"][0]["Id"];
    assert_ne!(*source, old);
    assert_eq!(*source, info["PlaySessionId"]);
    assert_eq!(r.s.call(Some(&r.token), Method::POST, &path, Some(retry)).await.status(), 404);
    let stream = |id: &Value| format!("/Videos/{}/stream.mp4?MediaSourceId={}", r.s.work, id.as_str().unwrap());
    assert_eq!(r.s.call(None, Method::GET, &stream(source), None).await.status(), 401);
    let (other, _, _) = r.s.sign_in("sam").await;
    assert_eq!(r.s.call(Some(&other), Method::GET, &stream(source), None).await.status(), 404);
    assert_eq!(r.s.call(Some(&r.token), Method::GET, &stream(&guid(source)), None).await.status(), 200);
    r.post("Ready", r.sample(&queue, 66_000, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    r.s.clock.advance(Duration::from_secs(2));
    let report = |id: &Value, play: &Value| {
        let data = json!({"ItemId":r.s.work, "MediaSourceId":id, "PlaySessionId":play,
            "PlaylistItemId":queue["Playlist"][0]["PlaylistItemId"], "PositionTicks":670_000_000,"IsPaused":false});
        r.s.call(Some(&r.token), Method::POST, "/Sessions/Playing/Progress", Some(data))
    };
    let empty = json!("");
    for (id, play) in [(&old, &empty), (source, &old), (&old, source)] {
        assert_eq!(report(id, play).await.status(), 204);
        r.post("Pause", json!({}), 409).await;
    }
    assert_eq!(report(&guid(source), &empty).await.status(), 204);
    r.post("Pause", json!({}), 204).await;
    assert_eq!(r.s.call(Some(&r.token), Method::GET, &stream(&old), None).await.status(), 404);
    r.post("Leave", json!({}), 204).await;
    assert_eq!(r.s.call(Some(&r.token), Method::GET, &stream(source), None).await.status(), 404);
}

#[tokio::test]
async fn only_the_bound_stream_can_confirm_or_finish_the_current_plan() {
    let mut r = Room::new().await;
    let queue = r.join().await;
    let old = r.load().await;
    let play = r.load().await;
    assert_ne!(old, play);
    r.post("Ready", r.sample(&queue, 66_000, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    r.s.clock.advance(Duration::from_secs(2));
    r.report(&old, "/Progress", 67_000).await;
    r.report(&play, "/Stopped", 6_000_000).await;
    r.post("Stop", json!({}), 409).await;
    r.report(&play, "/Progress", 67_000).await;
    r.post("Seek", json!({"PositionTicks":59_995_000_000_i64}), 204).await;
    command(&mut r.socket, "Seek").await;
    r.post("Ready", r.sample(&queue, 5_999_500, false), 204).await;
    r.ready_peers().await;
    command(&mut r.socket, "Unpause").await;
    r.s.clock.advance(Duration::from_millis(700));
    r.post("Ready", r.sample(&queue, 5_999_700, true), 204).await;
    r.s.clock.advance(Duration::from_millis(300));
    r.report(&play, "/Stopped", 5_999_999).await;
    update(&mut r.socket, "GroupLeft").await;
    assert_eq!(r.s.web(Method::GET, RUNNING, None).await, json!([]));
}

#[tokio::test]
async fn comparison_requests_without_a_socket_never_claim_success() {
    let s = server().await;
    let (token, _, _) = s.sign_in("sam").await;
    let missing = Uuid::max();
    for action in [
        "Join",
        "Ping",
        "Ready",
        "Buffering",
        "SetIgnoreWait",
        "Pause",
        "Unpause",
        "Seek",
        "NextItem",
        "PreviousItem",
        "Leave",
        "Stop",
    ] {
        post(&s,&token,action,json!({"GroupId":missing,"PlaylistItemId":missing,"PositionTicks":0,"IsPlaying":false,"When":"2026-01-01T00:00:00Z","Ping":20,"IgnoreWait":true}),409).await;
    }
    assert_eq!(s.get(&token, "/SyncPlay/List").await, json!([]));
    assert_eq!(s.call(Some(&token), Method::GET, &format!("/SyncPlay/{missing}"), None).await.status(), 404);
    assert_eq!(s.call(None, Method::GET, "/GetUtcTime", None).await.status(), 401);
}

#[tokio::test]
async fn a_second_profile_of_the_same_account_cannot_join() {
    let r = Room::new().await;
    let me = r.s.get(&r.token, "/Users/Me").await;
    let junior = junior_token(&r.s, me["Id"].as_str().unwrap()).await;
    let mut other = socket(&r.s, &junior).await;
    assert_eq!(r.s.get(&junior, "/SyncPlay/List").await, json!([]));
    post(&r.s, &junior, "Join", json!({"GroupId":r.offer}), 404).await;
    update(&mut other, "GroupDoesNotExist").await;
}

#[tokio::test]
async fn a_local_retry_cannot_move_the_first_confirmation_deadline() {
    let mut r = Room::new().await;
    let queue = r.join().await;
    let play = r.load().await;
    r.post("Ready", r.sample(&queue, 66_000, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    r.s.clock.advance(Duration::from_secs(2));
    r.post("Buffering", r.sample(&queue, 66_000, false), 204).await;
    let seek = command(&mut r.socket, "Seek").await;
    r.post("Ready", r.sample(&queue, seek["PositionTicks"].as_i64().unwrap() / TICKS_PER_MS, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    r.s.clock.advance(Duration::from_secs(11));
    assert_eq!(r.s.web(Method::GET, RUNNING, None).await[0]["members"].as_array().unwrap().len(), 2);
    update(&mut r.socket, "GroupLeft").await;
    assert_eq!(r.stream(play.as_str().unwrap()).await, 404);
}

#[tokio::test]
async fn slow_and_missing_corrective_seeks_leave_the_group_running() {
    for missing in [true, false] {
        let mut r = Room::new().await;
        let (queue, _) = r.start().await;
        r.s.clock.advance(Duration::from_millis(600));
        r.post("Ready", r.sample(&queue, 66_500, true), 204).await;
        let seek = command(&mut r.socket, "Seek").await;
        if missing {
            r.s.clock.advance(Duration::from_secs(10));
            r.post("Ping", json!({"Ping":5}), 204).await;
        } else {
            r.s.clock.advance(Duration::from_secs(1));
            r.post("Buffering", r.sample(&queue, 66_500, false), 204).await;
            r.s.clock.advance(Duration::from_secs(1));
            r.post("Ready", r.sample(&queue, seek["PositionTicks"].as_i64().unwrap() / TICKS_PER_MS, false), 204).await;
            let again = command(&mut r.socket, "Seek").await;
            assert_eq!(again["PositionTicks"], 720_000_000);
            r.s.clock.advance(Duration::from_secs(3));
            r.post("Ready", r.sample(&queue, 72_000, false), 204).await;
        }
        command(&mut r.socket, "Unpause").await;
        assert_eq!(r.s.web(Method::GET, RUNNING, None).await[0]["mode"], "play");
    }
}

async fn encoding() -> (Room, Value, Value, String, crate::transcoder::Fake) {
    let fake = crate::transcoder::Fake::default();
    let address = fake.clone().serve().await;
    let url = url::Url::parse(&format!("http://{address}/")).unwrap();
    let transcoders =
        playback::Transcoders::fixed(playback::Transcoder::connect(url, crate::transcoder::TOKEN).await.unwrap());
    let mut r = Room::with_server(fixture(None, transcoders).await).await;
    let queue = r.join().await;
    let (info, cancel) = conversion(&r).await;
    let master = info["MediaSources"][0]["TranscodingUrl"].as_str().unwrap();
    assert_eq!(r.s.call(None, Method::GET, master, None).await.status(), 200);
    (r, queue, info, cancel, fake)
}

async fn conversion(r: &Room) -> (Value, String) {
    let path = format!("/Items/{}/PlaybackInfo", r.s.work);
    let ask = json!({"DeviceProfile":crate::cast_receiver::profile(),"AllowVideoStreamCopy":false});
    let info = json(r.s.call(Some(&r.token), Method::POST, &path, Some(ask)).await).await;
    assert!(info["ErrorCode"].is_null(), "{:?}", info["ErrorCode"]);
    let id = info["PlaySessionId"].as_str().unwrap();
    let device = HOME_ASSISTANT.split("DeviceId=\"").nth(1).unwrap().split('"').next().unwrap();
    let cancel = format!("/Videos/ActiveEncodings?DeviceId={device}&PlaySessionId={id}");
    (info, cancel)
}

#[tokio::test]
async fn joined_encoding_cancellation_preserves_the_slot_for_a_retry() {
    let (mut r, queue, info, cancel, fake) = encoding().await;
    make_previews(&r).await;
    let cached = r.s.get(&r.token, &format!("/Items/{}", r.s.work)).await;
    let master = info["MediaSources"][0]["TranscodingUrl"].as_str().unwrap();
    assert_eq!(r.s.call(Some(&r.token), Method::DELETE, &cancel, None).await.status(), 204);
    assert!(fake.running.lock().unwrap().is_empty());
    assert_eq!(r.s.call(None, Method::GET, master, None).await.status(), 404);
    let path = format!("/Items/{}/PlaybackInfo", r.s.work);
    let item = r.s.get(&r.token, &format!("/Items/{}", r.s.work)).await;
    let retry = json!({"MediaSourceId":info["MediaSources"][0]["Id"]});
    let response = r.s.call(Some(&r.token), Method::POST, &path, Some(retry.clone())).await;
    assert_eq!(response.status(), 200);
    let play = json(response).await["PlaySessionId"].clone();
    assert_ne!(play, info["PlaySessionId"]);
    assert!(item["Trickplay"][play.as_str().unwrap()]["320"].is_object());
    assert!(cached["Trickplay"][play.as_str().unwrap()]["320"].is_object());
    assert_eq!(r.s.call(Some(&r.token), Method::POST, &path, Some(retry)).await.status(), 404);
    assert_eq!(r.s.call(Some(&r.token), Method::DELETE, &cancel, None).await.status(), 204);
    r.report(&info["PlaySessionId"], "/Stopped", 66_000).await;
    assert_eq!(r.stream(play.as_str().unwrap()).await, 200);
    r.post("Ready", r.sample(&queue, 66_000, false), 204).await;
    command(&mut r.socket, "Unpause").await;
}

#[tokio::test]
async fn direct_ranges_without_playback_info_can_share_one_reservation() {
    let mut r = Room::new().await;
    let queue = r.join().await;
    let path = format!("/Videos/{}/stream.mp4", r.s.work);
    let get = || r.s.call(Some(&r.token), Method::GET, &path, None);
    let (one, two) = tokio::join!(get(), get());
    assert_eq!(one.status(), 200);
    assert_eq!(two.status(), 200);
    r.post("Ready", r.sample(&queue, 66_000, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    r.s.clock.advance(Duration::from_secs(1));
    r.post("Ready", r.sample(&queue, 66_000, true), 204).await;
    r.post("Leave", json!({}), 204).await;
    assert_eq!(r.s.web(Method::GET, RUNNING, None).await[0]["members"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn an_expired_token_cannot_keep_or_control_a_reservation() {
    let mut r = Room::new().await;
    let (_, play) = r.start().await;
    let mut tx = r.s.db.write().await.unwrap();
    sqlx::query("UPDATE jellyfin_tokens SET last_used=0").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    r.post("Pause", json!({}), 401).await;
    assert_eq!(r.stream(play.as_str().unwrap()).await, 401);
    assert_eq!(r.s.web(Method::GET, RUNNING, None).await[0]["mode"], "play");
}

#[tokio::test]
async fn the_last_player_reports_the_end_of_a_shorter_copy_only_once() {
    let mut r = Room::new().await;
    // The group keeps the original duration. The joining copy ends two seconds earlier.
    let mut tx = r.s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET duration = 5998000 WHERE work_id = ?1")
        .bind(r.s.work)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (queue, play) = r.start().await;
    leave_alone(&r).await;
    r.post("Seek", json!({"PositionTicks":59_975_000_000_i64}), 204).await;
    command(&mut r.socket, "Seek").await;
    r.post("Ready", r.sample(&queue, 5_997_500, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    r.s.clock.advance(Duration::from_millis(1000));
    r.post("Ready", r.sample(&queue, 5_998_000, true), 204).await;
    r.report(&play, "/Stopped", 5_997_950).await;
    r.report(&play, "/Progress", 5_997_800).await;
    assert_eq!(r.s.web(Method::GET, RUNNING, None).await[0]["mode"], "play");
    r.s.clock.advance(Duration::from_secs(2));
    update(&mut r.socket, "GroupLeft").await;
    assert_eq!(r.s.web(Method::GET, RUNNING, None).await, json!([]));
}

async fn leave_alone(r: &Room) {
    let list = r.s.web(Method::GET, RUNNING, None).await;
    let path = format!("{RUNNING}/{}", list[0]["id"].as_str().unwrap());
    for target in [&r.a.id, &r.b.id] {
        r.s.web(Method::POST, &path, Some(json!({"action":"leave","target":target}))).await;
    }
}

#[tokio::test]
async fn a_canceled_stream_can_report_stop_or_expire_even_with_ping() {
    for solo in [false, true] {
        for stopped in [false, true] {
            let (mut r, queue, info, cancel, _) = encoding().await;
            r.post("Ready", r.sample(&queue, 66_000, false), 204).await;
            command(&mut r.socket, "Unpause").await;
            r.s.clock.advance(Duration::from_secs(1));
            r.post("Ready", r.sample(&queue, 66_000, true), 204).await;
            if solo {
                leave_alone(&r).await;
            }
            assert_eq!(r.s.call(Some(&r.token), Method::DELETE, &cancel, None).await.status(), 204);
            if stopped {
                r.report(&info["PlaySessionId"], "/Stopped", 66_000).await;
                if !solo {
                    let kept = update(&mut r.socket, "PlayQueue").await;
                    assert_eq!(kept["Reason"], "Queue");
                    r.post("Pause", json!({}), 409).await;
                }
            } else {
                r.s.clock.advance(Duration::from_secs(9));
                r.post("Ping", json!({"Ping":2}), 204).await;
                r.s.clock.advance(Duration::from_secs(1));
            }
            let list = r.s.web(Method::GET, RUNNING, None).await;
            if solo {
                assert_eq!(list, json!([]));
            } else {
                assert_eq!(list[0]["members"].as_array().unwrap().len(), if stopped { 3 } else { 2 });
                assert_eq!(list[0]["mode"], "play");
            }
            if solo || !stopped {
                update(&mut r.socket, "GroupLeft").await;
            }
        }
    }
}

#[tokio::test]
async fn a_keyframe_ahead_of_the_clock_keeps_its_lead_after_both_corrections() {
    let mut r = Room::new().await;
    let (queue, _) = r.start().await;
    r.s.clock.advance(Duration::from_millis(600));
    r.post("Ready", r.sample(&queue, 67_300, true), 204).await;
    for landing in [68_100, 68_300] {
        command(&mut r.socket, "Seek").await;
        r.s.clock.advance(Duration::from_millis(200));
        r.post("Ready", r.sample(&queue, landing, false), 204).await;
    }
    let release = command(&mut r.socket, "Unpause").await;
    assert_eq!(release["PositionTicks"], 683_000_000);
    r.s.clock.advance(Duration::from_secs(1));
    assert_eq!(release["When"], r.sample(&queue, 0, false)["When"]);
}

#[tokio::test]
async fn a_canceled_conversion_can_still_report_the_end_ahead_of_the_clock() {
    let (mut r, queue, info, cancel, _) = encoding().await;
    r.post("Ready", r.sample(&queue, 66_000, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    r.s.clock.advance(Duration::from_secs(1));
    r.post("Ready", r.sample(&queue, 66_000, true), 204).await;
    leave_alone(&r).await;
    r.post("Seek", json!({"PositionTicks":59_970_000_000_i64}), 204).await;
    command(&mut r.socket, "Seek").await;
    r.post("Ready", r.sample(&queue, 5_997_000, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    r.s.clock.advance(Duration::from_millis(700));
    r.post("Ready", r.sample(&queue, 5_997_200, true), 204).await;
    assert_eq!(r.s.call(Some(&r.token), Method::DELETE, &cancel, None).await.status(), 204);
    r.report(&info["PlaySessionId"], "/Stopped", 6_000_000).await;
    assert_eq!(r.s.web(Method::GET, RUNNING, None).await[0]["mode"], "play");
    r.s.clock.advance(Duration::from_secs(3));
    update(&mut r.socket, "GroupLeft").await;
    assert_eq!(r.s.web(Method::GET, RUNNING, None).await, json!([]));
}

#[tokio::test]
async fn two_failed_seeks_cannot_schedule_an_unpause_minutes_away() {
    let mut r = Room::new().await;
    let (queue, _) = r.start().await;
    r.s.clock.advance(Duration::from_millis(600));
    r.post("Ready", r.sample(&queue, 67_300, true), 204).await;
    for _ in 0..2 {
        command(&mut r.socket, "Seek").await;
        r.s.clock.advance(Duration::from_millis(200));
        r.post("Ready", r.sample(&queue, 3_600_000, false), 204).await;
    }
    let release = command(&mut r.socket, "Unpause").await;
    assert_eq!(release["When"], r.sample(&queue, 0, false)["When"]);
}

#[tokio::test]
async fn a_replacement_can_prepare_after_the_old_corrective_seek_timed_out() {
    let (mut r, queue, _, cancel, _) = encoding().await;
    r.post("Ready", r.sample(&queue, 66_000, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    r.s.clock.advance(Duration::from_secs(1));
    r.post("Ready", r.sample(&queue, 66_000, true), 204).await;
    r.s.clock.advance(Duration::from_millis(600));
    r.post("Ready", r.sample(&queue, 67_000, true), 204).await;
    let seek = command(&mut r.socket, "Seek").await;
    r.s.clock.advance(Duration::from_secs(1));
    assert_eq!(r.s.call(Some(&r.token), Method::DELETE, &cancel, None).await.status(), 204);
    r.s.clock.advance(Duration::from_millis(9500));
    r.load().await;
    r.post("Ready", r.sample(&queue, seek["PositionTicks"].as_i64().unwrap() / TICKS_PER_MS, false), 204).await;
    let again = command(&mut r.socket, "Seek").await;
    r.s.clock.advance(Duration::from_millis(200));
    r.post("Ready", r.sample(&queue, again["PositionTicks"].as_i64().unwrap() / TICKS_PER_MS, false), 204).await;
    command(&mut r.socket, "Unpause").await;
}

#[tokio::test]
async fn an_immediately_canceled_replacement_cannot_inherit_a_verified_end() {
    let (mut r, queue, info, cancel, _) = encoding().await;
    r.post("Ready", r.sample(&queue, 66_000, false), 204).await;
    command(&mut r.socket, "Unpause").await;
    r.s.clock.advance(Duration::from_secs(1));
    r.post("Ready", r.sample(&queue, 66_000, true), 204).await;
    assert_eq!(r.s.call(Some(&r.token), Method::DELETE, &cancel, None).await.status(), 204);
    r.report(&info["PlaySessionId"], "/Stopped", 6_000_000).await;
    let (retry, cancel) = conversion(&r).await;
    assert_eq!(r.s.call(Some(&r.token), Method::DELETE, &cancel, None).await.status(), 204);
    r.report(&retry["PlaySessionId"], "/Stopped", 6_000_000).await;
    r.s.clock.advance(Duration::from_secs(10));
    assert_eq!(r.s.web(Method::GET, RUNNING, None).await[0]["members"].as_array().unwrap().len(), 2);
    update(&mut r.socket, "GroupLeft").await;
}
