//! Live TV's rules against M3U playlists served locally: feeds merged into
//! channels across providers and refreshes, choices by hand that survive
//! them, a 25,000-channel lineup chosen from and paged, and a profile
//! limited to its groups.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{Path, State};
use axum::routing::get;
use context::Context;
use integrations::{Connections, Registry, Role, SecretKey};
use live::{EditorFilter, Filter, Live, Seeing, State as ChannelState};
use uuid::Uuid;

/// Playlists by name, served as `/{name}.m3u`.
#[derive(Clone, Default)]
struct Lists(Arc<Mutex<std::collections::HashMap<String, String>>>);

async fn list(State(lists): State<Lists>, Path(name): Path<String>) -> String {
    let name = name.trim_end_matches(".m3u");
    lists.0.lock().unwrap().get(name).cloned().unwrap_or_default()
}

struct Setup {
    _dir: tempfile::TempDir,
    live: Live,
    lists: Lists,
    base: String,
}

async fn setup() -> Setup {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let lists = Lists::default();
    let app = Router::new().route("/{name}", get(list)).with_state(lists.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let mut registry = Registry::new();
    registry.register(Arc::new(live_m3u::M3u)).unwrap();
    let connections = Connections::new(
        Context::system(),
        db.clone(),
        registry,
        SecretKey::derive(&[3; 32]),
        dir.path().join("cache"),
    );
    let live = Live::new(Context::system(), db, connections);
    Setup { _dir: dir, live, lists, base }
}

/// A playlist entry: name, `tvg-id`, group.
type Entry<'a> = (&'a str, Option<&'a str>, &'a str);

fn playlist(base: &str, entries: &[Entry]) -> String {
    let mut text = String::from("#EXTM3U\n");
    for (name, id, group) in entries {
        let id = id.map(|id| format!(" tvg-id=\"{id}\"")).unwrap_or_default();
        let key: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
        let _ = writeln!(text, "#EXTINF:-1{id} group-title=\"{group}\",{name}\n{base}/s/{key}.ts");
    }
    text
}

impl Setup {
    fn serve(&self, name: &str, entries: &[Entry]) {
        self.lists.0.lock().unwrap().insert(name.into(), playlist(&self.base, entries));
    }

    async fn add(&self, name: &str) -> Uuid {
        let connections = self.live.connections();
        let m3u = connections.registry().get("m3u").unwrap().clone();
        let settings = serde_json::json!({ "address": format!("{}/{name}.m3u", self.base) });
        let info = connections.store().create(m3u.as_ref(), name, &[Role::LiveProvider], settings).await.unwrap();
        connections.open(info.id).await.unwrap();
        assert_eq!(self.live.adopt().await.unwrap(), [info.id]);
        info.id
    }

    async fn names(&self, seeing: &Seeing, filter: &Filter) -> Vec<String> {
        let page = self.live.channels_for(seeing, filter, None, 200).await.unwrap();
        page.items.into_iter().map(|c| c.name).collect()
    }

    async fn channel(&self, name: &str) -> live::EditorChannel {
        let filter = EditorFilter { q: Some(name.to_owned()), ..EditorFilter::default() };
        let page = self.live.lineup(&filter, None, 10).await.unwrap();
        page.items.into_iter().find(|c| c.name == name).unwrap()
    }

    /// Each channel's feeds' names, by the channel's name.
    async fn channels(&self) -> Vec<(String, Vec<String>)> {
        let page = self.live.lineup(&EditorFilter::default(), None, 200).await.unwrap();
        page.items.into_iter().map(|c| (c.name, c.feeds.into_iter().map(|f| f.name).collect())).collect()
    }
}

fn everyone() -> Seeing {
    Seeing { profile: Uuid::from_u128(1), groups: None }
}

