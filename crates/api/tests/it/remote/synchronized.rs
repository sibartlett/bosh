//! Fake synchronized players against the real socket, catalog, queues,
//! playback routes and stream keys. Only the server clock moves.

use super::*;

mod airplay;

const SESSIONS: &str = "/api/v1/playback/synchronized-sessions";

async fn setup() -> Server {
    server_made(Duration::from_secs(30), Devices::Synchronized).await
}

struct Player {
    socket: Socket,
    who: &'static str,
    device: Uuid,
    id: String,
    plan: Value,
    playback: Value,
}

impl Player {
    async fn open(s: &Server, who: &'static str, device: u128) -> Self {
        let device = Uuid::from_u128(device);
        let mut socket = connect(s, who).await;
        say(
            &mut socket,
            json!({"type":"hello","device":device,"can":["play","pause","seek","stop"],"synchronized":true}),
        )
        .await;
        let id = next_of(&mut socket, "announced").await["id"].as_str().unwrap().to_owned();
        Self { socket, who, device, id, plan: Value::Null, playback: Value::Null }
    }

    async fn expect(&mut self, mode: &str) {
        loop {
            let msg = next_of(&mut self.socket, "sync").await;
            assert!(msg.get("closed").is_none(), "{msg}");
            let plan = &msg["plan"];
            if plan["mode"] == mode {
                self.plan = plan.clone();
                break;
            }
        }
    }

    fn body(&self) -> Value {
        json!({
            "work": self.plan["work"], "device": self.device,
            "profile": crate::queue::browser(), "sync_ticket": self.plan["ticket"]
        })
    }

    async fn load(&mut self, server: &Server) {
        self.expect("prepare").await;
        let (status, played) = call(server, self.who, "POST", "/api/v1/play", Some(self.body())).await;
        assert_eq!(status, 200, "{played}");
        assert!(played["session"].is_string());
        self.playback = played["session"].clone();
    }

    async fn read(&mut self, state: &str, at: i64, position: i64) {
        say(
            &mut self.socket,
            json!({"type":"sync","reading":{
                "ticket":self.plan["ticket"],"session":self.plan["session"],"revision":self.plan["revision"],"playback":self.playback,
                "state":state,"at_ms":at,"position_ms":position,"delay_ms":700,"rate_per_mille":1000
            }}),
        )
        .await;
        // A command on this same socket is a barrier for the reading.
        say(&mut self.socket, json!({"type":"command","target":Uuid::nil(),"id":73,"command":{"type":"stop"}})).await;
        loop {
            let msg = next(&mut self.socket).await;
            assert!(msg.get("closed").is_none(), "{msg}");
            if msg["type"] == "sync" {
                self.plan = msg["plan"].clone();
            }
            if msg["type"] == "error" {
                assert_eq!(msg["id"], 73, "{msg}");
                break;
            }
        }
    }

    async fn until(&mut self, key: &str, value: Value) {
        while self.plan[key] != value {
            let msg = next_of(&mut self.socket, "sync").await;
            assert!(msg.get("closed").is_none(), "{msg}");
            self.plan = msg["plan"].clone();
        }
    }
}

async fn sessions(s: &Server, who: &str) -> Value {
    let (status, list) = call(s, who, "GET", SESSIONS, None).await;
    assert_eq!(status, 200, "{list}");
    list
}

async fn control(s: &Server, who: &str, group: &str, action: Value) -> u16 {
    call(s, who, "POST", &format!("{SESSIONS}/{group}"), Some(action)).await.0
}

async fn pair(s: &Server, who: &'static str) -> (Player, Player, String) {
    let mut a = Player::open(s, who, 11).await;
    let mut b = Player::open(s, who, 12).await;
    let body = json!({"members":[a.id,b.id],"work":s.films[0],"start_ms":90000});
    let (status, group) = call(s, who, "POST", SESSIONS, Some(body)).await;
    assert_eq!(status, 201, "{group}");
    a.load(s).await;
    b.load(s).await;
    assert_ne!(a.plan["ticket"], b.plan["ticket"]);
    (a, b, group["id"].as_str().unwrap().to_owned())
}

async fn ready(a: &mut Player, b: &mut Player, at: i64) {
    a.read("ready", at, 0).await;
    b.read("ready", at, 0).await;
    a.until("mode", json!("play")).await;
    b.until("mode", json!("play")).await;
    assert_eq!(a.plan["at_ms"], at + 800);
    assert_eq!(b.plan["at_ms"], at + 800);
}

#[tokio::test]
async fn clock_rejects_stale_readings_and_corrects_only_the_outlier() {
    let s = setup().await;
    let (mut a, mut b, id) = pair(&s, "sam").await;
    assert_eq!(call(&s, "sam", "GET", "/api/v1/time", None).await.1["at_ms"], 0);
    ready(&mut a, &mut b, 0).await;
    for second in 1..=4 {
        s.clock.advance(Duration::from_secs(1));
        let at = second * 1000;
        a.read("playing", at, 89200 + at).await;
        b.read("playing", at, 89208 + at).await;
    }
    a.until("status", json!("in_sync")).await;
    b.until("status", json!("in_sync")).await;
    s.clock.advance(Duration::from_secs(1));
    b.read("playing", 5000, 94000).await;
    b.until("rate_per_mille", json!(1050)).await;
    b.read("buffering", 4900, 0).await;
    b.read("buffering", 5200, 0).await;
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "play");
    s.clock.advance(Duration::from_secs(1));
    b.read("playing", 6000, 95200).await;
    b.until("rate_per_mille", json!(1000)).await;
    s.clock.advance(Duration::from_secs(1));
    b.read("playing", 7000, 98200).await;
    b.until("at_ms", json!(7800)).await;
    assert_eq!(b.plan["position_ms"], 97000);
    assert_eq!(a.plan["at_ms"], 800);
    let group = &sessions(&s, "sam").await[0];
    assert_eq!(group["members"][0]["status"], "waiting");
    assert_eq!(control(&s, "sam", &id, json!({"action":"seek","position_ms":6000})).await, 204);
    b.read("buffering", 7000, 0).await;
    a.expect("prepare").await;
    assert_eq!(a.plan["position_ms"], 6000);
    a.read("ready", 7000, 6000).await;
    s.clock.advance(Duration::from_secs(10));
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "play");
    a.until("at_ms", json!(17800)).await;
    b.until("mode", json!("prepare")).await;
    s.clock.advance(Duration::from_secs(2));
    b.read("ready", 19000, 6000).await;
    b.until("at_ms", json!(19800)).await;
    assert_eq!(b.plan["position_ms"], 8000);
    a.read("buffering", 19000, 7200).await;
    a.until("mode", json!("prepare")).await;
    assert_eq!(a.plan["position_ms"], 7200);
    b.expect("prepare").await;
    ready(&mut a, &mut b, 19000).await;
    say(&mut a.socket, json!({"type":"command","id":4,"target":b.id,"command":{"type":"pause"}})).await;
    b.expect("pause").await;
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "pause");
    // Keep the member connected. It's the pause deadline that ends
    // this session, even with a seek and regular reports.
    b.read("ready", 19000, 7200).await;
    for minute in 1..15 {
        s.clock.advance(Duration::from_secs(60));
        b.read("ready", 19000 + minute * 60000, 7200).await;
    }
    assert_eq!(control(&s, "sam", &id, json!({"action":"seek","position_ms":5000})).await, 204);
    b.until("position_ms", json!(5000)).await;
    s.clock.advance(Duration::from_secs(60));
    assert_eq!(sessions(&s, "sam").await, json!([]));
    b.expect("stop").await;
}

