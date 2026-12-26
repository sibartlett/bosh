//! Live TV's rules against M3U playlists served locally: feeds merged into
//! channels across providers and refreshes, choices by hand that survive
//! them, a large lineup chosen from and paged, a profile limited to its
//! groups, and refreshes that fail tried again later each time.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use context::{Context, ManualClock, SystemRandom};
use live::{EditorFilter, Filter, Live, Seeing, State as ChannelState};
use uuid::Uuid;

use crate::common::{Home, connect, serve, until_it_writes};
use integrations::Role;

/// Playlists by name, served as `/{name}.m3u`; one not there isn't found.
/// `/guide.xml`, a guide that never opens, counts how often it's asked for.
#[derive(Clone, Default)]
struct Lists(Arc<Mutex<std::collections::HashMap<String, String>>>, Arc<AtomicUsize>, Gate);

/// `/gated/guide.xml`, a guide that opens once it's let: `asked` for, it
/// waits to be `opened`.
#[derive(Clone, Default)]
struct Gate {
    asked: Arc<tokio::sync::Notify>,
    opened: Arc<tokio::sync::Notify>,
}

async fn gated(State(lists): State<Lists>) -> ([(&'static str, &'static str); 1], &'static str) {
    lists.2.asked.notify_one();
    lists.2.opened.notified().await;
    let guide = r#"<tv><channel id="dave"><display-name>Dave</display-name></channel></tv>"#;
    ([("content-type", "application/xml")], guide)
}

async fn list(State(lists): State<Lists>, Path(name): Path<String>) -> Result<String, StatusCode> {
    let name = name.trim_end_matches(".m3u");
    lists.0.lock().unwrap().get(name).cloned().ok_or(StatusCode::NOT_FOUND)
}

async fn no_guide(State(lists): State<Lists>) -> StatusCode {
    lists.1.fetch_add(1, Ordering::SeqCst);
    StatusCode::NOT_FOUND
}

struct Setup {
    home: Home,
    live: Live,
    lists: Lists,
    base: String,
    clock: Arc<ManualClock>,
}