#[tokio::test]
async fn feeds_merge_by_guide_channel_and_choices_by_hand_survive_refreshes() {
    let setup = setup().await;
    setup.serve(
        "a",
        &[
            ("##### UK #####", None, "UK| General"),
            ("BBC One East", Some("bbc1.uk"), "UK| General"),
            ("BBC One West", Some("bbc1.uk"), "UK| General"),
            ("ITV", Some("itv.uk"), "UK| General"),
            ("ITV +1", Some("itv.uk"), "UK| General"),
            ("Dave HD", None, "UK| Entertainment"),
            ("Dave 4K", None, "UK| Entertainment"),
            ("Film One", Some("(no tvg-id)(m3u4u)"), "UK| Entertainment"),
            ("Film Two", Some("(no tvg-id)(m3u4u)"), "UK| Entertainment"),
            ("Film Three", Some("(no tvg-id)(m3u4u)"), "UK| Entertainment"),
            ("Film Four", Some("(no tvg-id)(m3u4u)"), "UK| Entertainment"),
        ],
    );
    setup.serve("b", &[("BBC 1 East FHD", Some("BBC1.uk"), "Entertainment"), ("Dave", None, "Entertainment")]);
    let (a, b) = (setup.add("a").await, setup.add("b").await);
    setup.live.refresh(a).await.unwrap();
    setup.live.refresh(b).await.unwrap();

    let channels = setup.channels().await;
    let feeds_of = |name: &str| channels.iter().find(|(n, _)| n == name).map(|(_, f)| f.clone()).unwrap();
    assert_eq!(feeds_of("BBC One East"), ["BBC One East", "BBC 1 East FHD"], "one guide id, across providers");
    assert_eq!(feeds_of("BBC One West"), ["BBC One West"], "East and West share an id, and stay apart");
    assert_eq!(feeds_of("ITV"), ["ITV"]);
    assert_eq!(feeds_of("ITV +1"), ["ITV +1"], "a +1 is never merged");
    assert_eq!(feeds_of("Dave HD"), ["Dave HD", "Dave 4K"], "variants are merged");
    assert_eq!(feeds_of("Dave"), ["Dave"], "without a guide id, another provider's stays its own");
    for name in ["Film One", "Film Two", "Film Three", "Film Four"] {
        assert_eq!(feeds_of(name), [name], "a placeholder id merges nothing");
    }
    assert!(!channels.iter().any(|(n, _)| n.contains("#####")), "a divider is no channel");

    // Groups, cleaned of their regions; one "Entertainment" from both.
    let groups = setup.live.groups_for(&everyone()).await.unwrap();
    let names: Vec<(&str, Option<&str>)> =
        groups.items.iter().map(|g| (g.name.as_str(), g.region.as_deref())).collect();
    assert_eq!(names, [("General", Some("UK")), ("Entertainment", Some("UK")), ("Entertainment", None)]);

    // By hand: Dave merged, Dave 4K split off, ITV and ITV +1 kept apart.
    let dave_hd = setup.channel("Dave HD").await;
    let dave = setup.channel("Dave").await;
    setup.live.merge(&[dave_hd.id, dave.id]).await.unwrap();
    let four_k = dave_hd.feeds.iter().find(|f| f.name == "Dave 4K").unwrap();
    setup.live.split(four_k.provider, &four_k.feed_id).await.unwrap();
    let renamed = live::ChannelChange { name: Some("Dave (UK)".into()), ..Default::default() };
    setup.live.change_channel(dave_hd.id, renamed).await.unwrap();

    // Refreshed with the order changed: everything by hand stays.
    setup.serve("b", &[("Dave", None, "Entertainment"), ("BBC 1 East FHD", Some("BBC1.uk"), "Entertainment")]);
    setup.live.refresh(a).await.unwrap();
    setup.live.refresh(b).await.unwrap();
    let channels = setup.channels().await;
    let feeds_of = |name: &str| channels.iter().find(|(n, _)| n == name).map(|(_, f)| f.clone());
    assert_eq!(feeds_of("Dave (UK)").unwrap(), ["Dave HD", "Dave"], "merged by hand, and renamed, kept");
    assert_eq!(feeds_of("Dave 4K").unwrap(), ["Dave 4K"], "split off, kept");
    let again = setup.channel("Dave (UK)").await;
    assert_eq!(again.id, dave_hd.id, "the channel keeps its id");
    assert_eq!(again.set, ["name"]);
}