#[tokio::test]
async fn saved_selection_is_a_snapshot_and_legacy_or_unreachable_players_never_start() {
    let s = setup().await;
    let mut a = Player::open(&s, "sam", 12).await;
    let mut legacy = connect(&s, "sam").await;
    let other = tab_hello(&mut legacy, 14, 1).await;
    let save = json!({"name":"Both","members":[a.id,other]});
    let (status, group) = call(&s, "sam", "POST", GROUPS, Some(save)).await;
    assert_eq!(status, 201);
    let mut body = json!({"members":[a.id,other],"group":group["id"],"version":1,"work":s.films[0]});
    let (status, error) = call(&s, "sam", "POST", SESSIONS, Some(body.clone())).await;
    assert_eq!(status, 422);
    assert_eq!(error["details"]["target"], other);
    assert_eq!(sessions(&s, "sam").await, json!([]));
    body["members"] = json!([a.id]);
    let (status, g) = call(&s, "sam", "POST", SESSIONS, Some(body)).await;
    assert_eq!(status, 201, "{g}");
    a.load(&s).await;
    let path = format!("{GROUPS}/{}?version=1", group["id"].as_str().unwrap());
    assert_eq!(call(&s, "sam", "DELETE", &path, None).await.0, 204);
    let id = g["id"].as_str().unwrap();
    assert_eq!(sessions(&s, "sam").await[0]["id"], id);
    assert_eq!(sessions(&s, "alex").await, json!([]));
    assert_eq!(control(&s, "alex", id, json!({"action":"stop"})).await, 404);
    let mut wrong = a.body();
    wrong["device"] = json!(Uuid::nil());
    assert_eq!(call(&s, "sam", "POST", "/api/v1/play", Some(wrong)).await.0, 404);
    assert_eq!(control(&s, "sam", id, json!({"action":"leave","target":a.id})).await, 204);
    assert_eq!(call(&s, "sam", "POST", "/api/v1/play", Some(a.body())).await.0, 404);
    assert_eq!(sessions(&s, "sam").await, json!([]));
}