async fn setup() -> Setup {
    let lists = Lists::default();
    let base = serve(|_| {
        Router::new()
            .route("/guide.xml", get(no_guide))
            .route("/moved/guide.xml", get(no_guide))
            .route("/gated/guide.xml", get(gated))
            .route("/xmltv.php", get(no_guide))
            .route("/{name}", get(list))
            .with_state(lists.clone())
    })
    .await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_800_000_000));
    let context = Context::new(clock.clone(), Arc::new(SystemRandom));
    let home = Home::new(context.clone(), vec![Arc::new(live_m3u::M3u), Arc::new(live_xmltv::Xmltv)]).await;
    let live = Live::new(context, home.db.clone(), home.connections.clone());
    Setup { home, live, lists, base, clock }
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

    fn serve_text(&self, name: &str, text: String) {
        self.lists.0.lock().unwrap().insert(name.into(), text);
    }

    fn stop_serving(&self, name: &str) {
        self.lists.0.lock().unwrap().remove(name);
    }

    fn guide_asked(&self) -> usize {
        self.lists.1.load(Ordering::SeqCst)
    }

    async fn group_names(&self) -> Vec<String> {
        self.live.groups_for(&everyone()).await.unwrap().items.into_iter().map(|g| g.name).collect()
    }

    async fn add(&self, name: &str) -> Uuid {
        let id = connect(&self.live, "m3u", name, &format!("{}/{name}.m3u", self.base)).await;
        assert_eq!(self.live.adopt().await.unwrap(), [id]);
        id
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
async fn channel_names_are_cleaned_of_a_country_prefix() {
    let setup = setup().await;
    setup.serve(
        "a",
        &[
            ("CA| A&E HD", Some("ae.ca"), "CA| ENGLISH"),
            ("CA| ABC EAST HD", Some("abc.ca"), "CA| ENGLISH"),
            ("CA| ABC WEST HD", Some("abc.ca"), "CA| ENGLISH"),
            ("CA| BBC 1 HD", None, "CA| ENGLISH"),
            ("UK| BBC 1 HD", None, "UK| GENERAL"),
            ("UK| ITV", Some("itv.uk"), "UK| GENERAL"),
            ("UK| ITV +1", Some("itv.uk"), "UK| GENERAL"),
            ("AMC HD", None, "Movies"),
            ("BBC: Earth", None, "Movies"),
            ("NFL: RedZone", None, "Movies"),
        ],
    );
    setup.serve("b", &[("UK| ITV FHD", Some("ITV.uk"), "UK| GENERAL")]);
    let (a, b) = (setup.add("a").await, setup.add("b").await);
    setup.live.refresh(a).await.unwrap();
    setup.live.refresh(b).await.unwrap();

    let page = setup.live.channels_for(&everyone(), &Filter::default(), None, 100).await.unwrap();
    let seen: Vec<(&str, Option<&str>, bool)> =
        page.items.iter().map(|c| (c.name.as_str(), c.region.as_deref(), c.twin)).collect();
    assert_eq!(
        seen,
        [
            ("A&E HD", Some("CA"), false),
            ("ABC EAST HD", Some("CA"), false),
            ("ABC WEST HD", Some("CA"), false),
            ("BBC 1 HD", Some("CA"), true),
            ("BBC 1 HD", Some("UK"), true),
            ("ITV", Some("UK"), false),
            ("ITV +1", Some("UK"), false),
            ("AMC HD", None, false),
            ("BBC: Earth", None, false),
            ("NFL: RedZone", None, false),
        ],
        "cleaned of a country only, the region kept, and twins told apart"
    );

    // Matching reads the provider's names as before: East and West and a
    // +1 stay apart, the other provider's ITV merges, and the feeds keep
    // their names.
    let channels = setup.channels().await;
    let feeds_of = |name: &str| channels.iter().find(|(n, _)| n == name).map(|(_, f)| f.clone()).unwrap();
    assert_eq!(feeds_of("ITV"), ["UK| ITV", "UK| ITV FHD"]);
    assert_eq!(feeds_of("ITV +1"), ["UK| ITV +1"]);
    assert_eq!(feeds_of("ABC EAST HD"), ["CA| ABC EAST HD"]);

    // Found by the provider's name or the cleaned one.
    let found = |q: &str| Filter { q: Some(q.into()), ..Filter::default() };
    assert_eq!(setup.names(&everyone(), &found("CA| ABC")).await, ["ABC EAST HD", "ABC WEST HD"]);
    assert_eq!(setup.names(&everyone(), &found("abc")).await, ["ABC EAST HD", "ABC WEST HD"]);
    assert_eq!(setup.names(&everyone(), &found("uk| bbc")).await, ["BBC 1 HD"]);
    assert_eq!(setup.names(&everyone(), &found("BBC 1")).await, ["BBC 1 HD", "BBC 1 HD"]);

    // The editor's rows say the region too; the player reads one row by id.
    let page = setup
        .live
        .lineup(&EditorFilter { q: Some("bbc 1".into()), ..EditorFilter::default() }, None, 10)
        .await
        .unwrap();
    let editor: Vec<(&str, Option<&str>, bool)> =
        page.items.iter().map(|c| (c.name.as_str(), c.region.as_deref(), c.twin)).collect();
    assert_eq!(editor, [("BBC 1 HD", Some("CA"), true), ("BBC 1 HD", Some("UK"), true)]);
    let uk = page.items[1].id;
    let one = Filter { channel: Some(uk), q: Some("BBC 1 HD".into()), ..Filter::default() };
    let page = setup.live.channels_for(&everyone(), &one, None, 20).await.unwrap();
    assert_eq!((page.total, page.items[0].id), (1, uk));

    // Apps show no region of their own: a twin's is said after its name.
    let query = live::AppChannelQuery { limit: 100, search: Some("bbc 1".into()), ..Default::default() };
    let apps: Vec<String> =
        setup.live.app_channels(&everyone(), &query).await.unwrap().items.into_iter().map(|c| c.name).collect();
    assert_eq!(apps, ["BBC 1 HD (CA)", "BBC 1 HD (UK)"]);
    let query = live::AppChannelQuery { limit: 100, search: Some("a&e".into()), ..Default::default() };
    let apps = setup.live.app_channels(&everyone(), &query).await.unwrap().items;
    assert_eq!(apps[0].name, "A&E HD", "no twin, no region");

    // An administrator's name is kept as it is, prefix and all.
    let ae = setup.channel("A&E HD").await;
    let renamed = live::ChannelChange { name: Some("CA| A&E".into()), ..Default::default() };
    setup.live.change_channel(ae.id, renamed).await.unwrap();
    let page = setup.live.channels_for(&everyone(), &found("A&E"), None, 10).await.unwrap();
    assert_eq!(page.items[0].name, "CA| A&E");
    assert_eq!(page.items[0].region, None);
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
async fn the_editor_finds_channels_with_no_region() {
    let setup = setup().await;
    setup.serve(
        "a",
        &[
            ("BBC One", Some("bbc1"), "UK| General"),
            ("Das Erste", Some("ard"), "DE| General"),
            ("Local News", Some("local"), "News"),
            ("Loose Feed", Some("loose"), ""),
        ],
    );
    let a = setup.add("a").await;
    setup.live.refresh(a).await.unwrap();
    let names = |page: live::EditorPage| {
        let mut names: Vec<_> = page.items.into_iter().map(|c| c.name).collect();
        names.sort();
        names
    };
    let none = EditorFilter { no_region: true, ..EditorFilter::default() };
    let page = setup.live.lineup(&none, None, 10).await.unwrap();
    assert_eq!(page.counts.all, 2, "the counts follow the filter");
    assert_eq!(names(page), ["Local News", "Loose Feed"], "the group without a region, and no group");
    let uk = EditorFilter { region: Some("UK".into()), ..EditorFilter::default() };
    assert_eq!(names(setup.live.lineup(&uk, None, 10).await.unwrap()), ["BBC One"]);
    assert_eq!(setup.live.matching(&none).await.unwrap().len(), 2, "all matching, for a bulk change");
    let both = EditorFilter { no_region: true, region: Some("UK".into()), ..EditorFilter::default() };
    assert!(setup.live.lineup(&both, None, 10).await.is_err(), "a region and no region are refused together");
}

/// A playlist entry with a number: name, `tvg-id`, number, group.
fn numbered(base: &str, entries: &[(&str, &str, &str, &str)]) -> String {
    let mut text = String::from("#EXTM3U\n");
    for (name, id, number, group) in entries {
        let key: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
        let _ = writeln!(
            text,
            "#EXTINF:-1 tvg-id=\"{id}\" tvg-chno=\"{number}\" group-title=\"{group}\",{name}\n{base}/s/{key}.ts"
        );
    }
    text
}

#[tokio::test]
async fn the_editor_filters_by_each_part_and_counts_each_state() {
    let setup = setup().await;
    setup.serve_text(
        "a",
        numbered(
            &setup.base,
            &[
                ("BBC One", "bbc1", "1", "UK| General"),
                ("BBC Two", "bbc2", "2", "UK| General"),
                ("Sky News", "sky", "17", "UK| News"),
                ("TF1", "tf1", "7", "FR| FRANCE FHD"),
                ("France 2", "fr2", "70", "FR| FRANCE FHD"),
                ("Arte", "arte", "3", "FR| Culture"),
                ("Local", "local", "5", "News"),
                ("Loose", "loose", "6", ""),
            ],
        ),
    );
    setup.serve_text(
        "b",
        numbered(
            &setup.base,
            &[
                ("BBC One HD", "bbc1", "1", "UK| General"),
                ("TF1 FHD", "tf1", "7", "FR| FRANCE FHD"),
                ("B Only", "bonly", "8", "FR| FRANCE FHD"),
            ],
        ),
    );
    let (a, b) = (setup.add("a").await, setup.add("b").await);
    setup.live.refresh(a).await.unwrap();
    setup.live.refresh(b).await.unwrap();
    let groups = setup.live.groups().await.unwrap();
    let group = |name: &str, region: Option<&str>| {
        groups.iter().find(|g| g.name == name && g.region.as_deref() == region).unwrap().id
    };
    let (france, news) = (group("FRANCE FHD", Some("FR")), group("News", None));
    let names = |page: live::EditorPage| {
        let mut names: Vec<String> = page.items.into_iter().map(|c| c.name).collect();
        names.sort();
        names
    };
    let find = async |filter: EditorFilter| names(setup.live.lineup(&filter, None, 100).await.unwrap());
    let region = |r: &str| Some(r.to_owned());
    let q = |q: &str| Some(q.to_owned());

    // By region and group.
    assert_eq!(
        find(EditorFilter { region: region("FR"), ..Default::default() }).await,
        ["Arte", "B Only", "France 2", "TF1"]
    );
    let fr_fhd = ["B Only", "France 2", "TF1"];
    assert_eq!(find(EditorFilter { region: region("FR"), group: Some(france), ..Default::default() }).await, fr_fhd);
    assert_eq!(find(EditorFilter { group: Some(france), ..Default::default() }).await, fr_fhd, "a group alone");
    assert!(
        find(EditorFilter { region: region("UK"), group: Some(france), ..Default::default() }).await.is_empty(),
        "a group of another region"
    );
    assert!(find(EditorFilter { no_region: true, group: Some(france), ..Default::default() }).await.is_empty());
    assert_eq!(find(EditorFilter { no_region: true, ..Default::default() }).await, ["Local", "Loose"]);
    assert_eq!(
        find(EditorFilter { no_region: true, group: Some(news), ..Default::default() }).await,
        ["Local"],
        "no region and a group: not the channels with no group"
    );

    // By provider: the channels with one of its feeds.
    assert_eq!(find(EditorFilter { provider: Some(b), ..Default::default() }).await, ["B Only", "BBC One", "TF1"]);
    assert_eq!(
        find(EditorFilter { provider: Some(b), region: region("FR"), ..Default::default() }).await,
        ["B Only", "TF1"]
    );
    assert_eq!(find(EditorFilter { provider: Some(b), q: q("bbc"), ..Default::default() }).await, ["BBC One"]);

    // By name, in any case, or by number, exactly.
    assert_eq!(find(EditorFilter { q: q("bbc"), ..Default::default() }).await, ["BBC One", "BBC Two"]);
    assert_eq!(find(EditorFilter { q: q("7"), ..Default::default() }).await, ["TF1"], "number 7, not 17 or 70");
    assert_eq!(find(EditorFilter { q: q("70"), ..Default::default() }).await, ["France 2"]);
    assert_eq!(find(EditorFilter { q: q(" 17 "), ..Default::default() }).await, ["Sky News"], "trimmed");
    assert_eq!(find(EditorFilter { q: q("2"), ..Default::default() }).await, ["BBC Two", "France 2"], "number or name");
    assert!(find(EditorFilter { q: q("%"), ..Default::default() }).await.is_empty(), "% is only itself");
    assert_eq!(find(EditorFilter { q: q("TF1"), region: region("FR"), ..Default::default() }).await, ["TF1"]);

    // States: three hidden by hand, and B Only's provider gone quiet: B
    // Only is offline, which isn't hidden.
    let hide: Vec<Uuid> =
        [setup.channel("Arte").await.id, setup.channel("Sky News").await.id, setup.channel("B Only").await.id].into();
    setup.live.bulk(&hide, Some(true), None).await.unwrap();
    setup.serve_text("b", String::from("#EXTM3U\n"));
    setup.live.refresh(b).await.unwrap();
    let every = setup.live.lineup(&EditorFilter::default(), None, 100).await.unwrap();
    assert_eq!(every.counts.all, 9);
    let is = |state: ChannelState, c: &live::EditorChannel| match state {
        ChannelState::Shown => c.shown,
        ChannelState::Hidden => !c.shown && !c.offline,
        ChannelState::NoGuide => c.guide.is_none(),
        ChannelState::Offline => c.offline,
    };
    for state in [ChannelState::Shown, ChannelState::Hidden, ChannelState::NoGuide, ChannelState::Offline] {
        let page =
            setup.live.lineup(&EditorFilter { state: Some(state), ..Default::default() }, None, 100).await.unwrap();
        let mut expected: Vec<String> = every.items.iter().filter(|c| is(state, c)).map(|c| c.name.clone()).collect();
        expected.sort();
        assert_eq!(page.total, i64::try_from(expected.len()).unwrap(), "{state:?}: its total");
        assert_eq!(names(page.clone()), expected, "{state:?}");
        assert_eq!(page.counts.all, 9, "{state:?}: the counts aren't narrowed by the state");
        let count = match state {
            ChannelState::Shown => every.counts.shown,
            ChannelState::Hidden => every.counts.hidden,
            ChannelState::NoGuide => every.counts.no_guide,
            ChannelState::Offline => every.counts.offline,
        };
        assert_eq!(count, page.total, "{state:?}: its count");
    }
    let hidden = EditorFilter { state: Some(ChannelState::Hidden), ..Default::default() };
    assert_eq!(find(hidden).await, ["Arte", "Sky News"]);
    let offline = EditorFilter { state: Some(ChannelState::Offline), ..Default::default() };
    assert_eq!(find(offline).await, ["B Only"]);
    assert!(!setup.channel("B Only").await.shown);
    let fr = setup.live.lineup(&EditorFilter { region: region("FR"), ..Default::default() }, None, 1).await.unwrap();
    assert_eq!((fr.counts.all, fr.counts.hidden, fr.counts.offline), (4, 1, 1), "the counts follow the filter");
    let fr_hidden = EditorFilter { region: region("FR"), state: Some(ChannelState::Hidden), ..Default::default() };
    assert_eq!(find(fr_hidden).await, ["Arte"]);
    let quiet = EditorFilter { provider: Some(b), ..Default::default() };
    let page = setup.live.lineup(&quiet, None, 100).await.unwrap();
    assert_eq!((page.counts.all, page.counts.offline), (3, 1), "a provider's channels, its feeds missing");

    // Paged two at a time, each way of reading them gives the lineup's
    // order, as one page and as all matching do.
    for filter in [
        EditorFilter::default(),
        EditorFilter { state: Some(ChannelState::Shown), ..Default::default() },
        EditorFilter { state: Some(ChannelState::Hidden), q: q("e"), ..Default::default() },
        EditorFilter { state: Some(ChannelState::NoGuide), ..Default::default() },
        EditorFilter { region: region("FR"), ..Default::default() },
        EditorFilter { no_region: true, ..Default::default() },
        EditorFilter { provider: Some(a), ..Default::default() },
        EditorFilter { q: q("b"), ..Default::default() },
    ] {
        let whole: Vec<Uuid> =
            setup.live.lineup(&filter, None, 100).await.unwrap().items.into_iter().map(|c| c.id).collect();
        let every_order: Vec<Uuid> = every.items.iter().map(|c| c.id).filter(|id| whole.contains(id)).collect();
        assert_eq!(whole, every_order, "{filter:?}: in the lineup's order");
        let mut paged = Vec::new();
        let mut cursor = None;
        loop {
            let page = setup.live.lineup(&filter, cursor.as_deref(), 2).await.unwrap();
            assert_eq!(page.total, i64::try_from(whole.len()).unwrap());
            paged.extend(page.items.into_iter().map(|c| c.id));
            match page.next {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        assert_eq!(paged, whole, "{filter:?}: paged");
        assert_eq!(setup.live.matching(&filter).await.unwrap(), whole, "{filter:?}: all matching");
    }
}

#[tokio::test]
async fn a_large_lineup_is_chosen_from_and_paged() {
    let setup = setup().await;
    // Some 950 groups of 15 regions (their adult and radio ones are shared),
    // and enough channels in them to be large (2,000) and to be stored in
    // several batches (of 1,000).
    const EACH: i64 = 3;
    const ALL: i64 = 1_000 * EACH;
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
        for c in 0..EACH {
            names.push((format!("{region} Channel {g}-{c}"), format!("c{g}-{c}"), group.clone()));
        }
    }
    let entries: Vec<Entry> = names.iter().map(|(n, i, g)| (n.as_str(), Some(i.as_str()), g.as_str())).collect();
    setup.serve("world", &entries);
    let world = setup.add("world").await;
    let refreshed = setup.live.refresh(world).await.unwrap();
    assert_eq!((i64::try_from(refreshed.feeds).unwrap(), refreshed.large), (ALL, true));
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

    let shown = i64::try_from(suggested.len()).unwrap() * EACH;
    let mut cursor = None;
    let mut seen = 0;
    loop {
        let page = setup.live.channels_for(&everyone(), &Filter::default(), cursor.as_deref(), 12).await.unwrap();
        assert_eq!(page.total, shown, "each page says how many in all");
        assert!(page.items.len() <= 12);
        seen += page.items.len();
        match page.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(i64::try_from(seen).unwrap(), shown);
    let all = setup.live.lineup(&EditorFilter::default(), None, 100).await.unwrap();
    assert_eq!(all.counts.all, ALL, "the editor sees every channel");
    assert_eq!(all.counts.hidden, ALL - shown, "what isn't chosen is hidden, and kept");
    let hidden = EditorFilter { state: Some(ChannelState::Hidden), region: Some("US".into()), ..Default::default() };
    assert_eq!(setup.live.lineup(&hidden, None, 10).await.unwrap().total, 67 * EACH, "filtered by region and state");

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
    let hits: Arc<Mutex<std::collections::HashMap<String, usize>>> = Arc::default();
    let base = serve(|base| {
        let served = Counted { base: base.to_owned(), hits: hits.clone() };
        Router::new().route("/{name}", get(counted)).with_state(served)
    })
    .await;
    let home = Home::new(Context::system(), vec![Arc::new(live_m3u::M3u)]).await;
    let blobs = metadata::Blobs::new(home.dir.path().join("blobs"));
    let live = Live::with(Context::system(), home.db.clone(), home.connections.clone(), Some(blobs), Vec::new());
    let provider = connect(&live, "m3u", "a", &format!("{base}/list.m3u")).await;
    live.adopt().await.unwrap();
    live.refresh(provider).await.unwrap();
    let page = live.channels_for(&everyone(), &Filter::default(), None, 10).await.unwrap();
    assert_eq!(page.items.len(), 2);

    for channel in &page.items {
        for _ in 0..3 {
            assert!(live.logo(channel.id).await.unwrap().is_none());
        }
    }
    let hits = hits.lock().unwrap();
    assert_eq!(hits.get("missing.png"), Some(&1), "a 404 is remembered");
    assert_eq!(hits.get("text.png"), Some(&1), "so is what isn't a picture");
}

/// A logo `color` drawn on a see-through PNG.
fn logo_png(color: [u8; 3]) -> Vec<u8> {
    use image::ImageEncoder as _;
    let (w, h) = (40_u32, 24_u32);
    let mut pixels = vec![0_u8; (w * h * 4) as usize];
    for y in 6..18 {
        for x in 5..35 {
            let at = ((y * w + x) * 4) as usize;
            pixels[at..at + 4].copy_from_slice(&[color[0], color[1], color[2], 255]);
        }
    }
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out).write_image(&pixels, w, h, image::ExtendedColorType::Rgba8).unwrap();
    out
}

async fn plated(State(base): State<String>, Path(name): Path<String>) -> axum::response::Response {
    use axum::response::IntoResponse;
    match name.as_str() {
        "list.m3u" => format!(
            "#EXTM3U\n#EXTINF:-1 tvg-logo=\"{base}/white.png\" group-title=\"News\",White\n{base}/s/1.ts\n\
             #EXTINF:-1 tvg-logo=\"{base}/ink.png\" group-title=\"News\",Ink\n{base}/s/2.ts\n"
        )
        .into_response(),
        "white.png" => logo_png([255, 255, 255]).into_response(),
        "ink.png" => logo_png([10, 10, 10]).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[tokio::test]
async fn a_logos_plate_is_read_after_its_fetched_and_when_next_asked_for() {
    let base = serve(|base| Router::new().route("/{name}", get(plated)).with_state(base.to_owned())).await;
    let home = Home::new(Context::system(), vec![Arc::new(live_m3u::M3u)]).await;
    let db = home.db.clone();
    let blobs = metadata::Blobs::new(home.dir.path().join("blobs"));
    let live = Live::with(Context::system(), db.clone(), home.connections.clone(), Some(blobs), Vec::new());
    let provider = connect(&live, "m3u", "a", &format!("{base}/list.m3u")).await;
    live.adopt().await.unwrap();
    live.refresh(provider).await.unwrap();
    let plates = async || {
        let page = live.channels_for(&everyone(), &Filter::default(), None, 10).await.unwrap();
        page.items.iter().map(|c| (c.name.clone(), c.logo_plate)).collect::<std::collections::BTreeMap<_, _>>()
    };
    assert!(plates().await.values().all(Option::is_none), "none until fetched");

    // Read after the logo's sent, so a moment later.
    let settled = async || {
        for _ in 0..200 {
            let read = plates().await;
            if read.values().all(Option::is_some) {
                return read;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the plates weren't read: {:?}", plates().await);
    };
    let page = live.channels_for(&everyone(), &Filter::default(), None, 10).await.unwrap();
    for channel in &page.items {
        assert!(live.logo(channel.id).await.unwrap().is_some());
    }
    let read = settled().await;
    assert_eq!(read["White"], Some(live::LogoPlate::Dark));
    assert_eq!(read["Ink"], Some(live::LogoPlate::Light));

    let forget = async || {
        let mut tx = db.write().await.unwrap();
        sqlx::query("UPDATE live_channels SET logo_plate = NULL").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    // Kept without one: read when next asked for, from the copy kept.
    forget().await;
    for channel in &page.items {
        assert!(live.logo(channel.id).await.unwrap().is_some());
    }
    assert_eq!(settled().await, read);
}

#[tokio::test]
async fn a_choice_starts_with_the_servers_country_however_its_groups_write_it() {
    let setup = setup().await;
    // Large: more than 100 groups. Two countries, each written both ways, and capitals that are neither's.
    let mut names = Vec::new();
    for (prefix, groups) in [("CAN", 40), ("CA", 30), ("USA", 40), ("CAR", 1)] {
        names.extend((0..groups).map(|g| (format!("{prefix}| Channel {g}"), format!("{prefix}| Group {g}"))));
    }
    names.push(("Shop".into(), "CAN| Shopping".into()));
    let entries: Vec<Entry> = names.iter().map(|(n, g)| (n.as_str(), None, g.as_str())).collect();
    setup.serve("world", &entries);
    let world = setup.add("world").await;
    assert!(setup.live.refresh(world).await.unwrap().large);
    for (country, expected) in [("CA", vec![("CA", 70)]), ("US", vec![("USA", 40)])] {
        let choice = setup.live.choice(world, Some(country)).await.unwrap();
        let suggested: Vec<(&str, usize)> = choice
            .iter()
            .map(|r| (r.region.as_deref().unwrap(), r.groups.iter().filter(|g| g.suggested).count()))
            .filter(|(_, groups)| *groups > 0)
            .collect();
        assert_eq!(suggested, expected, "a server in {country}");
    }
}

#[tokio::test]
async fn a_country_written_two_ways_is_one_region() {
    let setup = setup().await;
    setup.serve(
        "world",
        &[
            ("Ice", None, "CAN| Sport"),
            ("Maple", None, "CA| News"),
            ("Puck", None, "CA| Sport"),
            ("Dales", None, "UK| News"),
            ("Moor", None, "GBR| Sport"),
            // SD and TV may be a quality or a word: never Sudan's or Tuvalu's.
            ("Nile", None, "SDN| News"),
            ("Old", None, "SD| Movies"),
            // Capitals that are no country's.
            ("Souk", None, "ARA| News"),
            ("Local", None, "Local"),
        ],
    );
    let world = setup.add("world").await;
    setup.live.refresh(world).await.unwrap();
    let choice = setup.live.choice(world, None).await.unwrap();
    let rows: Vec<_> = choice.iter().map(|r| (r.region.as_deref(), r.groups.len(), r.channels)).collect();
    assert_eq!(
        rows,
        [
            (Some("CA"), 3, 3),
            (Some("UK"), 2, 2),
            (Some("SDN"), 1, 1),
            (Some("SD"), 1, 1),
            (Some("ARA"), 1, 1),
            (None, 1, 1)
        ]
    );
    // Each group as its own name writes it, so two of one name in a row are told apart.
    let canada: Vec<_> = choice[0].groups.iter().map(|g| (g.name.as_str(), g.region.as_deref())).collect();
    assert_eq!(canada, [("Sport", Some("CAN")), ("News", Some("CA")), ("Sport", Some("CA"))]);
    // So a server in Sudan starts with Sudan's, not what's in standard definition.
    let choice = setup.live.choice(world, Some("SD")).await.unwrap();
    let suggested = choice.iter().flat_map(|r| &r.groups).filter(|g| g.suggested);
    assert_eq!(suggested.map(|g| g.name.as_str()).collect::<Vec<_>>(), ["News"]);

    // Either way of writing it finds both's channels, and counts them.
    for (region, expected) in [
        ("CA", vec!["Ice", "Maple", "Puck"]),
        ("CAN", vec!["Ice", "Maple", "Puck"]),
        ("GB", vec!["Dales", "Moor"]),
        ("SDN", vec!["Nile"]),
        ("SD", vec!["Old"]),
        ("ARA", vec!["Souk"]),
    ] {
        let filter = EditorFilter { region: Some(region.into()), ..EditorFilter::default() };
        let page = setup.live.lineup(&filter, None, 10).await.unwrap();
        let mut names: Vec<_> = page.items.iter().map(|c| c.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, expected, "{region}");
        assert_eq!(page.counts.all, i64::try_from(expected.len()).unwrap(), "{region}");
    }
}

#[tokio::test]
async fn a_shared_group_left_out_of_a_large_choice_hides_only_that_providers_feeds() {
    let setup = setup().await;
    setup.serve(
        "small",
        &[
            ("Small Sport", Some("small-sport"), "Sport"),
            ("Sky Main", Some("sky.uk"), "Sport"),
            ("Small News", None, "News"),
            ("Small Sports", None, "Sports"),
        ],
    );
    // Large: more than 100 groups, Sport among them.
    let mut names: Vec<(String, String)> = (0..120).map(|g| (format!("Channel {g}"), format!("Group {g}"))).collect();
    names.push(("Big Sport".into(), "Sport".into()));
    let mut entries: Vec<Entry> = names.iter().map(|(n, g)| (n.as_str(), None, g.as_str())).collect();
    entries.insert(0, ("Sky Sports Main Event", Some("sky.uk"), "Sport"));
    entries.push(("Big Sports", None, "Sports"));
    setup.serve("big", &entries);
    let small = setup.add("small").await;
    setup.live.refresh(small).await.unwrap();
    let big = setup.add("big").await;
    assert!(setup.live.refresh(big).await.unwrap().large);

    let choice = setup.live.choice(big, None).await.unwrap();
    let groups: Vec<_> = choice.iter().flat_map(|r| r.groups.iter()).collect();
    let sport = groups.iter().find(|g| g.name == "Sport").unwrap().id;
    let first = groups.iter().find(|g| g.name == "Group 0").unwrap().id;
    setup.live.choose(big, &[first]).await.unwrap();
    setup.live.order_providers(&[big, small]).await.unwrap();

    let shown = setup.names(&everyone(), &Filter::default()).await;
    assert!(shown.contains(&"Small Sport".to_owned()), "the other provider's stays: {shown:?}");
    assert!(!shown.contains(&"Big Sport".to_owned()), "left out of the choice: {shown:?}");
    assert!(shown.contains(&"Channel 0".to_owned()));
    // A channel both list takes nothing from the feed left out: its name
    // is the other provider's, though the large one comes first.
    assert!(shown.contains(&"Sky Main".to_owned()), "{shown:?}");
    assert!(!shown.contains(&"Sky Sports Main Event".to_owned()));
    let choice = setup.live.choice(big, None).await.unwrap();
    let chosen = choice.iter().flat_map(|r| r.groups.iter()).find(|g| g.id == sport).unwrap().chosen;
    assert!(!chosen, "the choice says so");

    // A refresh keeps it left out; a group the other provider has that it
    // starts listing comes in left out too.
    entries.push(("Big News", None, "News"));
    setup.serve("big", &entries);
    setup.live.refresh(big).await.unwrap();
    let shown = setup.names(&everyone(), &Filter::default()).await;
    assert!(!shown.contains(&"Big Sport".to_owned()));
    assert!(!shown.contains(&"Big News".to_owned()), "chosen by no one: {shown:?}");
    assert!(shown.contains(&"Small News".to_owned()));
    // It's new, to look over, for the large provider only; the group it
    // already left out isn't.
    let groups = setup.live.groups().await.unwrap();
    let news = groups.iter().find(|g| g.name == "News").unwrap();
    assert!(news.is_new && !news.hidden, "flagged, and still shown for the other provider");
    assert!(!groups.iter().find(|g| g.id == sport).unwrap().is_new);
    assert_eq!(setup.live.provider(big).await.unwrap().new_groups, 1);
    assert_eq!(setup.live.provider(small).await.unwrap().new_groups, 0, "a small provider has none");
    // Looked over, it stays as it is: left out.
    setup.live.change_groups(&[news.id], None, true).await.unwrap();
    assert_eq!(setup.live.provider(big).await.unwrap().new_groups, 0);
    assert!(!setup.names(&everyone(), &Filter::default()).await.contains(&"Big News".to_owned()));

    // Merged by hand, a group keeps what the large provider chose in it.
    let groups = setup.live.groups().await.unwrap();
    let sports = groups.iter().find(|g| g.name == "Sports").unwrap().id;
    setup.live.merge_groups(&[sport, sports]).await.unwrap();
    let shown = setup.names(&everyone(), &Filter::default()).await;
    assert!(shown.contains(&"Small Sports".to_owned()) && !shown.contains(&"Big Sports".to_owned()), "{shown:?}");

    // A channel moved to another group by hand is shown.
    let moved = setup.channel("Big Sport").await;
    let first_group = setup.live.groups().await.unwrap().into_iter().find(|g| g.name == "Group 0").unwrap().id;
    let change = live::ChannelChange { group: Some(first_group), ..Default::default() };
    setup.live.change_channel(moved.id, change).await.unwrap();
    assert!(setup.names(&everyone(), &Filter::default()).await.contains(&"Big Sport".to_owned()));

    // A group it chose, merged into one it left out, stays in.
    setup.live.merge_groups(&[sport, first_group]).await.unwrap();
    assert!(setup.names(&everyone(), &Filter::default()).await.contains(&"Channel 0".to_owned()));

    // Shown by hand, it's shown for every provider.
    let change = live::GroupChange { hidden: Some(false), ..Default::default() };
    setup.live.change_group(sport, change).await.unwrap();
    assert!(setup.names(&everyone(), &Filter::default()).await.contains(&"Big Sport".to_owned()));
}

#[tokio::test]
async fn every_group_there_can_be_changes_at_once() {
    let setup = setup().await;
    setup.serve("a", &[("Dave", Some("dave"), "Entertainment")]);
    let a = setup.add("a").await;
    setup.live.refresh(a).await.unwrap();
    let group = setup.live.groups().await.unwrap()[0].id;
    let mut ids: Vec<Uuid> = (1..live::GROUPS_AT_MOST).map(|n| Uuid::from_u128(n as u128)).collect();
    ids.push(group);
    setup.live.change_groups(&ids, Some(true), false).await.unwrap();
    assert!(setup.live.groups().await.unwrap()[0].hidden, "one change, made whole");
    ids.push(Uuid::from_u128(u128::MAX));
    assert!(matches!(setup.live.change_groups(&ids, Some(false), false).await, Err(live::LiveError::Invalid { .. })));
}

#[tokio::test]
async fn a_playlists_guide_that_doesnt_open_is_tried_again_later_each_time() {
    let setup = setup().await;
    let base = &setup.base;
    setup.serve_text(
        "a",
        format!("#EXTM3U url-tvg=\"{base}/guide.xml\"\n#EXTINF:-1 tvg-id=\"dave\" group-title=\"E\",Dave\n{base}/s/dave.ts\n"),
    );
    let a = setup.add("a").await;
    setup.live.refresh(a).await.unwrap();
    let asked = setup.guide_asked();
    assert!(asked > 0, "tried at the first refresh");
    setup.live.refresh(a).await.unwrap();
    assert_eq!(setup.guide_asked(), asked, "not at the next at once");

    setup.clock.advance(Duration::from_secs(6 * 3600));
    setup.live.refresh(a).await.unwrap();
    let again = setup.guide_asked();
    assert!(again > asked, "tried again after 6 hours");
    setup.clock.advance(Duration::from_secs(6 * 3600));
    setup.live.refresh(a).await.unwrap();
    assert_eq!(setup.guide_asked(), again, "then after 12");
    setup.clock.advance(Duration::from_secs(6 * 3600));
    setup.live.refresh(a).await.unwrap();
    let third = setup.guide_asked();
    assert!(third > again);
    assert!(setup.live.guides().await.unwrap().is_empty(), "none that didn't open is kept");

    // Another token in its query is the same guide, and waits; a playlist
    // that names another guide has it tried at once.
    let naming = |guide: &str| {
        format!(
            "#EXTM3U url-tvg=\"{base}/{guide}\"\n#EXTINF:-1 tvg-id=\"dave\" group-title=\"E\",Dave\n{base}/s/dave.ts\n"
        )
    };
    setup.serve_text("a", naming("guide.xml?token=2"));
    setup.live.refresh(a).await.unwrap();
    assert_eq!(setup.guide_asked(), third, "the same guide");
    setup.serve_text("a", naming("moved/guide.xml"));
    setup.live.refresh(a).await.unwrap();
    let moved = setup.guide_asked();
    assert!(moved > third, "another guide");

    // An Xtream-style guide waits as any other, but is tried at once
    // when its playlist's connection changes, as new credentials do.
    setup.serve_text("a", naming("xmltv.php?username=u&password=p"));
    setup.live.refresh(a).await.unwrap();
    let xtream = setup.guide_asked();
    assert!(xtream > moved);
    setup.serve_text("a", naming("xmltv.php?username=u&password=new"));
    setup.live.refresh(a).await.unwrap();
    assert_eq!(setup.guide_asked(), xtream, "another query alone waits");
    setup.clock.advance(Duration::from_secs(1));
    let connections = setup.live.connections();
    let m3u = connections.registry().get("m3u").unwrap().clone();
    let address = serde_json::json!({ "address": format!("{base}/a.m3u") });
    connections.store().update(a, m3u.as_ref(), "a", &[Role::LiveProvider], address).await.unwrap();
    setup.live.refresh(a).await.unwrap();
    let changed = setup.guide_asked();
    assert!(changed > xtream, "tried at once after the change");
    // Counted afresh: the next try is 6 hours on, not a week.
    setup.live.refresh(a).await.unwrap();
    assert_eq!(setup.guide_asked(), changed);
    setup.clock.advance(Duration::from_secs(6 * 3600));
    setup.live.refresh(a).await.unwrap();
    assert!(setup.guide_asked() > changed, "6 hours on");
}

/// A playlist naming the guide at `/gated/guide.xml`, added and not read.
async fn with_a_gated_guide() -> (Setup, Uuid) {
    let setup = setup().await;
    let base = &setup.base;
    let text = format!(
        "#EXTM3U url-tvg=\"{base}/gated/guide.xml\"\n#EXTINF:-1 tvg-id=\"dave\" group-title=\"E\",Dave\n{base}/s/dave.ts\n"
    );
    setup.serve_text("a", text);
    let a = setup.add("a").await;
    (setup, a)
}

#[tokio::test]
async fn a_guide_added_just_before_its_provider_is_removed_goes_with_it() {
    let (setup, a) = with_a_gated_guide().await;
    setup.lists.2.opened.notify_one();
    setup.live.refresh(a).await.unwrap();
    let guide = setup.live.guides().await.unwrap()[0].id;
    // As it was before the guide was kept on it.
    let point = async |at: Option<Uuid>| {
        let mut tx = setup.home.db.write().await.unwrap();
        sqlx::query("UPDATE live_providers SET header_guide = ?1").bind(at).execute(&mut *tx).await.unwrap();
        tx
    };
    point(None).await.commit().await.unwrap();

    // Kept on it by the write the removal waits for: whatever the removal
    // read before it is out of date.
    let keeping = point(Some(guide)).await;
    let mut removing = std::pin::pin!(setup.live.remove_provider(a));
    until_it_writes(&setup.home.db, removing.as_mut()).await;
    keeping.commit().await.unwrap();
    removing.await.unwrap();
    assert!(setup.live.guides().await.unwrap().is_empty(), "no guide is left behind");
    assert!(setup.live.connections().store().list().await.unwrap().is_empty(), "nor its connection");
}

#[tokio::test]
async fn a_guide_that_opens_once_its_provider_is_removed_isnt_kept() {
    let (setup, a) = with_a_gated_guide().await;
    let refreshing = async {
        // What it says of a provider that's gone is its own affair.
        let _ = setup.live.refresh(a).await;
    };
    let removing = async {
        setup.lists.2.asked.notified().await;
        setup.live.remove_provider(a).await.unwrap();
        setup.lists.2.opened.notify_one();
    };
    tokio::join!(refreshing, removing);
    assert!(setup.live.guides().await.unwrap().is_empty(), "no guide is left behind");
    assert!(setup.live.connections().store().list().await.unwrap().is_empty(), "nor its connection");
}

#[tokio::test]
async fn a_lineup_that_fails_is_tried_again_later_each_time() {
    let setup = setup().await;
    setup.serve("a", &[("Dave", Some("dave"), "Entertainment")]);
    let a = setup.add("a").await;
    setup.live.refresh(a).await.unwrap();
    let hourly = live::ProviderChange { refresh_hours: Some(1), ..Default::default() };
    setup.live.change_provider(a, hourly).await.unwrap();
    setup.clock.advance(Duration::from_secs(3600));
    assert_eq!(setup.live.due().await.unwrap().0, [a], "due on its schedule");

    setup.stop_serving("a");
    assert!(setup.live.refresh(a).await.is_err());
    assert!(setup.live.due().await.unwrap().0.is_empty(), "not again at the next due check");
    setup.clock.advance(Duration::from_secs(15 * 60));
    assert_eq!(setup.live.due().await.unwrap().0, [a], "after 15 minutes");
    assert!(setup.live.refresh(a).await.is_err());
    setup.clock.advance(Duration::from_secs(15 * 60));
    assert!(setup.live.due().await.unwrap().0.is_empty(), "then after 30");
    setup.clock.advance(Duration::from_secs(15 * 60));
    assert_eq!(setup.live.due().await.unwrap().0, [a]);

    // Once it's read again, its schedule is its own.
    setup.serve("a", &[("Dave", Some("dave"), "Entertainment")]);
    setup.live.refresh(a).await.unwrap();
    setup.clock.advance(Duration::from_secs(3600));
    assert_eq!(setup.live.due().await.unwrap().0, [a]);
}

#[tokio::test]
async fn a_provider_sorted_a_to_z_sorts_its_groups_by_their_letters() {
    let setup = setup().await;
    setup.serve(
        "a",
        &[("Z1", None, "Zapping"), ("E1", None, "Émissions"), ("E2", None, "Enfants"), ("A1", None, "Ångström")],
    );
    let a = setup.add("a").await;
    setup.live.refresh(a).await.unwrap();
    let sorted = live::ProviderChange { sort_groups: Some(true), ..Default::default() };
    setup.live.change_provider(a, sorted).await.unwrap();
    assert_eq!(
        setup.group_names().await,
        ["Ångström", "Émissions", "Enfants", "Zapping"],
        "accents beside their letters"
    );
}

/// Two administrators saving Live TV's settings at once keep each other's
/// change: one that waited for the other's reads what it left.
#[tokio::test]
async fn settings_saved_at_once_keep_each_others_change() {
    let Setup { home, live, .. } = setup().await;
    let mut others = home.db.write().await.unwrap();
    let mine = tokio::spawn({
        let live = live.clone();
        async move { live.set_settings(live::SettingsChange { days_ahead: Some(3), ..Default::default() }).await }
    });
    while home.db.waiting_to_write() < 1 {
        tokio::task::yield_now().await;
    }
    sqlx::query(
        "UPDATE live_settings SET buffer_minutes = 9, buffer_megabytes = 512, recordings_folder = '/tv',
             jellyfin_channels = 'favorites_and_pins' WHERE id = 1",
    )
    .execute(&mut *others)
    .await
    .unwrap();
    others.commit().await.unwrap();
    let kept = live::Settings {
        days_ahead: 3,
        buffer_minutes: 9,
        buffer_megabytes: 512,
        jellyfin_channels: live::AppChannels::FavoritesAndPins,
        recordings_folder: "/tv".to_owned(),
        recordings_folder_set: true,
    };
    assert_eq!(mine.await.unwrap().unwrap(), kept);
    assert_eq!(live.settings().await.unwrap(), kept);
}