#[tokio::test]
async fn shared_ids_kept_apart_by_hand_stay_apart() {
    let setup = setup().await;
    setup.serve("a", &[("Sky Sports", Some("sky.uk"), "Sport")]);
    setup.serve("b", &[("Sky Sports Main", Some("sky.uk"), "Sport")]);
    let (a, b) = (setup.add("a").await, setup.add("b").await);
    setup.live.refresh(a).await.unwrap();
    setup.live.refresh(b).await.unwrap();
    let page = setup.live.lineup(&EditorFilter::default(), None, 10).await.unwrap();
    assert_eq!(page.items.len(), 1, "one guide id: one channel");
    let channel = &page.items[0];
    let feed = channel.feeds.iter().find(|f| f.name == "Sky Sports Main").unwrap();
    let split = setup.live.split(feed.provider, &feed.feed_id).await.unwrap();
    setup.live.keep_apart(channel.id, split.id).await.unwrap();
    setup.live.release(split.id).await.unwrap();
    // Released, the feed would merge again; kept apart by the other's hold,
    // it doesn't while that holds. Keep apart once more, and refresh.
    let page = setup.live.lineup(&EditorFilter::default(), None, 10).await.unwrap();
    if page.items.len() == 1 {
        let channel = &page.items[0];
        let feed = channel.feeds.iter().find(|f| f.name == "Sky Sports Main").unwrap();
        let split = setup.live.split(feed.provider, &feed.feed_id).await.unwrap();
        setup.live.keep_apart(channel.id, split.id).await.unwrap();
    }
    setup.live.refresh(a).await.unwrap();
    setup.live.refresh(b).await.unwrap();
    let page = setup.live.lineup(&EditorFilter::default(), None, 10).await.unwrap();
    assert_eq!(page.items.len(), 2, "kept apart, across refreshes");
    assert_eq!(page.items[0].apart.len(), 1);
}

