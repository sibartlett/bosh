//! What Bosh sends its clients ([ops.md](../../../specs/ops.md#metrics)),
//! for Activity's network chart and its list of who Bosh is sending to:
//! each answer's body, counted as it goes out, by who asked for it and
//! whether that's at home or away (`network::home`, by the server's places).
//!
//! Who asked is the profile and device a request signed in as, which the
//! sign-in names in its request's [`Slot`] (the web client's session, a
//! Jellyfin app's token, a session's stream by its key), or else only the
//! address it came from (the web client's files, a sign-in page). Every
//! request the server takes goes through the API's counting layer, which
//! opens the slot ([`Traffic::open`]) and counts the body; the headers and
//! what TCP adds aren't counted, a few hundred bytes a request against the
//! media's megabytes.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use uuid::Uuid;

use crate::live::{Client as PlayClient, ClientKind};

/// The clients counted apart at most: addresses are anyone's to come from,
/// so past this the rest share one count, with no name or address.
pub const MAX_CLIENTS: usize = 512;
/// The clients past [`MAX_CLIENTS`] told apart at most in one tally, to
/// count them: past this, the count says this many.
pub const MAX_OTHERS_COUNTED: usize = 65_536;

/// The device a request came from, as Activity names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Device {
    pub kind: ClientKind,
    /// As the app or cast device names it; empty for a browser, which is
    /// named from `user_agent`.
    pub name: String,
    /// A Jellyfin app's device among its account's devices, whose name is
    /// read as it's shown.
    pub account_device: Option<Uuid>,
    /// A Jellyfin app's name and version ("Swiftfin 1.3").
    pub app: Option<String>,
    /// A browser's user agent, cut short.
    pub user_agent: Option<String>,
}

impl Device {
    /// The web client, in the browser `user_agent` says.
    pub fn browser(user_agent: Option<&str>) -> Self {
        Self::from(&PlayClient {
            kind: ClientKind::Browser,
            user_agent: user_agent.map(str::to_owned),
            ..PlayClient::default()
        })
    }
}

impl From<&PlayClient> for Device {
    fn from(client: &PlayClient) -> Self {
        let client = client.clone().bounded();
        // A browser's traffic is one client however it's named: its API
        // calls carry no name (auth.rs), its plays the one given it.
        let (name, account_device) = match client.kind {
            ClientKind::Browser => (String::new(), None),
            _ => (client.device, client.account_device),
        };
        Self { kind: client.kind, name, account_device, app: client.app, user_agent: client.user_agent }
    }
}

/// Who an answer went to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Client {
    /// The profile the request signed in as.
    pub profile: Option<Uuid>,
    pub device: Option<Device>,
    /// Where the request came from.
    pub address: Option<IpAddr>,
    pub path_home: Option<bool>,
}

/// Who a request signed in as, once its sign-in is read: opened for each
/// request, filled by the sign-in, read as the answer goes out.
#[derive(Debug, Default)]
pub struct Slot(Mutex<Option<(Uuid, Option<Device>)>>);

impl Slot {
    /// Names the request's profile and device. The first sign-in read
    /// names it; one that names a device fills it in where the first
    /// didn't (a Jellyfin app's token, then its session's stream).
    pub fn name(&self, profile: Uuid, device: impl FnOnce() -> Option<Device>) {
        let mut named = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match named.as_mut() {
            None => *named = Some((profile, device())),
            Some((first, missing @ None)) if *first == profile => *missing = device(),
            Some(_) => {}
        }
    }

    /// The profile and device it names so far.
    pub fn named(&self) -> Option<(Uuid, Option<Device>)> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

tokio::task_local! {
    /// The slot of the request being answered: opened by the counting
    /// layer around the whole request, so the sign-in deep inside names it
    /// without being handed it.
    static SLOT: Arc<Slot>;
}

/// Names the slot of the request being answered, when there is one (every
/// request the server takes; none in a test that calls a handler alone).
pub fn name(profile: Uuid, device: impl FnOnce() -> Option<Device>) {
    let _ = SLOT.try_with(|slot| slot.name(profile, device));
}

/// One answer's counters: its client's, and at home's or away's.
#[derive(Debug, Clone)]
pub struct Counter {
    client: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    /// For a client past the most counted apart: who it is, to count it
    /// among the others.
    other: Option<Other>,
}

/// A client counted with the others, as [`Others`] tells them apart.
#[derive(Debug, Clone)]
struct Other {
    /// Its hash.
    hash: u64,
    others: Arc<Others>,
    /// The tally it was last counted in, so it's counted once in each.
    noted: Arc<AtomicU64>,
}

impl Counter {
    /// Counts `bytes` sent.
    pub fn add(&self, bytes: u64) {
        self.client.fetch_add(bytes, Ordering::Relaxed);
        self.total.fetch_add(bytes, Ordering::Relaxed);
        if let Some(other) = &self.other {
            other.others.note(other);
        }
    }
}

/// The clients past the most counted apart, told apart by their hashes,
/// that were sent anything since the last tally.
#[derive(Debug, Default)]
struct Others {
    seen: Mutex<HashSet<u64>>,
    /// Raised at each tally.
    tally: AtomicU64,
}

impl Others {
    fn note(&self, other: &Other) {
        let tally = self.tally.load(Ordering::Relaxed);
        if other.noted.swap(tally, Ordering::Relaxed) == tally {
            return;
        }
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.len() < MAX_OTHERS_COUNTED {
            seen.insert(other.hash);
        }
    }