#[tokio::test]
async fn stream_limit_and_progress_follow_the_profile_through_a_writer_leaving() {
    let s = setup().await;
    s.api.seer().limits().set(SAMS_CHILD.profile, limits::Limits { streams: 1, ..Default::default() }).await.unwrap();
    let (mut a, mut b, id) = pair(&s, "child").await;
    let other = json!({"device":Uuid::from_u128(44),"work":s.films[1],"profile":crate::queue::browser()});
    let (status, refused) = call(&s, "child", "POST", "/api/v1/play", Some(other.clone())).await;
    assert_eq!(status, 429, "{refused}");
    assert_eq!(refused["details"]["sessions"].as_array().unwrap().len(), 1);
    ready(&mut a, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(2));
    a.read("playing", 2000, 91200).await;
    b.read("playing", 2000, 91400).await;
    let report = format!("/api/v1/playback/{}/report", b.playback.as_str().unwrap());
    let forged = json!({"state":"playing","position_ms":590000});
    assert_eq!(call(&s, "child", "POST", &report, Some(forged)).await.0, 200);
    assert_eq!(control(&s, "child", &id, json!({"action":"leave","target":a.id})).await, 204);
    s.clock.advance(Duration::from_secs(2));
    b.read("playing", 4000, 93200).await;
    assert_eq!(control(&s, "child", &id, json!({"action":"stop"})).await, 204);
    assert_eq!(sessions(&s, "sam").await, json!([]));
    assert_eq!(call(&s, "child", "POST", "/api/v1/play", Some(other)).await.0, 200);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let positions: Vec<i64> =
                sqlx::query_scalar("SELECT position FROM history WHERE work_id = ?1 AND ended IS NOT NULL")
                    .bind(s.films[0])
                    .fetch_all(s.db.read())
                    .await
                    .unwrap();
            let resumed: Option<i64> = sqlx::query_scalar("SELECT position FROM resume_places WHERE work_id = ?1")
                .bind(s.films[0])
                .fetch_optional(s.db.read())
                .await
                .unwrap();
            if resumed == Some(93200) && !positions.is_empty() {
                assert_eq!(positions, [93200]);
                let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM history WHERE work_id = ?1")
                    .bind(s.films[0])
                    .fetch_one(s.db.read())
                    .await
                    .unwrap();
                assert_eq!(count, 1);
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn only_the_first_profile_edits_and_skip_never_names_a_hidden_title() {
    let s = setup().await;
    let (mut a, _b, id) = pair(&s, "sam").await;
    let next = s.films[1];
    let queue = format!("/api/v1/playback/{id}/queue");
    let add = json!({"works":[next],"at":"last"});
    assert_eq!(call(&s, "sam", "POST", &queue, Some(add.clone())).await.0, 200);
    crate::queue::run(
        &s.db,
        sqlx::query("INSERT INTO work_tags (work_id,kind,value) VALUES (?1,'label','older')").bind(next),
    )
    .await;
    s.api
        .seer()
        .limits()
        .set(SAMS_CHILD.profile, limits::Limits { hidden: vec!["older".into()], ..Default::default() })
        .await
        .unwrap();
    let mut c = Player::open(&s, "child", 21).await;
    let join = json!({"action":"join","target":c.id});
    assert_eq!(control(&s, "sam", &id, join.clone()).await, 422);
    assert_eq!(control(&s, "child", &id, join.clone()).await, 204);
    c.load(&s).await;
    assert_eq!(call(&s, "child", "GET", &queue, None).await.0, 403);
    assert_eq!(call(&s, "child", "POST", &queue, Some(add.clone())).await.0, 403);
    assert_eq!(call(&s, "sam", "POST", &queue, Some(add)).await.0, 404);
    assert_eq!(control(&s, "child", &id, json!({"action":"next"})).await, 204);
    c.expect("unavailable").await;
    assert!(c.plan["work"].is_null() && c.plan["ticket"].is_null());
    assert_eq!(sessions(&s, "child").await, json!([]));
    assert_eq!(control(&s, "child", &id, join).await, 404);
    assert_eq!(control(&s, "child", &id, json!({"action":"next"})).await, 404);
    a.until("work", json!(next)).await;
    let visible = sessions(&s, "sam").await;
    assert_eq!(visible[0]["members"].as_array().unwrap().len(), 2);
    let (_, q) = call(&s, "sam", "GET", &queue, None).await;
    assert_eq!(q["now"]["work"], json!(next));
    assert_eq!(q["next"], json!([]));
}

#[tokio::test]
async fn ordinary_play_and_profile_switch_revoke_membership() {
    let s = setup().await;
    let (a, mut b, _) = pair(&s, "sam").await;
    let other = json!({"work":s.films[1],"device":a.device,"profile":crate::queue::browser()});
    let (status, played) = call(&s, "sam", "POST", "/api/v1/play", Some(other)).await;
    assert_eq!(status, 200, "{played}");
    assert_eq!(sessions(&s, "sam").await[0]["members"].as_array().unwrap().len(), 1);
    s.auth.sign_in("sam", SAMS_CHILD);
    say(&mut b.socket, json!({"type":"check"})).await;
    assert_eq!(next_of(&mut b.socket, "profile").await["profile"], json!(SAMS_CHILD.profile));
    assert_eq!(sessions(&s, "sam-too").await, json!([]));
}

#[tokio::test]
async fn a_paused_seek_and_join_wait_for_resume_and_an_end_advances_once() {
    let s = setup().await;
    let (mut a, mut b, id) = pair(&s, "sam").await;
    ready(&mut a, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(2));
    assert_eq!(control(&s, "sam", &id, json!({"action":"pause"})).await, 204);
    assert_eq!(control(&s, "sam", &id, json!({"action":"seek","position_ms":599000})).await, 204);
    let mut c = Player::open(&s, "sam", 13).await;
    assert_eq!(control(&s, "sam", &id, json!({"action":"join","target":c.id})).await, 204);
    c.expect("pause").await;
    assert_eq!(c.plan["position_ms"], 599000);
    assert_eq!(control(&s, "sam", &id, json!({"action":"leave","target":c.id})).await, 204);
    assert_eq!(control(&s, "sam", &id, json!({"action":"resume"})).await, 204);
    a.expect("prepare").await;
    b.expect("prepare").await;
    ready(&mut a, &mut b, 2000).await;
    let queue = format!("/api/v1/playback/{id}/queue");
    let add = json!({"works":[s.films[1],s.films[2]],"at":"last"});
    assert_eq!(call(&s, "sam", "POST", &queue, Some(add)).await.0, 200);
    s.clock.advance(Duration::from_secs(2));
    a.read("ended", 4000, 600000).await;
    b.read("ended", 4000, 600000).await;
    let (_, q) = call(&s, "sam", "GET", &queue, None).await;
    assert_eq!(q["now"]["work"], json!(s.films[1]));
    assert_eq!(q["next"][0]["work"], json!(s.films[2]));
    assert_eq!(sessions(&s, "sam").await[0]["work"], json!(s.films[1]));
}

#[tokio::test]
async fn silence_expires_without_playing_the_wait_into_history() {
    let s = setup().await;
    let (mut a, mut b, _) = pair(&s, "sam").await;
    ready(&mut a, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(2));
    a.read("playing", 2000, 91200).await;
    b.read("playing", 2000, 91200).await;
    s.clock.advance(Duration::from_secs(30));
    assert_eq!(sessions(&s, "sam").await[0]["members"][0]["status"], "waiting");
    let who = targets::Who { account: SAM.account, profile: SAM.profile };
    s.api.targets().send(&who, b.id.parse().unwrap(), targets::Command::Pause).await.unwrap();
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "pause");
    s.clock.advance(Duration::from_secs(60));
    assert_eq!(sessions(&s, "sam").await, json!([]));
    a.expect("stop").await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let position: Option<i64> =
                sqlx::query_scalar("SELECT position FROM history WHERE work_id = ?1 AND ended IS NOT NULL")
                    .bind(s.films[0])
                    .fetch_optional(s.db.read())
                    .await
                    .unwrap();
            if let Some(position) = position {
                assert_eq!(position, 91200);
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_replacement_keeps_the_ticket_but_invalidates_the_previous_readings() {
    let s = setup().await;
    let (mut a, mut b, _) = pair(&s, "sam").await;
    a.read("ready", 0, 0).await;
    let mut retry = a.body();
    retry["replaces"] = a.playback.clone();
    let (status, new) = call(&s, "sam", "POST", "/api/v1/play", Some(retry.clone())).await;
    assert_eq!(status, 200, "{new}");
    assert_ne!(new["session"], a.playback);
    assert_eq!(call(&s, "sam", "POST", "/api/v1/play", Some(retry)).await.0, 404);
    a.read("failed", 0, 0).await;
    assert_eq!(sessions(&s, "sam").await[0]["members"].as_array().unwrap().len(), 2);
    b.read("ready", 0, 0).await;
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "prepare");
    a.playback = new["session"].clone();
    a.read("ready", 0, 0).await;
    a.until("mode", json!("play")).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("failed", 1000, 0).await;
    assert_eq!(sessions(&s, "sam").await[0]["members"].as_array().unwrap().len(), 1);
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "play");
}

#[tokio::test]
async fn a_failed_late_seek_does_not_stall_the_others_again() {
    let s = setup().await;
    let (mut a, mut b, _) = pair(&s, "sam").await;
    a.read("ready", 0, 0).await;
    s.clock.advance(Duration::from_secs(10));
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "play");
    a.until("mode", json!("play")).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 11000, 90200).await;
    b.read("ready", 11000, 90000).await;
    b.until("mode", json!("play")).await;
    b.read("buffering", 11000, 90000).await;
    b.until("mode", json!("prepare")).await;
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "play");
}

