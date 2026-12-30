//! A Jellyfin controller, a browser on the real socket and an Apple TV
//! answering AirPlay commands over an in-memory connection.

use super::*;
use cast::airplay::player::fake::Receivers;

struct NoDiscovery;
impl cast::Look for NoDiscovery {
    fn look<'a>(
        &'a self,
        _: &'a [std::net::Ipv4Addr],
    ) -> std::pin::Pin<Box<dyn Future<Output = Vec<cast::Found>> + Send + 'a>> {
        panic!("saved groups must not start discovery")
    }
}

pub(in super::super) async fn attach(
    s: &Server,
    context: Context,
    catalog: catalog::Catalog,
    playback: playback::Playback,
    screens: Receivers,
) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE accounts SET home = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let tv = cast::Found {
        id: "tv".into(),
        name: "Screen".into(),
        protocol: cast::Protocol::AirPlay,
        model: Some("AppleTV14,1".into()),
        address: SocketAddr::from(([127, 0, 0, 1], 7000)),
        video: true,
    };
    cast::store::add(&s.db, context.new_id(), &tv, 0).await.unwrap();
    let paired = cast::airplay::pairing::Paired { id: context.new_id().to_string(), public_key: vec![3; 32] };
    cast::store::save_pairing(
        &s.db,
        &cast::store::Sealer::derive(&[1; 32]),
        context.random(),
        &tv.id,
        &tv.name,
        &paired,
        0,
    )
    .await
    .unwrap();
    let mut options = cast::Options::new(cast::Listening { address: s.address, loopback: true });
    options.look = Box::new(NoDiscovery);
    options.seer = Some(s.api.seer().clone());
    let casting = cast::Casting::new(context, s.db.clone(), catalog, playback, &[1; 32], options);
    casting.simulate_receivers(screens);
    casting.load().await.unwrap();
    s.api.clone().with_casting(casting.clone());
    casting.set_casting(true).await.unwrap();
}

struct Rooms {
    s: Server,
    screens: Receivers,
    web: Tab,
    token: String,
    group: String,
}

impl Rooms {
    async fn save() -> Self {
        let screens = Receivers::default();
        let s = server_with(Some(screens.clone())).await;
        let (token, _, _) = s.sign_in("sam").await;
        let web = Tab::open(&s, 1, true).await;
        let tv = cast::target_id("airplay:tv");
        let saved = s.web(Method::POST, GROUPS, Some(json!({"name":"Rooms","members":[web.id,tv]}))).await;
        assert_eq!(saved["members"][1]["synchronized"], true);
        let list = s.get(&token, "/Sessions").await;
        let player = list.as_array().unwrap().iter().find(|p| p["DeviceName"] == "Rooms").unwrap();
        assert_eq!(player["PlayableMediaTypes"], json!(["Video"]));
        assert!(screens.screen("tv").basic.is_empty());
        Self { s, screens, web, token, group: player["Id"].as_str().unwrap().to_owned() }
    }

    async fn play(&self, expected: u16) {
        self.s
            .command(
                &self.token,
                &self.group,
                &format!("Playing?ItemIds={}&StartPositionTicks=120000000", self.s.work),
                expected,
            )
            .await;
    }