    /// How many were sent anything since the tally before; counting starts
    /// again.
    fn tally(&self) -> usize {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        self.tally.fetch_add(1, Ordering::Relaxed);
        let counted = seen.len();
        seen.clear();
        counted
    }
}

/// Everything sent since the start, at home and away, and by client.
#[derive(Debug, Default)]
pub struct Traffic {
    home: Arc<AtomicU64>,
    away: Arc<AtomicU64>,
    clients: Mutex<HashMap<Client, Arc<AtomicU64>>>,
    others: Arc<Others>,
    hasher: RandomState,
    /// The server's places, which tell home from away once set.
    places: OnceLock<places::Places>,
}

impl Traffic {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    /// Tells home from away by `places` from now on: the server's own
    /// networks count as home. Set once; a second is ignored.
    pub fn set_places(&self, places: places::Places) {
        let _ = self.places.set(places);
    }

    /// Bytes sent so far, at home and away.
    pub fn sent(&self) -> (u64, u64) {
        (self.home.load(Ordering::Relaxed), self.away.load(Ordering::Relaxed))
    }

    /// Runs `answer` with a slot of its own open, and returns what it
    /// answers with the slot's [`Counter`]: the sign-in it read, or else
    /// `address` alone.
    pub async fn open<T>(
        &self,
        address: Option<IpAddr>,
        path_home: Option<bool>,
        answer: impl Future<Output = T>,
    ) -> (T, Counter) {
        let slot = Arc::new(Slot::default());
        let answered = SLOT.scope(slot.clone(), answer).await;
        let (profile, device) = slot.named().unzip();
        (answered, self.counter(Client { profile, device: device.flatten(), address, path_home }))
    }

    /// The counter of `client`'s answers.
    pub fn counter(&self, client: Client) -> Counter {
        // An answer with no address (a test's) counts as at home.
        let home = crate::network::home(self.places.get(), client.path_home, client.address).unwrap_or(true);
        let total = if home { self.home.clone() } else { self.away.clone() };
        let mut clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
        // Clients with no sign-in take half the room at most, so that a
        // crowd of them can't leave the signed in nameless.
        let room = if client.profile.is_some() { MAX_CLIENTS } else { MAX_CLIENTS / 2 };
        // One nothing is known of has the shared count's own name: it's
        // counted among the others, as its line stands for them too.
        let nameless = client == Client::default();
        let (client, other) = if nameless || (clients.len() >= room && !clients.contains_key(&client)) {
            // Not a new tally's: noted at its first bytes.
            let other = Other {
                hash: self.hasher.hash_one(&client),
                others: self.others.clone(),
                noted: Arc::new(AtomicU64::new(u64::MAX)),
            };
            (Client::default(), Some(other))
        } else {
            (client, None)
        };
        Counter { client: clients.entry(client).or_default().clone(), total, other }
    }

    /// How many clients past the most counted apart (or with nothing known
    /// of them) were sent anything since this was asked before: those
    /// [`Client::default`]'s count is of.
    pub fn others(&self) -> usize {
        self.others.tally()
    }

    /// Each client's bytes so far. A client nothing is being sent to any
    /// more, whose count is still what `before` says (the totals a while
    /// ago), is forgotten.
    pub fn clients(&self, before: &HashMap<Client, u64>) -> HashMap<Client, u64> {
        let mut clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
        clients.retain(|client, count| {
            Arc::strong_count(count) > 1 || before.get(client) != Some(&count.load(Ordering::Relaxed))
        });
        clients.iter().map(|(client, count)| (client.clone(), count.load(Ordering::Relaxed))).collect()
    }
}

/// A client Bosh is sending to, and how fast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sending {
    pub client: Client,
    /// Bytes a second, over the last few seconds.
    pub rate: u64,
    /// The clients it is: one, or for the line of those past the most
    /// counted apart ([`Client::default`]), how many of them were sent
    /// anything.
    pub clients: u64,
}