#[tokio::test]
async fn next_resumes_the_queue_owners_film_and_remotes_address_the_queue() {
    let s = setup().await;
    let previous = json!({"work":s.films[1],"device":Uuid::from_u128(88),"profile":crate::queue::browser()});
    let (_, played) = call(&s, "sam", "POST", "/api/v1/play", Some(previous)).await;
    let path = format!("/api/v1/playback/{}/report", played["session"].as_str().unwrap());
    let stop = json!({"state":"stopped","position_ms":98500});
    assert_eq!(call(&s, "sam", "POST", &path, Some(stop)).await.0, 200);
    let (mut a, b, id) = pair(&s, "sam").await;
    let who = targets::Who { account: SAM.account, profile: SAM.profile };
    assert_eq!(s.api.targets().session_of(&who, b.id.parse().unwrap()), Some(id.parse().unwrap()));
    let queue = format!("/api/v1/playback/{id}/queue");
    let add = json!({"works":[s.films[1]],"at":"last"});
    assert_eq!(call(&s, "sam", "POST", &queue, Some(add)).await.0, 200);
    assert_eq!(control(&s, "sam", &id, json!({"action":"next"})).await, 204);
    a.until("work", json!(s.films[1])).await;
    assert_eq!(a.plan["position_ms"], 98500);
}

#[tokio::test]
async fn failed_handoff_keeps_an_independent_stream_and_its_queue() {
    let s = setup().await;
    let previous = json!({"work":s.films[1],"device":Uuid::from_u128(11),"profile":crate::queue::browser()});
    let (_, played) = call(&s, "sam", "POST", "/api/v1/play", Some(previous)).await;
    let old = played["session"].as_str().unwrap();
    let queue = format!("/api/v1/playback/{old}/queue");
    let add = json!({"works":[s.films[2]],"at":"last"});
    assert_eq!(call(&s, "sam", "POST", &queue, Some(add)).await.0, 200);
    let (mut a, mut b, _) = pair(&s, "sam").await;
    a.read("failed", 0, 0).await;
    b.read("failed", 0, 0).await;
    assert_eq!(sessions(&s, "sam").await, json!([]));
    let report = format!("/api/v1/playback/{old}/report");
    assert_eq!(call(&s, "sam", "POST", &report, Some(json!({"state":"playing","position_ms":2000}))).await.0, 200);
    let (_, q) = call(&s, "sam", "GET", &queue, None).await;
    assert_eq!(q["now"]["work"], json!(s.films[1]));
    assert_eq!(q["next"][0]["work"], json!(s.films[2]));
}

#[tokio::test]
async fn a_lost_play_response_can_be_retried_and_a_small_clock_lead_is_clamped() {
    let s = setup().await;
    let (mut a, mut b, _) = pair(&s, "sam").await;
    let (status, played) = call(&s, "sam", "POST", "/api/v1/play", Some(a.body())).await;
    assert_eq!(status, 200, "{played}");
    assert_ne!(played["session"], a.playback);
    a.playback = played["session"].clone();
    a.read("ready", 50, 90000).await;
    b.read("ready", 0, 90000).await;
    a.until("mode", json!("play")).await;
    assert_eq!(a.plan["at_ms"], 800);
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 1050, 90200).await;
    a.until("status", json!("catching_up")).await;
}

#[tokio::test]
async fn a_peer_start_and_a_retry_cannot_commit_the_first_devices_handoff() {
    let s = setup().await;
    let previous = json!({"work":s.films[1],"device":Uuid::from_u128(11),"profile":crate::queue::browser()});
    let (_, played) = call(&s, "sam", "POST", "/api/v1/play", Some(previous)).await;
    let old = played["session"].as_str().unwrap();
    let queue = format!("/api/v1/playback/{old}/queue");
    let add = json!({"works":[s.films[2]],"at":"last"});
    assert_eq!(call(&s, "sam", "POST", &queue, Some(add)).await.0, 200);
    let (mut a, mut b, id) = pair(&s, "sam").await;
    b.read("ready", 0, 0).await;
    s.clock.advance(Duration::from_secs(11));
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "play");
    b.until("mode", json!("play")).await;
    s.clock.advance(Duration::from_secs(1));
    b.read("playing", 12000, 90200).await;
    assert!(sessions(&s, "sam").await[0]["queue_version"].is_null());
    let (status, retry) = call(&s, "sam", "POST", "/api/v1/play", Some(a.body())).await;
    assert_eq!(status, 200, "{retry}");
    a.playback = retry["session"].clone();
    a.read("failed", 12000, 0).await;
    let report = format!("/api/v1/playback/{old}/report");
    assert_eq!(call(&s, "sam", "POST", &report, Some(json!({"state":"playing","position_ms":2000}))).await.0, 200);
    let (_, q) = call(&s, "sam", "GET", &queue, None).await;
    assert_eq!(q["now"]["work"], json!(s.films[1]));
    assert_eq!(q["next"][0]["work"], json!(s.films[2]));
    let queue = format!("/api/v1/playback/{id}/queue");
    let (_, q) = call(&s, "sam", "GET", &queue, None).await;
    assert_eq!(q["now"]["work"], json!(s.films[0]));
    assert_eq!(q["next"], json!([]));
}