    async fn wait_for_tv(&self, ready: impl Fn(&cast::airplay::player::fake::Screen) -> bool) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !ready(&self.screens.screen("tv")) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }

    // The receiver must demonstrate motion on the server clock.
    async fn advance(&self, ms: usize) {
        tokio::time::pause();
        for _ in 0..ms / 5 {
            let step = Duration::from_millis(5);
            self.s.clock.advance(step);
            tokio::time::advance(step).await;
            for _ in 0..6 {
                tokio::task::yield_now().await;
            }
        }
        tokio::time::resume();
    }

    async fn start(&mut self) -> Value {
        self.play(204).await;
        let first = self.web.plan("prepare").await;
        let media = self.web.load(&self.s, &first).await;
        self.web.barrier().await;
        self.wait_for_tv(|t| !t.loads.is_empty()).await;
        self.advance(1800).await;
        let start = self.web.plan("play").await;
        self.web.report(&start, "playing", media.clone()).await;
        self.web.barrier().await;
        self.advance(500).await;
        let tv = self.screens.screen("tv");
        assert_eq!(tv.loads, [12000]);
        assert_eq!(tv.rates.last().unwrap().1, 1000);
        let running = self.s.web(Method::GET, RUNNING, None).await;
        assert_eq!(running.as_array().unwrap().len(), 1);
        assert_eq!(running[0]["members"].as_array().unwrap().len(), 2);
        assert_eq!(running[0]["at_ms"], start["at_ms"]);
        media
    }
}

#[tokio::test]
async fn a_saved_tv_and_browser_follow_one_jellyfin_player() {
    let mut rooms = Rooms::save().await;
    let media = rooms.start().await;
    let Rooms { ref s, ref token, ref group, .. } = rooms;
    let active = s.group(token, group).await;
    assert_eq!(active["NowPlayingItem"]["Name"], "Heat");
    assert!(active["PlayState"]["PositionTicks"].as_i64().unwrap() > 120000000);
    s.command(token, group, "Playing/Pause", 204).await;
    rooms.web.plan("pause").await;
    rooms.wait_for_tv(|t| t.rates.last().unwrap().1 == 0).await;
    s.command(token, group, "Playing/Seek?SeekPositionTicks=420000000", 204).await;
    assert_eq!(rooms.web.plan("pause").await["position_ms"], 42000);
    rooms.wait_for_tv(|t| t.loads.last() == Some(&42000)).await;
    s.command(token, group, "Playing/Unpause", 204).await;
    let again = rooms.web.plan("prepare").await;
    rooms.web.report(&again, "ready", media).await;
    rooms.web.barrier().await;
    rooms.advance(1800).await;
    assert_eq!(rooms.web.plan("play").await["position_ms"], 42000);
    assert_eq!(rooms.screens.screen("tv").rates.last().unwrap().1, 1000);
    s.command(token, group, "Playing/Stop", 204).await;
    rooms.web.plan("stop").await;
    rooms.wait_for_tv(|t| t.stopped == 1).await;
    assert_eq!(s.web(Method::GET, RUNNING, None).await, json!([]));
}

#[tokio::test]
async fn a_shared_tv_never_grants_another_account_the_group_or_its_queue() {
    let mut rooms = Rooms::save().await;
    let s = &rooms.s;
    let (other, profile, _) = s.sign_in("alex").await;
    restrict(s, &profile).await;
    rooms.start().await;
    let s = &rooms.s;
    let tv = cast::target_id("airplay:tv").simple().to_string();
    s.command(&rooms.token, &rooms.group, &format!("Playing?PlayCommand=PlayLast&ItemIds={}", s.episode), 204).await;
    let list = s.get(&other, "/Sessions").await;
    assert!(!list.to_string().contains(&rooms.group));
    let screen = list.as_array().unwrap().iter().find(|p| p["Id"] == tv).unwrap();
    assert!(screen.get("NowPlayingItem").is_none());
    assert!(screen["PlayState"].get("PositionTicks").is_none());
    assert_eq!(screen["NowPlayingQueue"], json!([]));
    s.command(&other, &rooms.group, "Playing/Stop", 404).await;
    s.command(&other, &tv, "Playing/Pause", 503).await;
    s.command(&other, &tv, "Playing/Stop", 204).await;
    rooms.wait_for_tv(|t| t.stopped == 1).await;
    let running = s.web(Method::GET, RUNNING, None).await;
    assert_eq!(running[0]["members"].as_array().unwrap().len(), 1);
    assert_eq!(running[0]["members"][0]["target"], rooms.web.id);
    assert_eq!(s.group(&rooms.token, &rooms.group).await["NowPlayingQueue"][1]["Id"], s.episode.simple().to_string());
}