/// Each client's speed between two of its totals, `seconds` apart, the
/// busiest first. A profile's requests from one address are one client,
/// named after its busiest device: one device can go by two names, the
/// app's on its requests and the one it gave its playback, or by none, a
/// player fetching a stream itself. A request whose sign-in nobody read
/// (the web client's files) counts for the busiest signed-in client at its
/// address, if there is one. At an address many clients share
/// ([`network::shared`](crate::network::shared)), only a profile's own
/// requests from one device (or naming none) join, and no request without
/// a sign-in joins anyone.
pub fn rates(before: &HashMap<Client, u64>, now: &HashMap<Client, u64>, seconds: f64) -> Vec<Sending> {
    // A client missing from the totals before was first sent to since,
    // and one whose total went down was forgotten and counted again from 0.
    let mut sent: Vec<(&Client, u64)> = now
        .iter()
        .map(|(client, &total)| {
            let then = before.get(client).copied().unwrap_or(0);
            (client, if total >= then { total - then } else { total })
        })
        .filter(|&(_, bytes)| bytes > 0)
        .collect();
    // The busiest first, so that each joins the busiest it can.
    sent.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let mut listed: Vec<(Client, u64)> = Vec::new();
    for signed_in in [true, false] {
        for &(client, bytes) in sent.iter().filter(|(c, _)| c.profile.is_some() == signed_in) {
            // At an address that stands for many clients, only a profile's
            // own requests from one device join: no one else's are known
            // to be its, and its devices may be on different networks.
            let joins = client.address.and_then(|address| {
                let shared = client.path_home == Some(false) || crate::network::shared(address);
                listed.iter().position(|(c, _)| {
                    let one_device = c.device.is_none() || client.device.is_none() || c.device == client.device;
                    c.profile.is_some()
                        && c.address == Some(address)
                        && c.path_home == client.path_home
                        && if shared {
                            signed_in && c.profile == client.profile && one_device
                        } else {
                            !signed_in || c.profile == client.profile
                        }
                })
            });
            match joins {
                Some(i) => {
                    listed[i].1 += bytes;
                    if signed_in && listed[i].0.device.is_none() && client.device.is_some() {
                        listed[i].0.device.clone_from(&client.device);
                    }
                }
                None => listed.push((client.clone(), bytes)),
            }
        }
    }
    let mut rates: Vec<Sending> =
        listed.into_iter().map(|(client, bytes)| Sending { client, rate: rate(bytes, seconds), clients: 1 }).collect();
    // Up, so a client sent anything is never at 0.
    rates.retain(|s| s.rate > 0);
    rates.sort_by(|a, b| b.rate.cmp(&a.rate).then_with(|| a.client.cmp(&b.client)));
    rates
}