#[tokio::test]
async fn a_transfer_survives_the_new_groups_skip_and_can_still_fail_back() {
    let s = setup().await;
    let (mut a, _b, old) = pair(&s, "sam").await;
    let previous = a.plan.clone();
    let mut stale = a.body();
    stale["replaces"] = a.playback.clone();
    let mut c = Player::open(&s, "sam", 15).await;
    let body = json!({"members":[c.id,a.id],"work":s.films[1]});
    let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(body)).await;
    assert_eq!(status, 201, "{group}");
    let new = group["id"].as_str().unwrap();
    c.load(&s).await;
    a.load(&s).await;
    assert_eq!(call(&s, "sam", "POST", "/api/v1/play", Some(stale)).await.0, 410);
    let queue = format!("/api/v1/playback/{new}/queue");
    let add = json!({"works":[s.films[2]],"at":"last"});
    assert_eq!(call(&s, "sam", "POST", &queue, Some(add)).await.0, 200);
    assert_eq!(control(&s, "sam", new, json!({"action":"next"})).await, 204);
    a.until("work", json!(s.films[2])).await;
    let list = sessions(&s, "sam").await;
    let first = list.as_array().unwrap().iter().find(|g| g["id"] == old).unwrap();
    assert_eq!(first["members"].as_array().unwrap().len(), 1);
    a.playback = Value::Null;
    a.read("failed", 0, 0).await;
    let list = sessions(&s, "sam").await;
    let first = list.as_array().unwrap().iter().find(|g| g["id"] == old).unwrap();
    assert_eq!(first["members"].as_array().unwrap().len(), 2);
    a.until("ticket", previous["ticket"].clone()).await;
}

#[tokio::test]
async fn a_whole_selection_carries_its_queue_at_the_stream_limit_even_after_a_change_of_mind() {
    let s = setup().await;
    s.api.seer().limits().set(SAMS_CHILD.profile, limits::Limits { streams: 1, ..Default::default() }).await.unwrap();
    let (mut a, mut b, old) = pair(&s, "child").await;
    let queue = format!("/api/v1/playback/{old}/queue");
    let add = json!({"works":[s.films[2]],"at":"last"});
    assert_eq!(call(&s, "child", "POST", &queue, Some(add)).await.0, 200);
    for work in [s.films[3], s.films[1]] {
        let body = json!({"members":[a.id,b.id],"work":work});
        let (status, created) = call(&s, "child", "POST", SESSIONS, Some(body)).await;
        assert_eq!(status, 201, "{created}");
        if work == s.films[3] {
            a.until("work", json!(work)).await;
            b.until("work", json!(work)).await;
        }
    }
    a.load(&s).await;
    b.load(&s).await;
    ready(&mut a, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(2));
    a.read("playing", 2000, 1200).await;
    b.read("playing", 2000, 1200).await;
    let list = sessions(&s, "child").await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    let id = list[0]["id"].as_str().unwrap();
    let queue = format!("/api/v1/playback/{id}/queue");
    let (_, q) = call(&s, "child", "GET", &queue, None).await;
    assert_eq!(q["now"]["work"], json!(s.films[1]));
    assert_eq!(q["next"][0]["work"], json!(s.films[2]));
}

#[tokio::test]
async fn a_shorter_copy_can_wait_for_the_next_title_without_expiring() {
    let s = setup().await;
    let (mut a, mut b, id) = pair(&s, "sam").await;
    ready(&mut a, &mut b, 0).await;
    let queue = format!("/api/v1/playback/{id}/queue");
    let add = json!({"works":[s.films[1]],"at":"last"});
    assert_eq!(call(&s, "sam", "POST", &queue, Some(add)).await.0, 200);
    for second in [1, 51, 101] {
        s.clock.advance(Duration::from_secs(if second == 1 { 1 } else { 50 }));
        a.read("playing", second * 1000, 89200 + second * 1000).await;
        b.read("ended", second * 1000, 90200).await;
    }
    let list = sessions(&s, "sam").await;
    assert_eq!(list[0]["work"], json!(s.films[0]));
    assert_eq!(list[0]["members"].as_array().unwrap().len(), 2);
    assert_eq!(control(&s, "sam", &id, json!({"action":"next"})).await, 204);
    b.until("work", json!(s.films[1])).await;
}

#[tokio::test]
async fn a_late_player_stalling_during_a_peers_correction_stays_local() {
    let s = setup().await;
    let (mut a, mut b, _) = pair(&s, "sam").await;
    a.read("ready", 0, 0).await;
    s.clock.advance(Duration::from_secs(10));
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "play");
    a.until("mode", json!("play")).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 11000, 93000).await;
    a.until("at_ms", json!(11800)).await;
    b.read("ready", 11000, 90000).await;
    b.until("mode", json!("play")).await;
    s.clock.advance(Duration::from_secs(1));
    b.read("buffering", 12000, 90000).await;
    b.until("mode", json!("prepare")).await;
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "play");
}

#[tokio::test]
async fn a_second_selection_after_only_one_handoff_keeps_the_original_queue() {
    let s = setup().await;
    let (mut a, mut b, old) = pair(&s, "sam").await;
    ready(&mut a, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 1000, 90200).await;
    b.read("playing", 1000, 90200).await;
    add_next(&s, &old).await;
    for (i, work) in [s.films[3], s.films[1]].into_iter().enumerate() {
        let id = select_pair(&s, &mut a, &mut b, work).await;
        let at = (i as i64 + 1) * 1000;
        ready(&mut a, &mut b, at).await;
        s.clock.advance(Duration::from_secs(1));
        a.read("playing", at + 1000, 200).await;
        if i == 1 {
            b.read("playing", at + 1000, 200).await;
            let queue = format!("/api/v1/playback/{id}/queue");
            let (status, q) = call(&s, "sam", "GET", &queue, None).await;
            assert_eq!(status, 200, "{q}");
            assert_eq!(q["now"]["work"], json!(s.films[1]));
            assert_eq!(q["next"][0]["work"], json!(s.films[2]), "original Up next disappeared");
        }
    }
}