#[tokio::test]
async fn a_large_lineup_is_chosen_from_and_paged() {
    let setup = setup().await;
    // 25,000 channels in 1,000 groups of 25 regions.
    let regions = ["UK", "US", "DE", "FR", "ES", "IT", "NL", "PL", "PT", "TR", "AR", "IN", "BR", "CA", "AU"];
    let mut names = Vec::new();
    for g in 0..1000 {
        let region = regions[g % regions.len()];
        let kind = match g % 40 {
            0 => "Adult".to_owned(),
            15 => "Radio".to_owned(),
            _ => format!("Group {g}"),
        };
        let group = format!("{region}| {kind}");
        for c in 0..25 {
            names.push((format!("{region} Channel {g}-{c}"), format!("c{g}-{c}"), group.clone()));
        }
    }
    let entries: Vec<Entry> = names.iter().map(|(n, i, g)| (n.as_str(), Some(i.as_str()), g.as_str())).collect();
    setup.serve("world", &entries);
    let world = setup.add("world").await;
    let refreshed = setup.live.refresh(world).await.unwrap();
    assert_eq!((refreshed.feeds, refreshed.large), (25_000, true));
    let provider = setup.live.provider(world).await.unwrap();
    assert!(provider.large && provider.choosing);
    assert_eq!(
        setup.live.channels_for(&everyone(), &Filter::default(), None, 100).await.unwrap().total,
        0,
        "nothing shown yet"
    );

    let choice = setup.live.choice(world, Some("GB")).await.unwrap();
    let uk = choice.iter().find(|r| r.region.as_deref() == Some("UK")).unwrap();
    let suggested: Vec<Uuid> = uk.groups.iter().filter(|g| g.suggested).map(|g| g.id).collect();
    assert!(uk.groups.iter().any(|g| g.name == "Adult" && !g.suggested), "adult isn't suggested");
    assert!(uk.groups.iter().any(|g| g.name == "Radio" && !g.suggested), "nor radio");
    assert!(choice.iter().filter(|r| r.region.as_deref() != Some("UK")).all(|r| r.groups.iter().all(|g| !g.suggested)));
    setup.live.choose(world, &suggested).await.unwrap();

    let shown = i64::try_from(suggested.len() * 25).unwrap();
    let mut cursor = None;
    let mut seen = 0;
    loop {
        let page = setup.live.channels_for(&everyone(), &Filter::default(), cursor.as_deref(), 100).await.unwrap();
        assert_eq!(page.total, shown, "each page says how many in all");
        assert!(page.items.len() <= 100);
        seen += page.items.len();
        match page.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(i64::try_from(seen).unwrap(), shown);
    let all = setup.live.lineup(&EditorFilter::default(), None, 100).await.unwrap();
    assert_eq!(all.counts.all, 25_000, "the editor sees every channel");
    assert_eq!(all.counts.hidden, 25_000 - shown, "what isn't chosen is hidden, and kept");
    let hidden = EditorFilter { state: Some(ChannelState::Hidden), region: Some("US".into()), ..Default::default() };
    assert_eq!(setup.live.lineup(&hidden, None, 10).await.unwrap().total, 67 * 25, "filtered by region and state");

    // A group added later comes in hidden, and new.
    let mut more = entries.clone();
    more.push(("UK Late", Some("late"), "UK| Late Additions"));
    setup.serve("world", &more);
    setup.live.refresh(world).await.unwrap();
    assert_eq!(setup.live.provider(world).await.unwrap().new_groups, 1);
    let found = Filter { q: Some("UK Late".into()), ..Filter::default() };
    assert!(setup.names(&everyone(), &found).await.is_empty());
}

#[tokio::test]
async fn a_profile_limited_to_its_groups_sees_only_them() {
    let setup = setup().await;
    setup.serve(
        "a",
        &[
            ("CBeebies", Some("cbeebies"), "Kids"),
            ("Nick Jr", Some("nickjr"), "Kids"),
            ("Film4", Some("film4"), "Movies"),
            ("News 24", Some("news"), "News"),
        ],
    );
    let a = setup.add("a").await;
    setup.live.refresh(a).await.unwrap();
    let groups = setup.live.groups_for(&everyone()).await.unwrap();
    let kids = groups.items.iter().find(|g| g.name == "Kids").unwrap().id;
    let kid = Seeing { profile: Uuid::from_u128(2), groups: Some(vec![kids]) };
    assert_eq!(setup.names(&kid, &Filter::default()).await, ["CBeebies", "Nick Jr"]);
    let groups = setup.live.groups_for(&kid).await.unwrap();
    assert_eq!(groups.items.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Kids"]);
    let film = setup.names(&everyone(), &Filter { q: Some("Film".into()), ..Filter::default() }).await;
    assert_eq!(film, ["Film4"]);
    assert!(setup.names(&kid, &Filter { q: Some("Film".into()), ..Filter::default() }).await.is_empty());
    let page = setup.live.guide_for(&kid, &Filter::default(), None, 100, 0, 3_600_000).await.unwrap();
    assert_eq!(page.total, 2, "the guide too");
    let film_id = setup
        .live
        .channels_for(&everyone(), &Filter { q: Some("Film".into()), ..Filter::default() }, None, 1)
        .await
        .unwrap()
        .items[0]
        .id;
    assert!(!setup.live.sees_channel(&kid, film_id).await.unwrap());
    let none = Seeing { profile: Uuid::from_u128(3), groups: Some(Vec::new()) };
    assert!(setup.names(&none, &Filter::default()).await.is_empty());
}

#[tokio::test]
async fn a_lineup_that_comes_back_empty_keeps_its_channels_offline() {
    let setup = setup().await;
    setup.serve("a", &[("Dave", Some("dave.uk"), "Entertainment"), ("Yesterday", None, "Entertainment")]);
    let a = setup.add("a").await;
    setup.live.refresh(a).await.unwrap();
    let before = setup.channel("Dave").await;

    setup.serve("a", &[]);
    setup.live.refresh(a).await.unwrap();
    let channels = setup.live.channels_for(&everyone(), &Filter::default(), None, 10).await.unwrap();
    assert_eq!(channels.items.len(), 2, "kept, not missing");
    assert!(channels.items.iter().all(|c| c.offline), "offline until they're back");

    setup.serve("a", &[("Dave", Some("dave.uk"), "Entertainment"), ("Yesterday", None, "Entertainment")]);
    setup.live.refresh(a).await.unwrap();
    let channels = setup.live.channels_for(&everyone(), &Filter::default(), None, 10).await.unwrap();
    assert!(channels.items.iter().all(|c| !c.offline), "back");
    assert_eq!(setup.channel("Dave").await.id, before.id, "the same channel");
}

#[tokio::test]
async fn a_channel_hidden_or_added_is_known_at_once() {
    let setup = setup().await;
    setup.serve("a", &[("Dave", Some("dave.uk"), "Entertainment")]);
    let a = setup.add("a").await;
    setup.live.refresh(a).await.unwrap();
    let dave = setup.channel("Dave").await.id;
    assert!(setup.live.is_channel(dave).await.unwrap());
    assert!(!setup.live.is_channel(Uuid::from_u128(7)).await.unwrap());

    // Held in memory, but forgotten by each change to the channels.
    setup.live.bulk(&[dave], Some(true), None).await.unwrap();
    assert!(!setup.live.is_channel(dave).await.unwrap(), "hidden");
    setup.serve("a", &[("Dave", Some("dave.uk"), "Entertainment"), ("Yesterday", None, "Entertainment")]);
    setup.live.refresh(a).await.unwrap();
    let yesterday = setup.channel("Yesterday").await.id;
    assert!(setup.live.is_channel(yesterday).await.unwrap(), "added");
}

/// A provider's address, and requests for each path: its playlist's logos
/// are `/missing.png` (none) and `/text.png` (not a picture).
#[derive(Clone)]
struct Counted {
    base: String,
    hits: Arc<Mutex<std::collections::HashMap<String, usize>>>,
}

async fn counted(State(counted): State<Counted>, Path(name): Path<String>) -> axum::response::Response {
    use axum::response::IntoResponse;
    *counted.hits.lock().unwrap().entry(name.clone()).or_default() += 1;
    let base = &counted.base;
    match name.as_str() {
        "list.m3u" => format!(
            "#EXTM3U\n#EXTINF:-1 tvg-logo=\"{base}/missing.png\" group-title=\"News\",News 24\n{base}/s/1.ts\n\
             #EXTINF:-1 tvg-logo=\"{base}/text.png\" group-title=\"News\",News 25\n{base}/s/2.ts\n"
        )
        .into_response(),
        "text.png" => "not a picture".into_response(),
        _ => axum::http::StatusCode::NOT_FOUND.into_response(),
    }
}

#[tokio::test]
async fn a_logo_that_cant_be_fetched_isnt_asked_for_again_at_once() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = Counted { base: base.clone(), hits: Arc::default() };
    let app = Router::new().route("/{name}", get(counted)).with_state(served.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let mut registry = Registry::new();
    registry.register(Arc::new(live_m3u::M3u)).unwrap();
    let connections = Connections::new(
        Context::system(),
        db.clone(),
        registry,
        SecretKey::derive(&[3; 32]),
        dir.path().join("cache"),
    );
    let blobs = metadata::Blobs::new(dir.path().join("blobs"));
    let live = Live::with(Context::system(), db, connections.clone(), Some(blobs), Vec::new());
    let m3u = connections.registry().get("m3u").unwrap().clone();
    let settings = serde_json::json!({ "address": format!("{base}/list.m3u") });
    let info = connections.store().create(m3u.as_ref(), "a", &[Role::LiveProvider], settings).await.unwrap();
    connections.open(info.id).await.unwrap();
    live.adopt().await.unwrap();
    live.refresh(info.id).await.unwrap();
    let page = live.channels_for(&everyone(), &Filter::default(), None, 10).await.unwrap();
    assert_eq!(page.items.len(), 2);

    for channel in &page.items {
        for _ in 0..3 {
            assert!(live.logo(channel.id).await.unwrap().is_none());
        }
    }
    let hits = served.hits.lock().unwrap();
    assert_eq!(hits.get("missing.png"), Some(&1), "a 404 is remembered");
    assert_eq!(hits.get("text.png"), Some(&1), "so is what isn't a picture");
}