/// `bytes` over `seconds`, a second.
pub fn rate(bytes: u64, seconds: f64) -> u64 {
    if seconds <= 0.0 { 0 } else { (bytes as f64 / seconds).ceil() as u64 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ip: &str) -> Option<IpAddr> {
        Some(ip.parse().expect("an address"))
    }

    fn jellyfin(name: &str) -> Device {
        Device {
            kind: ClientKind::Jellyfin,
            name: name.into(),
            account_device: None,
            app: Some("Swiftfin 1.3".into()),
            user_agent: None,
        }
    }

    #[test]
    fn a_client_sent_anything_is_listed() {
        let few = Client { address: at("192.168.1.30"), ..Client::default() };
        let listed = rates(&HashMap::new(), &HashMap::from([(few.clone(), 4)]), 10.0);
        assert_eq!(listed, vec![Sending { client: few, rate: 1, clients: 1 }]);
    }

    #[tokio::test]
    async fn answers_count_for_who_asked_at_home_and_away() {
        let traffic = Traffic::new();
        let ana = Uuid::from_u128(1);
        let (_, counter) = traffic
            .open(at("192.168.1.20"), None, async {
                name(ana, || Some(Device::browser(Some("Firefox"))));
                name(Uuid::from_u128(2), || unreachable!("the first sign-in names it"));
            })
            .await;
        counter.add(1000);
        let (_, stranger) = traffic.open(at("203.0.113.5"), None, async {}).await;
        stranger.add(5);
        assert_eq!(traffic.sent(), (1000, 5));

        let named = Client {
            path_home: None,
            profile: Some(ana),
            device: Some(Device::browser(Some("Firefox"))),
            address: at("192.168.1.20"),
        };
        let bare = Client { path_home: None, profile: None, device: None, address: at("203.0.113.5") };
        let clients = traffic.clients(&HashMap::new());
        assert_eq!(clients, HashMap::from([(named.clone(), 1000), (bare.clone(), 5)]));

        // Unchanged since and sending nothing: forgotten. One still being
        // sent to stays, however quiet.
        drop(counter);
        assert_eq!(traffic.clients(&clients), HashMap::from([(bare, 5)]));
        drop(stranger);
        assert!(traffic.clients(&clients).is_empty());
    }

    #[test]
    fn the_path_can_override_the_address_without_losing_it() {
        let traffic = Traffic::new();
        let proxy = Client { address: at("127.0.0.1"), path_home: Some(false), ..Client::default() };
        let direct = Client { path_home: None, ..proxy.clone() };
        let tailnet = Client { address: at("100.101.7.20"), path_home: Some(true), ..Client::default() };
        traffic.counter(proxy).add(10);
        traffic.counter(direct).add(5);
        traffic.counter(tailnet).add(2);
        assert_eq!(traffic.sent(), (7, 10));
    }

    #[tokio::test]
    async fn once_places_are_set_the_servers_own_networks_count_at_home() {
        let dir = tempfile::tempdir().expect("a folder");
        let db = db::Db::open(&dir.path().join("bosh.db")).await.expect("a database");
        let clock = std::sync::Arc::new(context::ManualClock::at_unix_secs(1_795_000_000));
        let context = context::Context::new(clock, std::sync::Arc::new(context::SeededRandom::new(1)));
        let http = integrations::OutsideClient::new(
            context.clone(),
            integrations::Reach::Public,
            integrations::Budget::new(context.clone(), integrations::Limits::default()),
            integrations::Redactor::default(),
        )
        .expect("a client");
        let home = places::Home {
            subnets: vec![places::Subnet { address: "2001:db8:1::10".parse().expect("an address"), prefix: 64 }],
            ..places::Home::default()
        };
        let options = places::Options { home: Some(home), ..places::Options::new(dir.path().join("places")) };
        let traffic = Traffic::new();
        // Before places are set, a global IPv6 address is away.
        traffic.counter(Client { address: at("2001:db8:1::77"), ..Client::default() }).add(1);
        assert_eq!(traffic.sent(), (0, 1));
        traffic.set_places(places::Places::new(context, db, http, options));
        traffic.counter(Client { address: at("2001:db8:1::77"), ..Client::default() }).add(10);
        traffic.counter(Client { address: at("2001:db8:2::77"), ..Client::default() }).add(100);
        assert_eq!(traffic.sent(), (10, 101), "the server's own prefix at home, another away");
    }

    #[test]
    fn a_device_named_later_fills_in_a_sign_in_without_one() {
        let slot = Slot::default();
        let ana = Uuid::from_u128(1);
        slot.name(ana, || None);
        slot.name(Uuid::from_u128(2), || Some(jellyfin("Not hers")));
        slot.name(ana, || Some(jellyfin("Living Room")));
        slot.name(ana, || Some(jellyfin("Kitchen")));
        assert_eq!(slot.named(), Some((ana, Some(jellyfin("Living Room")))));
        // Outside a request, naming does nothing.
        name(ana, || unreachable!("no request"));
    }

    #[test]
    fn too_many_clients_share_one_count() {
        let traffic = Traffic::new();
        let address = |i: usize| Some(IpAddr::from([10, 0, (i / 256) as u8, (i % 256) as u8]));
        // No sign-in: half the room, then one shared count.
        let mut counters: Vec<Counter> =
            (0..MAX_CLIENTS).map(|i| traffic.counter(Client { address: address(i), ..Client::default() })).collect();
        assert_eq!(traffic.clients(&HashMap::new()).len(), MAX_CLIENTS / 2 + 1);
        // The signed in still get counts of their own, to the most.
        counters.extend((0..MAX_CLIENTS).map(|i| {
            traffic.counter(Client {
                path_home: None,
                profile: Some(Uuid::from_u128(i as u128)),
                address: address(i),
                device: None,
            })
        }));
        let clients = traffic.clients(&HashMap::new());
        assert_eq!(clients.len(), MAX_CLIENTS);
        assert!(clients.contains_key(&Client::default()));
        assert!(clients.keys().filter(|c| c.profile.is_some()).count() == MAX_CLIENTS / 2 - 1);
        drop(counters);
    }

    #[test]
    fn the_clients_counted_together_are_counted() {
        let traffic = Traffic::new();
        let address = |i: usize| Some(IpAddr::from([10, 1, (i / 256) as u8, (i % 256) as u8]));
        let counters: Vec<Counter> = (0..MAX_CLIENTS / 2 + 5)
            .map(|i| traffic.counter(Client { address: address(i), ..Client::default() }))
            .collect();
        // Sent nothing yet: none counted.
        assert_eq!(traffic.others(), 0);
        for counter in &counters {
            counter.add(10);
            counter.add(10);
        }
        // Another request of one of them counts it once.
        traffic.counter(Client { address: address(MAX_CLIENTS / 2 + 4), ..Client::default() }).add(1);
        // The five past the room, each once, whatever it was sent.
        assert_eq!(traffic.others(), 5);
        assert_eq!(traffic.others(), 0, "sent nothing since");
        counters[MAX_CLIENTS / 2].add(1);
        assert_eq!(traffic.others(), 1);
        // One with nothing known of it is on their line, and one of them.
        counters[MAX_CLIENTS / 2].add(1);
        traffic.counter(Client::default()).add(1);
        traffic.counter(Client::default()).add(1);
        assert_eq!(traffic.others(), 2);
    }

    #[test]
    fn rates_join_a_bare_address_to_its_sign_in() {
        let client = |profile: Option<u128>, device: Option<Device>, ip: &str| Client {
            path_home: None,
            profile: profile.map(Uuid::from_u128),
            device,
            address: at(ip),
        };
        let ana_app = client(Some(1), Some(jellyfin("Living Room")), "203.0.113.5");
        let ana_player = client(Some(1), None, "203.0.113.5");
        let ana_files = client(None, None, "203.0.113.5");
        let bo = client(Some(2), Some(Device::browser(None)), "203.0.113.5");
        let stranger = client(None, None, "198.51.100.9");
        let quiet = client(Some(3), None, "10.0.0.2");
        let before = HashMap::from([(ana_app.clone(), 1_000), (quiet.clone(), 500)]);
        let now = HashMap::from([
            (ana_app.clone(), 3_000),
            (ana_player, 8_000_000),
            (ana_files, 2_000),
            (bo.clone(), 1_000_000),
            (stranger.clone(), 50_000),
            (quiet, 500),
        ]);
        assert_eq!(
            rates(&before, &now, 10.0),
            [
                // The player names no device: the line takes the app's.
                Sending { client: ana_app, rate: 800_400, clients: 1 },
                Sending { client: bo, rate: 100_000, clients: 1 },
                Sending { client: stranger.clone(), rate: 5_000, clients: 1 },
            ],
            "another profile at the same address is another line, and one sent nothing since isn't listed",
        );
        assert!(rates(&HashMap::new(), &HashMap::new(), 10.0).is_empty());
        // Forgotten and counted again from 0.
        let again =
            rates(&HashMap::from([(stranger.clone(), 9_000_000)]), &HashMap::from([(stranger.clone(), 40_000)]), 10.0);
        assert_eq!(again, [Sending { client: stranger, rate: 4_000, clients: 1 }]);
    }

    #[test]
    fn at_an_address_many_share_only_a_profiles_own_requests_join() {
        let client = |profile: Option<u128>, device: Option<Device>| Client {
            path_home: None,
            profile: profile.map(Uuid::from_u128),
            device,
            address: at("100::"),
        };
        let ana_app = client(Some(1), Some(jellyfin("Living Room")));
        let ana_player = client(Some(1), None);
        let ana_phone = client(Some(1), Some(jellyfin("Pixel")));
        let someone = client(None, None);
        let now = HashMap::from([
            (ana_app.clone(), 3_000),
            (ana_player, 7_000),
            (ana_phone.clone(), 1_500),
            (someone.clone(), 2_000),
        ]);
        assert_eq!(
            rates(&HashMap::new(), &now, 10.0),
            [
                Sending { client: ana_app, rate: 1_000, clients: 1 },
                Sending { client: someone, rate: 200, clients: 1 },
                Sending { client: ana_phone, rate: 150, clients: 1 },
            ],
            "another device of hers may be elsewhere, and a request with no sign-in there may be anyone's",
        );
    }
}