#[tokio::test]
async fn a_same_title_handoff_at_the_stream_limit_keeps_one_history_record() {
    let s = setup().await;
    s.api.seer().limits().set(SAMS_CHILD.profile, limits::Limits { streams: 1, ..Default::default() }).await.unwrap();
    let (mut a, mut b, _) = pair(&s, "child").await;
    ready(&mut a, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(2));
    a.read("playing", 2000, 91200).await;
    b.read("playing", 2000, 91200).await;
    let body = json!({"members":[a.id,b.id],"work":s.films[0],"start_ms":91200});
    let (status, created) = call(&s, "child", "POST", SESSIONS, Some(body)).await;
    assert_eq!(status, 201, "{created}");
    a.load(&s).await;
    b.load(&s).await;
    ready(&mut a, &mut b, 2000).await;
    s.clock.advance(Duration::from_secs(2));
    a.read("playing", 4000, 92400).await;
    b.read("playing", 4000, 92400).await;
    let id = created["id"].as_str().unwrap();
    assert_eq!(control(&s, "child", id, json!({"action":"stop"})).await, 204);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let positions: Vec<i64> = sqlx::query_scalar(
                "SELECT position FROM history WHERE work_id = ?1 AND ended IS NOT NULL ORDER BY position",
            )
            .bind(s.films[0])
            .fetch_all(s.db.read())
            .await
            .unwrap();
            if positions.contains(&92400) {
                assert_eq!(positions, [92400], "one play was recorded twice");
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_handoff_can_complete_after_its_first_player_leaves() {
    let s = setup().await;
    let (mut a, mut b, old) = pair(&s, "sam").await;
    ready(&mut a, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 1000, 90200).await;
    b.read("playing", 1000, 90200).await;
    add_next(&s, &old).await;
    let id = select_pair(&s, &mut a, &mut b, s.films[1]).await;
    ready(&mut a, &mut b, 1000).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 2000, 200).await;
    assert_eq!(control(&s, "sam", &id, json!({"action":"leave","target":a.id})).await, 204);
    b.read("playing", 2000, 200).await;
    let queue = format!("/api/v1/playback/{id}/queue");
    let (status, q) = call(&s, "sam", "GET", &queue, None).await;
    assert_eq!(status, 200, "{q}");
    assert_eq!(q["now"]["work"], json!(s.films[1]));
    assert_eq!(q["next"][0]["work"], json!(s.films[2]), "original Up next disappeared");
}

async fn add_next(s: &Server, id: &str) {
    let queue = format!("/api/v1/playback/{id}/queue");
    let add = json!({"works":[s.films[2]],"at":"last"});
    assert_eq!(call(s, "sam", "POST", &queue, Some(add)).await.0, 200);
}

async fn up_next(s: &Server, id: &str) -> Value {
    let queue = format!("/api/v1/playback/{id}/queue");
    let (status, q) = call(s, "sam", "GET", &queue, None).await;
    assert_eq!(status, 200, "{q}");
    q["next"].clone()
}

async fn select_pair(s: &Server, a: &mut Player, b: &mut Player, work: Uuid) -> String {
    let body = json!({"members":[a.id,b.id],"work":work});
    let (status, created) = call(s, "sam", "POST", SESSIONS, Some(body)).await;
    assert_eq!(status, 201, "{created}");
    a.load(s).await;
    b.load(s).await;
    created["id"].as_str().unwrap().to_owned()
}

async fn report_status(s: &Server, id: &Value) -> u16 {
    let report = format!("/api/v1/playback/{}/report", id.as_str().unwrap());
    call(s, "sam", "POST", &report, Some(json!({"state":"playing","position_ms":2000}))).await.0
}

#[tokio::test]
async fn a_player_returning_keeps_up_next_even_when_its_peer_already_moved() {
    let s = setup().await;
    let (mut a, mut b, old) = pair(&s, "sam").await;
    ready(&mut a, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 1000, 90200).await;
    b.read("playing", 1000, 90200).await;
    let original = b.plan.clone();
    let previous = b.playback.clone();
    add_next(&s, &old).await;
    let expected = up_next(&s, &old).await;
    let id = select_pair(&s, &mut a, &mut b, s.films[1]).await;
    ready(&mut a, &mut b, 1000).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 2000, 200).await;
    b.read("failed", 2000, 0).await;
    assert_eq!(sessions(&s, "sam").await.as_array().unwrap().len(), 2);
    b.until("ticket", original["ticket"].clone()).await;
    assert_eq!(report_status(&s, &previous).await, 200);
    assert_eq!(up_next(&s, &old).await, expected);
    assert_eq!(up_next(&s, &id).await, json!([]));
    assert_eq!(control(&s, "sam", &old, json!({"action":"stop"})).await, 204);
    assert_eq!(up_next(&s, &id).await, json!([]));
}

#[tokio::test]
async fn two_attempts_replace_only_the_independent_play_and_never_restore_the_first_attempt() {
    for succeeds in [false, true] {
        let s = setup().await;
        let previous = json!({"work":s.films[1],"device":Uuid::from_u128(11),"profile":crate::queue::browser()});
        let (_, played) = call(&s, "sam", "POST", "/api/v1/play", Some(previous)).await;
        let old = played["session"].as_str().unwrap();
        add_next(&s, old).await;
        let expected = up_next(&s, old).await;
        let (mut a, mut b, _) = pair(&s, "sam").await;
        ready(&mut a, &mut b, 0).await;
        let stale = a.body();
        let attempt = a.playback.clone();
        s.clock.advance(Duration::from_secs(1));
        b.read("playing", 1000, 90200).await;
        let id = select_pair(&s, &mut a, &mut b, s.films[3]).await;
        assert_eq!(report_status(&s, &attempt).await, 410);
        assert_eq!(call(&s, "sam", "POST", "/api/v1/play", Some(stale)).await.0, 404);
        ready(&mut a, &mut b, 1000).await;
        s.clock.advance(Duration::from_secs(1));
        b.read("playing", 2000, 200).await;
        assert_eq!(report_status(&s, &played["session"]).await, 200);
        if succeeds {
            a.read("playing", 2000, 200).await;
            assert_eq!(report_status(&s, &played["session"]).await, 410);
            assert_eq!(up_next(&s, &id).await, expected);
        } else {
            a.read("failed", 2000, 0).await;
            assert_eq!(report_status(&s, &played["session"]).await, 200);
            assert_eq!(up_next(&s, old).await, expected);
            assert_eq!(up_next(&s, &id).await, json!([]));
        }
        let list = sessions(&s, "sam").await;
        assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
        assert_eq!(list[0]["id"], id);
    }
}

#[tokio::test]
async fn only_a_whole_reselection_can_redirect_up_next_while_another_member_loads() {
    let s = setup().await;
    let (mut a, mut b, source) = pair(&s, "sam").await;
    add_next(&s, &source).await;
    let expected = up_next(&s, &source).await;
    let whole = select_pair(&s, &mut a, &mut b, s.films[1]).await;
    ready(&mut a, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 1000, 200).await;
    let mut c = Player::open(&s, "sam", 13).await;
    let split = select_pair(&s, &mut a, &mut c, s.films[3]).await;
    ready(&mut a, &mut c, 1000).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 2000, 200).await;
    c.read("playing", 2000, 200).await;
    b.read("playing", 2000, 1200).await;
    assert_eq!(up_next(&s, &whole).await, expected);
    assert_eq!(up_next(&s, &split).await, json!([]));
}