#[tokio::test]
async fn losing_household_access_hides_the_running_group_and_blocks_stop() {
    let mut rooms = Rooms::save().await;
    rooms.start().await;
    check_lost_access(&rooms).await;
}

#[tokio::test]
async fn a_tv_still_playing_during_a_handoff_still_requires_household_access() {
    let mut rooms = Rooms::save().await;
    rooms.start().await;
    let s = &rooms.s;
    // The new browser withholds Ready. The TV is still following the
    // saved group's clock while its second stream prepares.
    let waiting = Tab::open(s, 2, true).await;
    let selection = json!({"members":[waiting.id,cast::target_id("airplay:tv")],"work":s.episode});
    s.web(Method::POST, RUNNING, Some(selection)).await;
    rooms.wait_for_tv(|t| t.basic.len() == 2).await;
    assert_eq!(s.group(&rooms.token, &rooms.group).await["NowPlayingItem"]["Name"], "Heat");
    check_lost_access(&rooms).await;
}

async fn check_lost_access(rooms: &Rooms) {
    let s = &rooms.s;
    let mut tx = s.db.write().await.unwrap();
    // The owner is always home. Model a transfer to Alex before
    // withdrawing Sam's access, ahead of the cast menu's next refresh.
    sqlx::query("UPDATE profiles SET role=2 WHERE role=1").execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE profiles SET role=1 WHERE account_id=(SELECT id FROM accounts WHERE name='alex')")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE accounts SET home=0 WHERE name='sam'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let player = s.group(&rooms.token, &rooms.group).await;
    assert!(player.get("NowPlayingItem").is_none());
    assert_eq!(player["SupportsMediaControl"], false);
    s.command(&rooms.token, &rooms.group, "Playing/Stop", 404).await;
    rooms.play(503).await;
    assert_eq!(rooms.screens.screen("tv").stopped, 0);
}

#[tokio::test]
async fn an_unpaired_tv_prevents_any_start() {
    let rooms = Rooms::save().await;
    assert!(cast::store::forget_pairing(&rooms.s.db, "tv").await.unwrap());
    rooms.play(503).await;
    assert_eq!(rooms.s.web(Method::GET, RUNNING, None).await, json!([]));
    assert!(rooms.screens.screen("tv").basic.is_empty());
}

#[tokio::test]
async fn a_tv_that_accepts_play_but_never_moves_misses_the_group_deadline() {
    let mut rooms = Rooms::save().await;
    rooms.screens.update("tv", |t| t.ignore_play = true);
    rooms.start().await;
    // The TV's own stall timeout is longer than the shared start's.
    rooms.advance(10000).await;
    assert_eq!(rooms.s.web(Method::GET, RUNNING, None).await, json!([]));
    rooms.web.plan("stop").await;
    rooms.wait_for_tv(|t| t.stopped == 1).await;
}

#[tokio::test]
async fn a_failed_or_sleeping_tv_never_leaves_the_browser_playing_alone() {
    for sleeping in [false, true] {
        let mut rooms = Rooms::save().await;
        rooms.screens.update("tv", |t| {
            t.reject_rates = !sleeping;
            t.sleeping = sleeping;
        });
        rooms.play(204).await;
        if sleeping {
            let plan = rooms.web.plan("prepare").await;
            rooms.web.load(&rooms.s, &plan).await;
            rooms.web.barrier().await;
            rooms.wait_for_tv(|t| !t.loads.is_empty()).await;
            rooms.s.clock.advance(Duration::from_secs(10));
        }
        rooms.wait_for_tv(|t| t.stopped == 1).await;
        rooms.web.plan("stop").await;
        assert_eq!(rooms.s.web(Method::GET, RUNNING, None).await, json!([]));
        assert!(!rooms.screens.screen("tv").rates.iter().any(|(_, speed)| *speed == 1000));
    }
}