#[tokio::test]
async fn a_whole_selection_uses_its_own_queue_even_before_the_first_player_starts() {
    let s = setup().await;
    let (mut a, _b, _) = pair(&s, "sam").await;
    let mut c = Player::open(&s, "sam", 13).await;
    let first = select_pair(&s, &mut a, &mut c, s.films[1]).await;
    ready(&mut a, &mut c, 0).await;
    s.clock.advance(Duration::from_secs(1));
    c.read("playing", 1000, 200).await;
    add_next(&s, &first).await;
    let expected = up_next(&s, &first).await;
    let second = select_pair(&s, &mut a, &mut c, s.films[3]).await;
    ready(&mut a, &mut c, 1000).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 2000, 200).await;
    c.read("playing", 2000, 200).await;
    assert_eq!(up_next(&s, &second).await, expected);
}

#[tokio::test]
async fn stopping_a_handoff_does_not_restart_the_previous_group() {
    for leave in [false, true] {
        let s = setup().await;
        let (mut a, mut b, _) = pair(&s, "sam").await;
        let old = b.playback.clone();
        let id = select_pair(&s, &mut a, &mut b, s.films[1]).await;
        ready(&mut a, &mut b, 0).await;
        s.clock.advance(Duration::from_secs(1));
        a.read("playing", 1000, 200).await;
        let action = if leave { json!({"action":"leave","target":b.id}) } else { json!({"action":"stop"}) };
        assert_eq!(control(&s, "sam", &id, action).await, 204);
        assert_eq!(report_status(&s, &old).await, 410);
        assert_eq!(sessions(&s, "sam").await.as_array().unwrap().len(), usize::from(leave));
    }
}

#[tokio::test]
async fn a_new_selection_can_move_to_another_tab_of_the_same_browser() {
    let s = setup().await;
    let (mut a, mut b, _) = pair(&s, "sam").await;
    let mut tab = another_tab(&s, &a).await;
    let next = select_pair(&s, &mut tab, &mut b, s.films[1]).await;
    ready(&mut tab, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(1));
    tab.read("playing", 1000, 200).await;
    b.read("playing", 1000, 200).await;
    assert_eq!(sessions(&s, "sam").await[0]["id"], next);
    a.expect("stop").await;
}

async fn another_tab(s: &Server, a: &Player) -> Player {
    let mut second = connect(s, "sam").await;
    say(
        &mut second,
        json!({"type":"hello","device":a.device,"tab":Uuid::from_u128(2),
        "browser":"safari","system":"mac","can":["play","pause","seek","stop"],"synchronized":true}),
    )
    .await;
    let id = next_of(&mut second, "announced").await["id"].as_str().unwrap().to_owned();
    Player { socket: second, who: "sam", device: a.device, id, plan: Value::Null, playback: Value::Null }
}

#[tokio::test]
async fn closing_a_replacement_tab_preserves_the_original_tab() {
    let s = setup().await;
    let (a, mut b, old) = pair(&s, "sam").await;
    let mut tab = another_tab(&s, &a).await;
    let next = select_pair(&s, &mut tab, &mut b, s.films[1]).await;
    tab.socket.close(None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let list = sessions(&s, "sam").await;
            if list.as_array().unwrap().iter().any(|g| g["id"] == next && g["members"].as_array().unwrap().len() == 1) {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(report_status(&s, &a.playback).await, 200);
    let list = sessions(&s, "sam").await;
    assert!(list.as_array().unwrap().iter().any(|g| g["id"] == old));
}

#[tokio::test]
async fn a_device_keeps_its_independent_queue_when_it_changes_the_other_player() {
    let s = setup().await;
    let previous = json!({"work":s.films[1],"device":Uuid::from_u128(11),"profile":crate::queue::browser()});
    let (_, played) = call(&s, "sam", "POST", "/api/v1/play", Some(previous)).await;
    let old = played["session"].as_str().unwrap();
    add_next(&s, old).await;
    let expected = up_next(&s, old).await;
    let (mut a, _b, first) = pair(&s, "sam").await;
    let mut c = Player::open(&s, "sam", 13).await;
    let next = select_pair(&s, &mut a, &mut c, s.films[3]).await;
    ready(&mut a, &mut c, 0).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 1000, 200).await;
    c.read("playing", 1000, 200).await;
    assert_eq!(up_next(&s, &next).await, expected);
    assert_eq!(up_next(&s, &first).await, json!([]));
}

#[tokio::test]
async fn correcting_an_unplayed_selection_keeps_the_confirmed_groups_queue_and_stream() {
    for (other_first, include_other) in [(false, false), (false, true), (true, true)] {
        let s = setup().await;
        s.api
            .seer()
            .limits()
            .set(SAMS_CHILD.profile, limits::Limits { streams: 1, ..Default::default() })
            .await
            .unwrap();
        let (mut a, mut b, source) = pair(&s, "child").await;
        let mut c = Player::open(&s, "child", 13).await;
        ready(&mut a, &mut b, 0).await;
        s.clock.advance(Duration::from_secs(1));
        a.read("playing", 1000, 90200).await;
        b.read("playing", 1000, 90200).await;
        let add = json!({"works":[s.films[2]],"at":"last"});
        let queue = format!("/api/v1/playback/{source}/queue");
        assert_eq!(call(&s, "child", "POST", &queue, Some(add)).await.0, 200);
        let members = if other_first { json!([c.id, a.id, b.id]) } else { json!([a.id, c.id]) };
        let first = json!({"members":members,"work":s.films[1]});
        assert_eq!(call(&s, "child", "POST", SESSIONS, Some(first)).await.0, 201);
        a.until("work", json!(s.films[1])).await;
        c.until("work", json!(s.films[1])).await;
        if other_first {
            b.until("work", json!(s.films[1])).await;
        }
        let members = if include_other { json!([a.id, b.id, c.id]) } else { json!([a.id, b.id]) };
        let body = json!({"members":members,"work":s.films[3]});
        let (status, next) = call(&s, "child", "POST", SESSIONS, Some(body)).await;
        assert_eq!(status, 201, "{next}");
        let mut players = vec![&mut a, &mut b];
        if include_other {
            players.push(&mut c);
        }
        for player in &mut players {
            player.load(&s).await;
            player.read("ready", 1000, 0).await;
        }
        s.clock.advance(Duration::from_secs(1));
        for player in &mut players {
            player.until("mode", json!("play")).await;
            player.read("playing", 2000, 200).await;
        }
        let queue = format!("/api/v1/playback/{}/queue", next["id"].as_str().unwrap());
        let (status, q) = call(&s, "child", "GET", &queue, None).await;
        assert_eq!(status, 200, "{q}");
        assert_eq!(q["next"][0]["work"], json!(s.films[2]));
    }
}

#[tokio::test]
async fn closing_both_tabs_during_a_move_gives_up_next_to_the_remaining_player() {
    for replacement_first in [false, true] {
        let s = setup().await;
        let (mut a, mut b, old) = pair(&s, "sam").await;
        add_next(&s, &old).await;
        let expected = up_next(&s, &old).await;
        let mut tab = another_tab(&s, &a).await;
        let id = select_pair(&s, &mut tab, &mut b, s.films[1]).await;
        ready(&mut tab, &mut b, 0).await;
        s.clock.advance(Duration::from_secs(1));
        b.read("playing", 1000, 200).await;
        let order = if replacement_first { [&mut tab, &mut a] } else { [&mut a, &mut tab] };
        for player in order {
            player.socket.close(None).await.unwrap();
        }
        let who = targets::Who { account: SAM.account, profile: SAM.profile };
        tokio::time::timeout(Duration::from_secs(5), async {
            while [&a, &tab].iter().any(|p| s.api.targets().synchronization(&who, p.id.parse().unwrap()).is_some()) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(control(&s, "sam", &id, json!({"action":"pause"})).await, 204);
        assert_eq!(up_next(&s, &id).await, expected);
    }
}

#[tokio::test]
async fn a_partial_redirect_cannot_take_up_next_from_the_original_who_already_started() {
    for succeeds in [true, false] {
        let s = setup().await;
        let (mut a, mut b, source) = pair(&s, "sam").await;
        ready(&mut a, &mut b, 0).await;
        s.clock.advance(Duration::from_secs(1));
        a.read("playing", 1000, 90200).await;
        b.read("playing", 1000, 90200).await;
        let original = b.plan.clone();
        add_next(&s, &source).await;
        let expected = up_next(&s, &source).await;
        let first = select_pair(&s, &mut a, &mut b, s.films[1]).await;
        ready(&mut a, &mut b, 1000).await;
        let stale = b.body();
        s.clock.advance(Duration::from_secs(1));
        a.read("playing", 2000, 200).await;
        let mut c = Player::open(&s, "sam", 13).await;
        let second = select_pair(&s, &mut b, &mut c, s.films[3]).await;
        assert_eq!(call(&s, "sam", "POST", "/api/v1/play", Some(stale)).await.0, 404);
        ready(&mut b, &mut c, 2000).await;
        s.clock.advance(Duration::from_secs(1));
        c.read("playing", 3000, 200).await;
        if succeeds {
            b.read("playing", 3000, 200).await;
        } else {
            b.read("failed", 3000, 0).await;
            b.until("ticket", original["ticket"].clone()).await;
        }
        for _ in 0..2 {
            sessions(&s, "sam").await;
            assert_eq!(up_next(&s, &second).await, json!([]));
            if succeeds {
                assert_eq!(up_next(&s, &first).await, expected);
            } else {
                assert_eq!(up_next(&s, &source).await, expected);
                assert_eq!(up_next(&s, &first).await, json!([]));
            }
        }
    }
}

#[tokio::test]
async fn a_ready_joiner_can_return_to_a_paused_session() {
    let s = setup().await;
    let (mut a, mut b, id) = pair(&s, "sam").await;
    ready(&mut a, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(1));
    assert_eq!(control(&s, "sam", &id, json!({"action":"pause"})).await, 204);
    let mut c = Player::open(&s, "sam", 13).await;
    assert_eq!(control(&s, "sam", &id, json!({"action":"join","target":c.id})).await, 204);
    c.expect("pause").await;
    let (status, play) = call(&s, "sam", "POST", "/api/v1/play", Some(c.body())).await;
    assert_eq!(status, 200);
    c.playback = play["session"].clone();
    c.read("ready", 1000, 0).await;
    let mut d = Player::open(&s, "sam", 14).await;
    select_pair(&s, &mut c, &mut d, s.films[1]).await;
    c.read("failed", 1000, 0).await;
    let list = sessions(&s, "sam").await;
    let original = list.as_array().unwrap().iter().find(|g| g["id"] == id).unwrap();
    assert_eq!(original["members"].as_array().unwrap().len(), 3);
    assert_eq!(report_status(&s, &play["session"]).await, 200);
}

#[tokio::test]
async fn a_different_title_cannot_claim_the_continuing_groups_history() {
    let s = setup().await;
    let (mut a, mut b, _) = pair(&s, "sam").await;
    ready(&mut a, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 1000, 90200).await;
    b.read("playing", 1000, 90200).await;
    select_pair(&s, &mut a, &mut b, s.films[1]).await;
    ready(&mut a, &mut b, 1000).await;
    let mut c = Player::open(&s, "sam", 13).await;
    let body = json!({"members":[b.id,c.id],"work":s.films[0],"start_ms":90200});
    let (status, created) = call(&s, "sam", "POST", SESSIONS, Some(body)).await;
    assert_eq!(status, 201, "{created}");
    b.load(&s).await;
    c.load(&s).await;
    ready(&mut b, &mut c, 1000).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 2000, 200).await;
    b.read("playing", 2000, 90400).await;
    c.read("playing", 2000, 90400).await;
    let id = created["id"].as_str().unwrap();
    assert_eq!(control(&s, "sam", id, json!({"action":"stop"})).await, 204);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let positions: Vec<i64> = sqlx::query_scalar(
                "SELECT position FROM history WHERE work_id = ?1 AND ended IS NOT NULL ORDER BY position",
            )
            .bind(s.films[0])
            .fetch_all(s.db.read())
            .await
            .unwrap();
            if positions.contains(&90400) {
                assert_eq!(positions, [90400]);
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}
