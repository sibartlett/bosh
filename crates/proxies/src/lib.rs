//! Who a request came from: the client's own address, and the scheme and
//! host it asked for, as one helper reads them for every route
//! ([remote.md](../../../specs/remote.md#setting-it-up)).
//!
//! A connection's peer is the client, unless the peer is a proxy the owner
//! named: in Settings → Network, or `trusted_proxies` in the server's
//! configuration, which then wins ([ops.md](../../../specs/ops.md#configuration)).
//! A change to the list holds from the next request; [`Proxies`] keeps it,
//! when each was last used, and a nearby proxy it doesn't name.
//! Through a named proxy, the client is the first address from the right of
//! its forwarded chain (`X-Forwarded-For`, else `Forwarded`'s `for=`) that
//! isn't a named proxy's, so a client can't name itself by adding to the
//! chain. What it asked for comes from the same headers: with
//! `X-Forwarded-For`, `X-Forwarded-Proto` and `X-Forwarded-Host`; with
//! `Forwarded` alone, its hop's `proto=` and `host=`. From any other peer
//! those headers are never read.
//!
//! A named proxy that gives no address it can be told by (no header, or
//! `unknown`, or an obfuscated name) gives [`UNKNOWN_CLIENT`]: an outside
//! address, shared by all such clients for the sign-in limits.

pub mod check;
mod https;
mod store;

use std::collections::HashMap;
use std::convert::Infallible;
use std::fmt;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use axum::Router;
use axum::extract::connect_info::ConnectInfo;
use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{Extensions, HeaderMap, HeaderName, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use context::Context;
use db::Db;
use uuid::Uuid;

pub use check::{Refusal, Refused};
pub use store::StoreError;

/// The local end of the connection, supplied by the listener alongside
/// the peer's `ConnectInfo<SocketAddr>`. Forwarded headers never set it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalAddress(pub SocketAddr);

/// The address of a named proxy's client it gave no address for: in
/// RFC 6666's discard-only prefix (`100::/64`), which is no network's, so it
/// counts as away from home everywhere and has no place.
pub const UNKNOWN_CLIENT: IpAddr = IpAddr::V6(Ipv6Addr::new(0x100, 0, 0, 0, 0, 0, 0, 0));

/// How long after its last forwarded request a nearby proxy that isn't
/// named is still suggested: one taken away, or a device that sent the
/// headers once, isn't for good. And how long after one with any forwarded
/// header a named proxy isn't taken to send none ([`Entry::sends_none`]).
const NOTICED_FOR: Duration = Duration::from_secs(24 * 3600);

/// How many proxies that send no forwarded header are kept for each entry.
const BARE_KEPT: usize = 8;

const X_FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");
const X_FORWARDED_HOST: HeaderName = HeaderName::from_static("x-forwarded-host");
const X_FORWARDED_PROTO: HeaderName = HeaderName::from_static("x-forwarded-proto");
/// Headers besides the chain in which a proxy names its client, which one
/// after it may pass on as they are.
const NAMES_A_CLIENT: [&str; 2] = ["x-real-ip", "cf-connecting-ip"];

/// An address, or a network of them (`10.0.0.0/8`, `fd00::/8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Network {
    /// Its first address: the bits past the prefix are zero.
    address: IpAddr,
    prefix: u8,
}

impl Network {
    /// Whether `ip` is in it. An IPv4-mapped IPv6 address is its IPv4
    /// address, as a dual-stack listener gives it.
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.address, ip.to_canonical()) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => u32::from(net) == mask_v4(u32::from(ip), self.prefix),
            (IpAddr::V6(net), IpAddr::V6(ip)) => u128::from(net) == mask_v6(u128::from(ip), self.prefix),
            _ => false,
        }
    }

    /// `address`'s network of `prefix` bits; none for a prefix too long.
    /// An IPv4-mapped address with a prefix of 96 or more is its IPv4
    /// network, as when it's parsed.
    pub fn new(address: IpAddr, prefix: u8) -> Option<Self> {
        let (address, prefix) = match address {
            IpAddr::V6(v6) if prefix >= 96 => {
                v6.to_ipv4_mapped().map_or((address, prefix), |v4| (IpAddr::V4(v4), prefix - 96))
            }
            _ => (address, prefix),
        };
        let address = match address {
            IpAddr::V4(v4) if prefix <= 32 => IpAddr::V4(mask_v4(u32::from(v4), prefix).into()),
            IpAddr::V6(v6) if prefix <= 128 => IpAddr::V6(mask_v6(u128::from(v6), prefix).into()),
            _ => return None,
        };
        Some(Self { address, prefix })
    }

    /// One address alone.
    pub fn one(address: IpAddr) -> Self {
        let address = address.to_canonical();
        Self { address, prefix: if address.is_ipv4() { 32 } else { 128 } }
    }

    /// Its first address.
    pub fn address(&self) -> IpAddr {
        self.address
    }

    /// Its prefix's length: 32 or 128 for one address.
    pub fn prefix(&self) -> u8 {
        self.prefix
    }

    /// Whether it's one address, not a network of them.
    pub fn is_one(&self) -> bool {
        self.prefix == if self.address.is_ipv4() { 32 } else { 128 }
    }
}

/// `bits` with those past the first `prefix` cleared.
fn mask_v4(bits: u32, prefix: u8) -> u32 {
    u32::MAX.checked_shl(32 - u32::from(prefix)).map_or(0, |mask| bits & mask)
}

fn mask_v6(bits: u128, prefix: u8) -> u128 {
    u128::MAX.checked_shl(128 - u32::from(prefix)).map_or(0, |mask| bits & mask)
}

impl FromStr for Network {
    type Err = BadNetwork;

    /// An address (`192.0.2.10`, `::1`), or one with a prefix length
    /// (`10.0.0.0/8`, `fd00::/8`). Bits past the prefix are ignored.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = || BadNetwork(text.to_owned());
        let (address, prefix) = match text.trim().split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text.trim(), None),
        };
        let address: IpAddr = address.parse().map_err(|_| bad())?;
        let longest = if address.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(prefix) if prefix.bytes().all(|b| b.is_ascii_digit()) => {
                prefix.parse::<u8>().ok().filter(|p| *p <= longest).ok_or_else(bad)?
            }
            Some(_) => return Err(bad()),
            None => longest,
        };
        // An IPv4-mapped network is its IPv4 one, as addresses are matched.
        let (address, prefix) = match address {
            IpAddr::V6(v6) if prefix >= 96 => match v6.to_ipv4_mapped() {
                Some(v4) => (IpAddr::V4(v4), prefix - 96),
                None => (address, prefix),
            },
            _ => (address, prefix),
        };
        let address = match address {
            IpAddr::V4(v4) => IpAddr::V4(mask_v4(u32::from(v4), prefix).into()),
            IpAddr::V6(v6) => IpAddr::V6(mask_v6(u128::from(v6), prefix).into()),
        };
        Ok(Self { address, prefix })
    }
}

/// An address alone (`127.0.0.1`), a network with its prefix
/// (`10.0.0.0/8`).
impl fmt::Display for Network {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_one() { write!(f, "{}", self.address) } else { write!(f, "{}/{}", self.address, self.prefix) }
    }
}

/// What isn't an address or a network.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` isn't an address or a network (`192.0.2.10`, `10.0.0.0/8`, `fd00::/8`)")]
pub struct BadNetwork(pub String);

/// The proxies the owner named: none by default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trusted(Vec<Network>);

impl FromIterator<Network> for Trusted {
    fn from_iter<I: IntoIterator<Item = Network>>(networks: I) -> Self {
        Self(networks.into_iter().collect())
    }
}

impl Trusted {
    /// Addresses and networks, separated by commas or spaces.
    pub fn parse(list: &str) -> Result<Self, BadNetwork> {
        list.split([',', ' ', '\t', '\n']).filter(|s| !s.is_empty()).map(str::parse).collect()
    }

    /// Whether `ip` is a named proxy's.
    pub fn contains(&self, ip: IpAddr) -> bool {
        self.0.iter().any(|network| network.contains(ip))
    }

    /// Whether `ip` itself is named, not just a network holding it, where a
    /// configured list may have devices too.
    fn names(&self, ip: IpAddr) -> bool {
        self.0.contains(&Network::one(ip))
    }

    /// Whether `ip` is a named proxy's without `network` on the list.
    fn contains_without(&self, network: &Network, ip: IpAddr) -> bool {
        self.0.iter().any(|other| other != network && other.contains(ip))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The first of them too wide to trust, wherever it's named, and why.
    pub fn too_wide(&self) -> Option<(Network, Refusal)> {
        self.0.iter().find_map(|network| check::too_wide(network).map(|why| (*network, why)))
    }
}

impl fmt::Display for Trusted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for network in &self.0 {
            if !std::mem::take(&mut first) {
                f.write_str(", ")?;
            }
            write!(f, "{network}")?;
        }
        Ok(())
    }
}

/// What sets the list, when the server's configuration does: then it's
/// read-only in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetBy {
    /// `trusted_proxies` in `bosh.toml`.
    File,
    /// `BOSH_TRUSTED_PROXIES`.
    Environment,
    /// `--trusted-proxies`.
    Flag,
}

/// Who confirmed trusting an address on the internet, and when
/// (milliseconds since 1970).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Confirmed {
    /// A profile.
    pub by: Uuid,
    pub at: i64,
}

/// One on the list, as Settings shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub network: Network,
    /// For one on the internet, who confirmed it.
    pub confirmed: Option<Confirmed>,
    /// When a request last came through it this run, in milliseconds since
    /// 1970.
    pub last_request: Option<i64>,
    /// The addresses in it that requests came from with no forwarded header,
    /// when none has had one since, nor in the last day. Off the list, their
    /// clients can't be told from a device there. Never one another entry
    /// names too. Not the same as giving no address ([`Client::gave_none`]):
    /// a proxy that sends any forwarded header is noticed off the list, and
    /// its clients count as away.
    pub sends_none: Vec<IpAddr>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProxiesError {
    /// The server's configuration sets the list.
    #[error("the server's configuration sets the trusted proxies")]
    SetBy(SetBy),
    /// There's nowhere to keep the list (a server made without one).
    #[error("the trusted proxies aren't kept anywhere")]
    NotKept,
    #[error("{} can't be trusted: {:?}", .0.entry, .0.why)]
    Refused(Refused),
    /// These are on the internet, and trusting them wasn't confirmed.
    #[error("trusting an address on the internet needs confirming")]
    OnTheInternet(Vec<Network>),
    /// It isn't on the list.
    #[error("that isn't on the list")]
    NotListed,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// The proxies the owner named, as each request reads them: the
/// configuration's, or the list kept in the database, which a change in
/// Settings changes at once. None, unless one of them names some.
#[derive(Clone, Default)]
pub struct Proxies(Arc<Inner>);

struct Inner {
    context: Context,
    /// Where the list is kept, when the configuration doesn't set it.
    db: Option<Db>,
    set_by: Option<SetBy>,
    listed: RwLock<Arc<Listed>>,
    /// The nearby peer noticed sending forwarded headers while it wasn't
    /// named.
    noticed: Mutex<Option<Noticed>>,
    /// Where pages on HTTPS came from with no client's address.
    https: https::HttpsPeers,
    /// Whether they couldn't be kept, the last time.
    unkept: AtomicBool,
    /// Whether the log told of one this run.
    told: AtomicBool,
    /// Held while the list changes: one change at a time.
    changing: tokio::sync::Mutex<()>,
}

#[derive(Clone, Copy)]
struct Noticed {
    peer: IpAddr,
    /// Its last request with the headers, milliseconds since 1970.
    last: i64,
}

#[derive(Default)]
struct Listed {
    trusted: Arc<Trusted>,
    confirmed: HashMap<Network, Confirmed>,
    /// What came through each this run, beside it in `trusted`. Kept without a
    /// lock: every proxied request writes it.
    used: Vec<Arc<Used>>,
}

/// What came through an entry this run, in milliseconds since 1970; 0 for
/// nothing yet.
#[derive(Default)]
struct Used {
    last: AtomicI64,
    /// The last with any forwarded header.
    forwarded: AtomicI64,
    /// The last without one from each of the latest [`BARE_KEPT`] addresses to
    /// send any, but for checks of the server's health, which this computer
    /// makes itself. Only such a request takes the lock.
    bare: Mutex<Vec<(IpAddr, i64)>>,
}

impl Used {
    fn last_request(&self) -> Option<i64> {
        Some(self.last.load(Ordering::Relaxed)).filter(|ms| *ms > 0)
    }

    fn note_bare(&self, peer: IpAddr, now: i64) {
        let mut bare = self.bare.lock().unwrap_or_else(PoisonError::into_inner);
        bare.retain(|(ip, _)| *ip != peer);
        bare.insert(0, (peer, now));
        bare.truncate(BARE_KEPT);
    }

    /// Who sent requests without a forwarded header, when none has had one
    /// since, nor in the [`NOTICED_FOR`] before `now`.
    fn sends_none(&self, now: i64) -> Vec<IpAddr> {
        let forwarded = self.forwarded.load(Ordering::Relaxed);
        if lately(forwarded, now) {
            return Vec::new();
        }
        let bare = self.bare.lock().unwrap_or_else(PoisonError::into_inner);
        bare.iter().filter(|(_, at)| *at > forwarded).map(|(peer, _)| *peer).collect()
    }
}

/// Whether `then` was within [`NOTICED_FOR`] of `now`, both milliseconds
/// since 1970.
fn lately(then: i64, now: i64) -> bool {
    now.saturating_sub(then) < context::ms(NOTICED_FOR)
}

impl Listed {
    fn new(trusted: Trusted, confirmed: HashMap<Network, Confirmed>) -> Self {
        let used = trusted.0.iter().map(|_| Arc::default()).collect();
        Self { trusted: Arc::new(trusted), confirmed, used }
    }

    fn of(kept: Vec<store::Kept>) -> Self {
        let confirmed = kept.iter().filter_map(|k| k.confirmed.map(|c| (k.network, c))).collect();
        Self::new(kept.into_iter().map(|k| k.network).collect(), confirmed)
    }
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            context: Context::system(),
            db: None,
            set_by: None,
            listed: RwLock::default(),
            noticed: Mutex::default(),
            https: https::HttpsPeers::default(),
            unkept: AtomicBool::new(false),
            told: AtomicBool::new(false),
            changing: tokio::sync::Mutex::default(),
        }
    }
}

impl Proxies {
    /// The list the server's configuration sets, by `set_by`: never
    /// changed while it runs.
    pub fn configured(context: Context, trusted: Trusted, set_by: SetBy) -> Self {
        let listed = Arc::new(Listed::new(trusted, HashMap::new()));
        Self(Arc::new(Inner { context, set_by: Some(set_by), listed: RwLock::new(listed), ..Inner::default() }))
    }

    /// The list kept in `db`, which Settings changes.
    pub async fn kept(context: Context, db: Db) -> Result<Self, StoreError> {
        let listed = Arc::new(Listed::of(store::list(&db).await?));
        Ok(Self(Arc::new(Inner { context, db: Some(db), listed: RwLock::new(listed), ..Inner::default() })))
    }

    fn listed(&self) -> Arc<Listed> {
        self.0.listed.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The proxies named now.
    pub fn trusted(&self) -> Arc<Trusted> {
        self.listed().trusted.clone()
    }

    /// What sets the list, when the configuration does.
    pub fn set_by(&self) -> Option<SetBy> {
        self.0.set_by
    }

    /// The list, in its order, with when each was last used.
    pub fn entries(&self) -> Vec<Entry> {
        let listed = self.listed();
        let now = self.0.context.now_ms();
        let trusted = &listed.trusted;
        trusted
            .0
            .iter()
            .zip(&listed.used)
            .map(|(network, used)| Entry {
                network: *network,
                confirmed: listed.confirmed.get(network).copied(),
                last_request: used.last_request(),
                sends_none: used
                    .sends_none(now)
                    .into_iter()
                    .filter(|peer| !trusted.contains_without(network, *peer))
                    .collect(),
            })
            .collect()
    }

    /// The nearby peer noticed sending forwarded headers in the last day,
    /// while it isn't named: a proxy, most likely, to suggest trusting.
    pub fn noticed(&self) -> Option<IpAddr> {
        let noticed = *self.0.noticed.lock().unwrap_or_else(PoisonError::into_inner);
        noticed.filter(|n| self.still_noticed(n)).map(|n| n.peer)
    }

    fn still_noticed(&self, noticed: &Noticed) -> bool {
        lately(noticed.last, self.0.context.now_ms()) && !self.trusted().contains(noticed.peer)
    }

    /// Keeps `peer` as the one noticed, unless another still is: the
    /// suggestion doesn't move between two.
    fn notice(&self, peer: IpAddr) {
        let mut noticed = self.0.noticed.lock().unwrap_or_else(PoisonError::into_inner);
        if noticed.is_none_or(|n| n.peer == peer || !self.still_noticed(&n)) {
            *noticed = Some(Noticed { peer, last: self.0.context.now_ms() });
        }
    }

    /// Notes that a page on HTTPS came from `peer` with no client's address.
    /// It counts at once; writing it for the next start, when it's due, is
    /// left to the background.
    pub fn note_https(&self, peer: IpAddr) {
        if self.0.https.note(peer.to_canonical(), self.0.context.now_ms()) {
            let proxies = self.clone();
            tokio::spawn(async move { proxies.keep_https().await });
        }
    }

    /// Takes up where pages on HTTPS came from before this start, as `db`
    /// has them, and keeps them there. Called before the first request.
    /// Should they not be read, [`Proxies::hides_client`] is so of everyone
    /// until they are, which [`Proxies::keep_https`] tries again.
    pub async fn remember_https(&self, db: Db) -> Result<(), StoreError> {
        self.0.https.remember(db).await
    }

    /// Clears the addresses pages on HTTPS came from too long ago, and
    /// writes what's changed. Called each minute as well, so one that
    /// couldn't be written is tried again, as are those that couldn't be
    /// read.
    pub async fn keep_https(&self) {
        // Said as the server started.
        if self.0.https.read().await.is_err() {
            return;
        }
        match self.0.https.keep(self.0.context.now_ms()).await {
            Ok(()) => self.0.unkept.store(false, Ordering::Relaxed),
            // Said once, not each minute.
            Err(err) if !self.0.unkept.swap(true, Ordering::Relaxed) => {
                tracing::warn!("the addresses pages on HTTPS come from couldn't be kept for the next start: {err}");
            }
            Err(_) => {}
        }
    }

    /// Whether one did in the last month from `client`'s address, so a proxy
    /// is there, named or not, and requests from it may be anyone's. Or in
    /// the last day from the named proxy it came through: one that doesn't
    /// add its clients' addresses may pass on what a client wrote. Only a
    /// day, so that one set to add them is soon believed.
    pub fn hides_client(&self, client: &Client) -> bool {
        let within = |ip: Option<IpAddr>, time| {
            ip.is_some_and(|ip| self.0.https.within(ip.to_canonical(), time, self.0.context.now_ms()))
        };
        within(client.address, https::KEPT_FOR) || within(client.via, NOTICED_FOR)
    }

    /// Adds what `typed` names (addresses and networks separated by commas
    /// or spaces), unless one is refused ([`check::read_new`]; `home` are
    /// the home's networks) or is on the internet and `internet` isn't
    /// `by`'s confirmation of it. Gives what was added.
    pub async fn add(
        &self,
        typed: &str,
        home: &[Network],
        internet: Option<Uuid>,
        now: i64,
    ) -> Result<Vec<Network>, ProxiesError> {
        let db = self.writable()?;
        let _changing = self.0.changing.lock().await;
        let new = check::read_new(typed, &self.trusted(), home).map_err(ProxiesError::Refused)?;
        // The home's own global IPv6 prefix is public, but not the internet.
        let on_the_internet = |n: &Network| n.is_public() && !home.iter().any(|h| h.holds(n));
        let public: Vec<Network> = new.iter().filter(|n| on_the_internet(n)).copied().collect();
        if !public.is_empty() && internet.is_none() {
            return Err(ProxiesError::OnTheInternet(public));
        }
        let kept: Vec<store::Kept> = new
            .iter()
            .map(|network| store::Kept {
                network: *network,
                confirmed: internet.filter(|_| on_the_internet(network)).map(|by| Confirmed { by, at: now }),
            })
            .collect();
        store::add(db, &kept, now).await?;
        self.reload(db).await?;
        Ok(new)
    }

    /// Takes `typed` (an address or network, written as on the list or
    /// otherwise) off the list. Gives what was taken off.
    pub async fn remove(&self, typed: &str) -> Result<Network, ProxiesError> {
        let db = self.writable()?;
        let _changing = self.0.changing.lock().await;
        let network: Network = typed.parse().map_err(|_| ProxiesError::NotListed)?;
        if !self.trusted().0.contains(&network) {
            return Err(ProxiesError::NotListed);
        }
        store::remove(db, &network).await?;
        self.reload(db).await?;
        Ok(network)
    }

    /// The client of a connection from `peer` with `headers`, as the list
    /// names proxies now; noting when a request came through each entry
    /// holding `peer`, or noticing `peer` when it's a nearby one that
    /// isn't named and sends forwarded headers.
    pub fn client(&self, peer: Option<IpAddr>, headers: &HeaderMap) -> Client {
        self.client_of(peer, headers, false)
    }

    /// [`client`](Self::client), of a check of the server's health or not.
    fn client_of(&self, peer: Option<IpAddr>, headers: &HeaderMap, health: bool) -> Client {
        let client = self.seen(peer, headers, health);
        let Some(peer) = peer.map(|ip| ip.to_canonical()) else { return client };
        // An owner who put a proxy on this computer or the home network in
        // front and didn't name it learns why it's seen as one client: the
        // log says so once a run, and Settings suggests it. Only such a
        // peer: anyone on the internet may send the headers, and the line
        // mustn't be spent on them.
        if !client.forwarded_unnamed() || !nearby(peer) {
            return client;
        }
        self.notice(peer);
        if !self.0.told.swap(true, Ordering::Relaxed) {
            let hint = match self.set_by() {
                Some(_) => "name it in trusted_proxies",
                None => "trust it in Settings → Network",
            };
            tracing::info!(
                %peer,
                "forwarded headers from a peer that isn't a trusted proxy are ignored; if this is your reverse proxy, {hint} to see each client's own address"
            );
        }
        client
    }

    /// The client of a request seen again after the list changed, as it
    /// names proxies now: its use of an entry is noted, but a peer not named
    /// isn't noticed (it was, if it ever would be, when the request came).
    pub fn client_again(&self, peer: Option<IpAddr>, headers: &HeaderMap) -> Client {
        self.seen(peer, headers, false)
    }

    /// The client, noting the request on each entry holding the peer.
    fn seen(&self, peer: Option<IpAddr>, headers: &HeaderMap, health: bool) -> Client {
        let peer = peer.map(|ip| ip.to_canonical());
        let listed = self.listed();
        let client = Client::of(peer, headers, &listed.trusted);
        if let Some(peer) = peer {
            for (network, used) in listed.trusted.0.iter().zip(&listed.used) {
                if !network.contains(peer) {
                    continue;
                }
                let now = self.0.context.now_ms();
                used.last.store(now, Ordering::Relaxed);
                if forwards(headers) {
                    used.forwarded.store(now, Ordering::Relaxed);
                } else if !health {
                    used.note_bare(peer, now);
                }
            }
        }
        client
    }

    fn writable(&self) -> Result<&Db, ProxiesError> {
        if let Some(set_by) = self.0.set_by {
            return Err(ProxiesError::SetBy(set_by));
        }
        self.0.db.as_ref().ok_or(ProxiesError::NotKept)
    }

    /// Reads the list again, keeping what came through each entry, and for a
    /// new one that names the proxy noticed, when that last sent the headers.
    async fn reload(&self, db: &Db) -> Result<(), StoreError> {
        let mut listed = Listed::of(store::list(db).await?);
        let before = self.listed();
        let noticed = *self.0.noticed.lock().unwrap_or_else(PoisonError::into_inner);
        for (network, used) in listed.trusted.0.iter().zip(&mut listed.used) {
            if let Some(was) = before.trusted.0.iter().position(|n| n == network) {
                *used = before.used[was].clone();
            } else if let Some(noticed) = noticed.filter(|n| network.contains(n.peer)) {
                used.forwarded.store(noticed.last, Ordering::Relaxed);
            }
        }
        *self.0.listed.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(listed);
        Ok(())
    }
}

/// Who a request came from, as every route reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Client {
    /// The client's own address, when it's known: the connection's peer,
    /// or through a named proxy the address it forwarded
    /// ([`UNKNOWN_CLIENT`] when it gave none). IPv4-mapped IPv6 addresses
    /// are given as IPv4.
    pub address: Option<IpAddr>,
    /// The named proxy it came through: the connection's peer.
    pub via: Option<IpAddr>,
    /// Whether a named proxy said the client asked over HTTPS.
    pub https: bool,
    /// The host (and port) it asked for, as a named proxy said.
    pub host: Option<String>,
    /// Whether `address` is a client's own on the internet, so a limit may
    /// hold it alone: a peer on the internet (taken at its word, its
    /// forwarded headers never read, so sending them frees it of nothing),
    /// or a client a named proxy forwarded from there. Never a nearby
    /// address (this computer, a local network, a tailnet), where a proxy
    /// the owner hasn't named, a container's port forwarding, a router's
    /// hairpin or a subnet router can put many clients behind one; nor a
    /// named proxy's client it gave no address for ([`UNKNOWN_CLIENT`]).
    pub address_outside: bool,
    /// A forwarding peer nobody named counts as away. The server can
    /// also recognize a direct Tailscale path at home. Otherwise use
    /// the address. This never establishes identity or proxy trust.
    pub path_home: Option<bool>,
    /// Whether what a named proxy forwarded names another client than
    /// `address`: something there passed the request on, or the client says
    /// so itself. Also when `address` itself is named as a proxy.
    pub passed_on: bool,
}

impl Client {
    /// An unnamed peer sent forwarding headers. Never use their values.
    pub fn forwarded_unnamed(&self) -> bool {
        self.path_home == Some(false)
    }

    /// The named proxy it came through, when that gave no address for it
    /// ([`UNKNOWN_CLIENT`]): where it is can't be told.
    pub fn gave_none(&self) -> Option<IpAddr> {
        self.via.filter(|_| self.address == Some(UNKNOWN_CLIENT))
    }

    /// A client that reached the server itself, at `peer`.
    fn direct(peer: Option<IpAddr>) -> Self {
        let address = peer.map(|ip| ip.to_canonical());
        Self { address, address_outside: address.is_some_and(|ip| !nearby(ip)), ..Self::default() }
    }

    /// The client of a connection from `peer` with `headers`: the
    /// forwarded headers are read only when `peer` is a named proxy.
    pub fn of(peer: Option<IpAddr>, headers: &HeaderMap, trusted: &Trusted) -> Self {
        if !peer.is_some_and(|ip| trusted.contains(ip)) {
            return Self { path_home: forwards(headers).then_some(false), ..Self::direct(peer) };
        }
        // `Forwarded` only when it's there and `X-Forwarded-For` isn't.
        let x_forwarded = headers.contains_key(X_FORWARDED_FOR) || !headers.contains_key(header::FORWARDED);
        let hops = if x_forwarded { x_forwarded_hops(headers) } else { forwarded_hops(headers) };
        // From the right, past the named proxies: the first that isn't
        // one is the client. If all are, the first of the chain is: a
        // named network holds proxies alone.
        let chosen = hops.iter().enumerate().rev().find(|(at, hop)| match hop.client {
            Some(ip) => *at == 0 || !trusted.contains(ip),
            None => true,
        });
        let address = chosen.and_then(|(_, hop)| hop.client).unwrap_or(UNKNOWN_CLIENT);
        let before = chosen.map_or(&[][..], |(at, _)| &hops[..at]);
        // What it asked for, from the same family of headers as its address.
        let (proto, host) = match chosen {
            _ if x_forwarded => (first(headers, &X_FORWARDED_PROTO), first(headers, &X_FORWARDED_HOST)),
            Some((_, hop)) => (hop.proto, hop.host),
            None => (None, None),
        };
        let https = proto.is_some_and(|proto| proto.trim().eq_ignore_ascii_case("https"));
        let host = host.map(str::trim).filter(|host| !host.is_empty()).map(str::to_owned);
        Self {
            address: Some(address),
            via: peer.map(|ip| ip.to_canonical()),
            https,
            host,
            path_home: None,
            passed_on: trusted.names(address) || names_another(headers, before, address, trusted),
            address_outside: address != UNKNOWN_CLIENT && !nearby(address),
        }
    }

    /// The connection's peer: the proxy it came through, else the client.
    pub fn peer(&self) -> Option<IpAddr> {
        self.via.or(self.address)
    }

    /// The client a request's extensions say: the one [`layer`] found,
    /// else the connection's peer.
    pub fn of_request(extensions: &Extensions) -> Self {
        match extensions.get::<Self>() {
            Some(client) => client.clone(),
            None => Self::direct(extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip())),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Client {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::of_request(&parts.extensions))
    }
}

/// Finds each request's [`Client`] from its connection and the proxies
/// named at the time, for every route under `router` to read.
pub fn layer<S: Clone + Send + Sync + 'static>(router: Router<S>, proxies: Proxies) -> Router<S> {
    router.layer(middleware::from_fn_with_state(proxies, find_client))
}

async fn find_client(State(proxies): State<Proxies>, mut request: Request, next: Next) -> Response {
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
    let health = request.uri().path().starts_with("/health/");
    let client = proxies.client_of(peer, request.headers(), health);
    request.extensions_mut().insert(client);
    next.run(request).await
}

/// Whether `headers` hold any forwarded header.
pub fn forwards(headers: &HeaderMap) -> bool {
    headers.keys().any(|name| {
        let name = name.as_str();
        name.starts_with("x-forwarded-") || matches!(name, "forwarded" | "x-real-ip" | "via")
    })
}

/// Whether `headers` hold one a named proxy gives its client's address in,
/// whatever it says.
pub fn has_chain(headers: &HeaderMap) -> bool {
    headers.contains_key(X_FORWARDED_FOR) || headers.contains_key(header::FORWARDED)
}

/// Whether `ip` is this computer's, a local network's or a shared space's
/// (Tailscale's and carrier NAT's 100.64.0.0/10): where a reverse proxy
/// the owner runs would be.
pub fn nearby(ip: IpAddr) -> bool {
    !Network::one(ip).is_public()
}

/// One hop of a forwarded chain, as the proxy that added it saw it.
#[derive(Debug, Default)]
struct Hop<'a> {
    /// Its client's address; none when it's `unknown`, obfuscated or not
    /// an address.
    client: Option<IpAddr>,
    host: Option<&'a str>,
    proto: Option<&'a str>,
}

/// `X-Forwarded-For`'s chain, client first: read whenever the header is
/// there, as the proxies the guides give all add it. A node that isn't
/// text is an unknown hop, never a reason to read another header: a
/// client's odd bytes mustn't hide what its proxy added beside them.
fn x_forwarded_hops(headers: &HeaderMap) -> Vec<Hop<'_>> {
    headers
        .get_all(X_FORWARDED_FOR)
        .iter()
        .flat_map(|value| value.as_bytes().split(|b| *b == b','))
        .map(|node| std::str::from_utf8(node).map(str::trim))
        .filter(|node| node.is_err() || node.is_ok_and(|node| !node.is_empty()))
        .map(|node| Hop { client: node.ok().and_then(node_address), ..Hop::default() })
        .collect()
}

/// `Forwarded`'s chain, client first, when there's no `X-Forwarded-For`. A
/// line that isn't text is an unknown hop.
fn forwarded_hops(headers: &HeaderMap) -> Vec<Hop<'_>> {
    headers
        .get_all(header::FORWARDED)
        .iter()
        .flat_map(|value| match std::str::from_utf8(value.as_bytes()) {
            // A line that ends inside a quote could hide the proxy's own
            // element in it: one unknown hop.
            Ok(text) => unquoted_split(text, ',').unwrap_or_else(|| vec![""]),
            Err(_) => vec![""],
        })
        .map(|element| {
            let mut hop = Hop::default();
            for pair in unquoted_split(element, ';').unwrap_or_default() {
                let Some((name, value)) = pair.split_once('=') else { continue };
                let value = unquote(value.trim());
                let name = name.trim();
                if name.eq_ignore_ascii_case("for") {
                    hop.client = node_address(value);
                } else if name.eq_ignore_ascii_case("host") {
                    hop.host = Some(value);
                } else if name.eq_ignore_ascii_case("proto") {
                    hop.proto = Some(value);
                }
            }
            hop
        })
        .collect()
}

/// Whether `headers` name another client than `address`: one `before` it in
/// their chain, or one in another header that isn't a named proxy, as the
/// one after that may name it there. One that can't be read is another: a
/// client's odd bytes mustn't hide what a proxy added.
fn names_another(headers: &HeaderMap, before: &[Hop<'_>], address: IpAddr, trusted: &Trusted) -> bool {
    let another = |ip: Option<IpAddr>| ip != Some(address);
    let mut beside = NAMES_A_CLIENT
        .into_iter()
        .flat_map(|name| headers.get_all(name))
        .map(|value| value.to_str().ok().and_then(node_address))
        .chain(forwarded_hops(headers).into_iter().map(|hop| hop.client));
    before.iter().any(|hop| another(hop.client))
        || beside.any(|ip| another(ip) && !ip.is_some_and(|ip| trusted.contains(ip)))
}

/// The first of a list header's values, if it's text.
fn first<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    let value = headers.get(name)?.as_bytes();
    std::str::from_utf8(value.split(|b| *b == b',').next()?).ok().map(str::trim)
}

/// `text` split at `separator`, but not inside a quoted string; none when
/// a quote isn't closed.
fn unquoted_split(text: &str, separator: char) -> Option<Vec<&str>> {
    let (mut parts, mut start, mut quoted, mut escaped) = (Vec::new(), 0, false, false);
    for (at, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            c if c == separator && !quoted => {
                parts.push(&text[start..at]);
                start = at + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    (!quoted).then_some(parts)
}

fn unquote(text: &str) -> &str {
    text.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or(text)
}

/// A node's address: `192.0.2.1`, `192.0.2.1:4711`, `2001:db8::1`,
/// `[2001:db8::1]` or `[2001:db8::1]:4711`; quoted or not. Anything else
/// (`unknown`, `_hidden`, a name) isn't one.
fn node_address(node: &str) -> Option<IpAddr> {
    let node = unquote(node.trim());
    let port = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let address = if let Some(rest) = node.strip_prefix('[') {
        let (inside, after) = rest.split_once(']')?;
        if !(after.is_empty() || after.strip_prefix(':').is_some_and(port)) {
            return None;
        }
        IpAddr::V6(inside.parse().ok()?)
    } else if let Ok(address) = node.parse() {
        address
    } else {
        let (address, after) = node.rsplit_once(':')?;
        if !port(after) {
            return None;
        }
        IpAddr::V4(address.parse().ok()?)
    };
    Some(address.to_canonical())
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;
    use context::{ManualClock, SeededRandom};

    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.append(HeaderName::from_bytes(name.as_bytes()).unwrap(), HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    fn trusted(list: &str) -> Trusted {
        Trusted::parse(list).unwrap()
    }

    fn client(peer: &str, list: &str, pairs: &[(&str, &str)]) -> Client {
        Client::of(Some(ip(peer)), &headers(pairs), &trusted(list))
    }

    #[test]
    fn networks() {
        let net: Network = "10.0.0.0/8".parse().unwrap();
        assert!(net.contains(ip("10.1.2.3")) && !net.contains(ip("11.0.0.1")));
        assert!(net.contains(ip("::ffff:10.1.2.3")), "an IPv4-mapped address is its IPv4 one");
        let one: Network = "192.0.2.10".parse().unwrap();
        assert!(one.contains(ip("192.0.2.10")) && !one.contains(ip("192.0.2.11")));
        let v6: Network = "fd00::/8".parse().unwrap();
        assert!(v6.contains(ip("fd12::1")) && !v6.contains(ip("fe80::1")));
        assert!(!v6.contains(ip("10.0.0.1")));
        let all: Network = "0.0.0.0/0".parse().unwrap();
        assert!(all.contains(ip("203.0.113.1")) && !all.contains(ip("2001:db8::1")));
        let all6: Network = "::/0".parse().unwrap();
        assert!(all6.contains(ip("2001:db8::1")));
        let mapped: Network = "::ffff:192.0.2.0/120".parse().unwrap();
        assert_eq!(mapped.to_string(), "192.0.2.0/24");
        assert!(mapped.contains(ip("192.0.2.7")));
        assert_eq!("10.9.8.7/8".parse::<Network>().unwrap().to_string(), "10.0.0.0/8", "bits past the prefix go");
        let loopback: Network = "::1".parse().unwrap();
        assert!(loopback.contains(ip("::1")) && !loopback.contains(ip("127.0.0.1")));
        for bad in ["", "10.0.0.0/33", "fd00::/129", "10.0.0.0/", "10.0.0.0/+8", "example.org", "10.0.0.0/8/8", "[::1]"]
        {
            assert!(bad.parse::<Network>().is_err(), "{bad}");
        }
    }

    #[test]
    fn lists() {
        let list = trusted("127.0.0.1, ::1  10.0.0.0/8,fd00::/8");
        assert!(list.contains(ip("10.2.3.4")) && list.contains(ip("::ffff:127.0.0.1")));
        assert!(trusted("").is_empty());
        assert_eq!(Trusted::parse("10.0.0.1, nope").unwrap_err(), BadNetwork("nope".into()));
    }

    #[test]
    fn nodes() {
        for (node, address) in [
            ("192.0.2.43", "192.0.2.43"),
            ("192.0.2.43:4711", "192.0.2.43"),
            ("\"192.0.2.43:4711\"", "192.0.2.43"),
            ("2001:db8::17", "2001:db8::17"),
            ("[2001:db8::17]", "2001:db8::17"),
            ("\"[2001:db8::17]:4711\"", "2001:db8::17"),
            ("::ffff:198.51.100.2", "198.51.100.2"),
            ("[::ffff:198.51.100.2]:80", "198.51.100.2"),
        ] {
            assert_eq!(node_address(node), Some(ip(address)), "{node}");
        }
        for node in [
            "unknown",
            "_hidden",
            "example.org",
            "[2001:db8::17]x",
            "[2001:db8::17]:",
            "192.0.2.43:",
            "a:1",
            "fe80::1%eth0",
        ] {
            assert_eq!(node_address(node), None, "{node}");
        }
    }

    #[test]
    fn from_anyone_else_the_headers_are_never_read() {
        let spoofed = [
            ("x-forwarded-for", "192.168.1.5"),
            ("forwarded", "for=192.168.1.5;proto=https;host=example.org"),
            ("x-forwarded-proto", "https"),
            ("x-forwarded-host", "example.org"),
        ];
        let seen = client("203.0.113.9", "127.0.0.1", &spoofed);
        assert_eq!(
            seen,
            Client {
                address: Some(ip("203.0.113.9")),
                address_outside: true,
                path_home: Some(false),
                ..Client::default()
            }
        );
        assert!(!seen.https);
        let none = client("203.0.113.9", "", &spoofed);
        assert_eq!(none.address, Some(ip("203.0.113.9")));
        assert_eq!(client("::ffff:203.0.113.9", "", &[]).address, Some(ip("203.0.113.9")), "given as IPv4");
    }

    #[test]
    fn an_address_is_outside_only_from_the_internet_straight_or_through_a_named_proxy() {
        let outside = |peer: &str, list: &str, pairs: &[(&str, &str)]| client(peer, list, pairs).address_outside;
        let forwarded = [("x-forwarded-for", "198.51.100.7")];
        assert!(outside("203.0.113.9", "", &[]), "a connection straight from the internet");
        assert!(outside("203.0.113.9", "", &forwarded), "sending the headers frees no one of a limit");
        assert!(!outside("192.168.1.20", "", &[]), "one from the home network, which may be a bridge's");
        assert!(!outside("192.168.1.20", "", &forwarded), "a proxy at home that isn't named");
        assert!(!outside("100.101.102.103", "", &[]), "a tailnet's, which a subnet router may share");
        assert!(!outside("100.101.102.103", "", &forwarded), "headers or none");
        assert!(!outside("127.0.0.1", "", &forwarded), "one on this computer");
        assert!(outside("127.0.0.1", "127.0.0.1", &forwarded), "a named one's client on the internet");
        assert!(
            !outside("127.0.0.1", "127.0.0.1", &[("x-forwarded-for", "192.168.1.20")]),
            "a named one's client at home"
        );
        assert!(!outside("127.0.0.1", "127.0.0.1", &[]), "a named one's client it gave no address for");
        assert!(!Client::of(None, &HeaderMap::new(), &trusted("")).address_outside, "none known");
    }

    #[test]
    fn through_a_named_proxy_the_client_is_the_first_untrusted_from_the_right() {
        let seen = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-for", "203.0.113.9")]);
        assert_eq!(seen.address, Some(ip("203.0.113.9")));
        // The client put its own guess first: what the proxy added wins.
        let spoof = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-for", "192.168.1.5, 203.0.113.9")]);
        assert_eq!(spoof.address, Some(ip("203.0.113.9")));
        // Two named proxies, the outer on the LAN.
        let chain =
            client("127.0.0.1", "127.0.0.1, 10.0.0.0/8", &[("x-forwarded-for", "192.168.1.5, 203.0.113.9, 10.0.0.2")]);
        assert_eq!(chain.address, Some(ip("203.0.113.9")));
        // Split over two lines, as some proxies send it.
        let lines = client(
            "127.0.0.1",
            "127.0.0.1, 10.0.0.2",
            &[("x-forwarded-for", "203.0.113.9"), ("x-forwarded-for", "10.0.0.2")],
        );
        assert_eq!(lines.address, Some(ip("203.0.113.9")));
        // A client in a trusted range itself: the first of the chain.
        let home = client("127.0.0.1", "127.0.0.1, 192.168.0.0/16", &[("x-forwarded-for", "192.168.1.5")]);
        assert_eq!(home.address, Some(ip("192.168.1.5")));
        // IPv6 and IPv4-mapped proxies and clients.
        let v6 = client("::ffff:127.0.0.1", "127.0.0.1", &[("x-forwarded-for", "2001:db8::9, ::ffff:127.0.0.1")]);
        assert_eq!(v6.address, Some(ip("2001:db8::9")));
    }

    #[test]
    fn behind_cloudflare_tunnel_the_real_client_and_never_cf_connecting_ip() {
        // cloudflared on this computer appends the client it saw to the
        // client's own claim, and names it again in CF-Connecting-IP.
        let tunnel = client(
            "127.0.0.1",
            "127.0.0.1",
            &[("x-forwarded-for", "192.168.1.5, 203.0.113.9"), ("cf-connecting-ip", "203.0.113.9")],
        );
        assert_eq!(tunnel.address, Some(ip("203.0.113.9")), "the fake on the left is ignored");
        // CF-Connecting-IP is never read: a different one changes nothing,
        // and alone it names no one.
        let other = client(
            "127.0.0.1",
            "127.0.0.1",
            &[("x-forwarded-for", "192.168.1.5, 203.0.113.9"), ("cf-connecting-ip", "192.168.1.7")],
        );
        assert_eq!(other.address, Some(ip("203.0.113.9")));
        let alone = client("127.0.0.1", "127.0.0.1", &[("cf-connecting-ip", "192.168.1.7")]);
        assert_eq!(alone.address, Some(UNKNOWN_CLIENT));
        // Caddy behind cloudflared, both named: Caddy appends cloudflared.
        let caddy = client(
            "127.0.0.1",
            "127.0.0.1, 10.0.0.3",
            &[("x-forwarded-for", "192.168.1.5, 203.0.113.9, 10.0.0.3"), ("cf-connecting-ip", "192.168.1.7")],
        );
        assert_eq!(caddy.address, Some(ip("203.0.113.9")));
    }

    #[test]
    fn a_named_proxy_that_gives_no_address_gives_an_outside_one() {
        let none = client("127.0.0.1", "127.0.0.1", &[]);
        assert_eq!(none.address, Some(UNKNOWN_CLIENT));
        let unknown = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-for", "unknown")]);
        assert_eq!(unknown.address, Some(UNKNOWN_CLIENT));
        // Past a garbled hop, nothing further left can be believed.
        let garbled = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-for", "192.168.1.5, nonsense")]);
        assert_eq!(garbled.address, Some(UNKNOWN_CLIENT));
        let empty = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-for", " , ")]);
        assert_eq!(empty.address, Some(UNKNOWN_CLIENT));
    }

    #[test]
    fn forwarded() {
        let seen = client(
            "10.0.0.2",
            "10.0.0.0/8",
            &[(
                "forwarded",
                "for=192.168.1.5;host=evil.example, for=\"[2001:db8::9]:4711\";proto=https;host=\"media.example.org\"",
            )],
        );
        assert_eq!(seen.address, Some(ip("2001:db8::9")));
        assert_eq!(seen.host.as_deref(), Some("media.example.org"), "the client's hop's");
        assert!(seen.https);
        let obfuscated = client("10.0.0.2", "10.0.0.0/8", &[("forwarded", "For=_hidden;Proto=HTTPS")]);
        assert_eq!(obfuscated.address, Some(UNKNOWN_CLIENT));
        assert!(obfuscated.https);
        // X-Forwarded-For wins: a proxy that adds only it passes a
        // client's own Forwarded on untouched.
        let both =
            client("10.0.0.2", "10.0.0.0/8", &[("x-forwarded-for", "203.0.113.9"), ("forwarded", "for=192.168.1.5")]);
        assert_eq!(both.address, Some(ip("203.0.113.9")));
        // A comma inside a quoted value isn't a hop's end.
        let quoted = client("10.0.0.2", "10.0.0.0/8", &[("forwarded", "for=203.0.113.9;host=\"a,b\"")]);
        assert_eq!((quoted.address, quoted.host.as_deref()), (Some(ip("203.0.113.9")), Some("a,b")));
    }

    #[test]
    fn odd_bytes_never_hide_what_the_proxy_added() {
        // nginx appends to the client's own line, bytes and all.
        let mut odd = HeaderMap::new();
        odd.insert(X_FORWARDED_FOR, HeaderValue::from_bytes("\u{e9}, 203.0.113.9".as_bytes()).unwrap());
        odd.insert(header::FORWARDED, HeaderValue::from_static("for=192.168.1.5;host=evil.example;proto=https"));
        let seen = Client::of(Some(ip("127.0.0.1")), &odd, &trusted("127.0.0.1"));
        assert_eq!(
            seen,
            Client {
                address: Some(ip("203.0.113.9")),
                via: Some(ip("127.0.0.1")),
                https: false,
                host: None,
                path_home: None,
                passed_on: true,
                address_outside: true
            }
        );
        // An odd node past the client is an unknown hop.
        odd.insert(X_FORWARDED_FOR, HeaderValue::from_bytes("203.0.113.9, \u{e9}".as_bytes()).unwrap());
        assert_eq!(Client::of(Some(ip("127.0.0.1")), &odd, &trusted("127.0.0.1")).address, Some(UNKNOWN_CLIENT));
        // nginx adds its element after a client's unclosed quote.
        let quote = client("127.0.0.1", "127.0.0.1", &[("forwarded", "for=192.168.1.5;host=\", for=203.0.113.9")]);
        assert_eq!(quote.address, Some(UNKNOWN_CLIENT));
        let mut forwarded = HeaderMap::new();
        forwarded.insert(header::FORWARDED, HeaderValue::from_bytes(b"for=\xff").unwrap());
        assert_eq!(Client::of(Some(ip("127.0.0.1")), &forwarded, &trusted("127.0.0.1")).address, Some(UNKNOWN_CLIENT));
    }

    #[test]
    fn a_trusted_proxy_may_name_another_than_the_client() {
        let passed_on = |list: &str, chain: &str, beside: Option<(&str, &str)>| {
            let mut pairs = vec![("x-forwarded-for", chain)];
            pairs.extend(beside);
            client("192.168.1.2", list, &pairs).passed_on
        };
        let list = "192.168.1.2, 192.168.1.3";
        // Past trusted proxies, and one that adds the client again.
        for chain in ["192.168.1.5", "192.168.1.5, 192.168.1.3", "192.168.1.5, 192.168.1.5"] {
            assert!(!passed_on(list, chain, None), "{chain}");
        }
        // Another before it, a trusted proxy too: that sent it nothing of
        // its client. Or only a trusted proxy.
        for chain in ["203.0.113.9, 192.168.1.5", "unknown, 192.168.1.5", "192.168.1.3, 192.168.1.5", "192.168.1.3"] {
            assert!(passed_on(list, chain, None), "{chain}");
        }
        // A trusted network may hold devices, whatever it should.
        for chain in ["192.168.1.5", "192.168.1.5, 192.168.1.3"] {
            assert!(!passed_on("192.168.1.0/24", chain, None), "{chain}");
        }
        for (name, value, another) in [
            ("x-real-ip", "192.168.1.5", false),
            ("x-real-ip", "192.168.1.3", false),
            ("x-real-ip", "203.0.113.9", true),
            ("x-real-ip", "203.0.113.9, 192.168.1.5", true),
            ("cf-connecting-ip", "2001:db8::9", true),
            ("forwarded", "for=192.168.1.5;proto=https", false),
            ("forwarded", "for=203.0.113.9, for=192.168.1.5", true),
            ("forwarded", "for=unknown", true),
            // It may be another proxy's, that doesn't say who asked it.
            ("forwarded", "proto=https;host=bosh.example", true),
            // A client's unclosed quote mustn't hide what's after it.
            ("forwarded", "for=192.168.1.5;host=\", for=203.0.113.9", true),
        ] {
            assert_eq!(passed_on(list, "192.168.1.5", Some((name, value))), another, "{name}: {value}");
        }
    }

    #[test]
    fn what_it_asked_for_comes_from_the_same_headers_as_its_address() {
        // A proxy that sends only Forwarded: the client's own
        // X-Forwarded-Proto and -Host aren't its word.
        let seen = client(
            "10.0.0.2",
            "10.0.0.2",
            &[
                ("x-forwarded-proto", "https"),
                ("x-forwarded-host", "other.example"),
                ("forwarded", "for=203.0.113.9;proto=http;host=media.example.org"),
            ],
        );
        assert_eq!(
            seen,
            Client {
                address: Some(ip("203.0.113.9")),
                via: Some(ip("10.0.0.2")),
                https: false,
                host: Some("media.example.org".into()),
                path_home: None,
                passed_on: false,
                address_outside: true,
            }
        );
    }

    #[test]
    fn the_scheme_and_host_asked_for() {
        let seen = client(
            "127.0.0.1",
            "127.0.0.1",
            &[
                ("x-forwarded-for", "203.0.113.9"),
                ("x-forwarded-proto", "https"),
                ("x-forwarded-host", "media.example.org, inner"),
            ],
        );
        assert!(seen.https);
        assert_eq!(seen.host.as_deref(), Some("media.example.org"));
        let odd = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-proto", "gopher")]);
        assert!(!odd.https);
    }

    #[tokio::test]
    async fn the_layer_gives_every_route_the_client() {
        use axum::body::Body;
        use axum::routing::get;
        use tower::ServiceExt;

        let router: Router = layer(
            Router::new().route("/", get(|client: Client| async move { client.address.unwrap().to_string() })),
            Proxies::configured(Context::system(), trusted("127.0.0.1"), SetBy::File),
        );
        let ask = |peer: &str, forwarded: &str| {
            let mut request =
                Request::builder().uri("/").header("x-forwarded-for", forwarded).body(Body::empty()).unwrap();
            request.extensions_mut().insert(ConnectInfo(SocketAddr::new(ip(peer), 50000)));
            router.clone().oneshot(request)
        };
        let text = |response: Response| async move {
            let bytes = axum::body::to_bytes(response.into_body(), 1024).await.unwrap();
            String::from_utf8(bytes.to_vec()).unwrap()
        };
        assert_eq!(text(ask("127.0.0.1", "203.0.113.9").await.unwrap()).await, "203.0.113.9");
        assert_eq!(text(ask("198.51.100.4", "192.168.1.5").await.unwrap()).await, "198.51.100.4");
    }

    async fn kept() -> (tempfile::TempDir, Proxies) {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        (dir, Proxies::kept(Context::system(), db).await.unwrap())
    }

    /// As [`kept`], its time moved by the test.
    async fn kept_at(clock: &Arc<ManualClock>) -> (tempfile::TempDir, Proxies) {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(1)));
        (dir, Proxies::kept(context, db).await.unwrap())
    }

    #[tokio::test]
    async fn a_proxy_that_adds_nothing_hides_its_clients_for_a_day_once_it_does() {
        let clock = Arc::new(ManualClock::at_unix_secs(1_000));
        let (_dir, proxies) = kept_at(&clock).await;
        let of = |peer: &str, list: &str, pairs: &[(&str, &str)]| client(peer, list, pairs);
        let there = of("192.168.1.2", "", &[]);
        let through = of("192.168.1.2", "192.168.1.2", &[("x-forwarded-for", "192.168.1.5")]);
        assert!(!proxies.hides_client(&there) && !proxies.hides_client(&through), "nothing came from it yet");
        proxies.note_https(ip("::ffff:192.168.1.2"));
        assert!(proxies.hides_client(&there) && proxies.hides_client(&through));
        assert!(!proxies.hides_client(&of("192.168.1.5", "", &[])), "another device");
        run(&clock, &proxies, NOTICED_FOR).await;
        assert!(proxies.hides_client(&there) && !proxies.hides_client(&through));
        run(&clock, &proxies, https::KEPT_FOR).await;
        assert!(!proxies.hides_client(&there));
    }

    /// A start of the server on `db`, whichever way it names its proxies.
    async fn started(clock: &Arc<ManualClock>, db: &Db) -> Proxies {
        let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(1)));
        let proxies = Proxies::configured(context, Trusted::default(), SetBy::File);
        proxies.remember_https(db.clone()).await.unwrap();
        proxies
    }

    /// The times kept, by address.
    async fn times(db: &Db) -> Vec<(String, i64)> {
        sqlx::query_as("SELECT address, at FROM proxies_https ORDER BY address").fetch_all(db.read()).await.unwrap()
    }

    fn row(address: &str, at: i64) -> (String, i64) {
        (address.to_owned(), at)
    }

    const HOUR: i64 = 3_600_000;

    /// The server running for `time`.
    async fn run(clock: &ManualClock, proxies: &Proxies, time: Duration) {
        let (mut left, step) = (time, Duration::from_secs(1800));
        proxies.keep_https().await;
        while !left.is_zero() {
            clock.advance(left.min(step));
            left = left.saturating_sub(step);
            proxies.keep_https().await;
        }
    }

    #[tokio::test]
    async fn where_https_pages_came_from_is_known_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let clock = Arc::new(ManualClock::at_unix_secs(0));
        let there = [client("192.168.1.2", "", &[]), client("fe80::5", "", &[])];
        let through = client("127.0.0.1", "127.0.0.1", &[("x-forwarded-for", "192.168.1.5")]);
        let proxies = started(&clock, &db).await;
        for peer in ["::ffff:192.168.1.2", "fe80::5", "127.0.0.1"] {
            proxies.note_https(ip(peer));
        }
        // Waits for the writing begun, and does what's left of it.
        proxies.keep_https().await;
        assert_eq!(times(&db).await, [row("127.0.0.1", 0), row("192.168.1.2", 0), row("fe80::5", 0)]);

        let proxies = started(&clock, &db).await;
        assert!(there.iter().chain([&through]).all(|client| proxies.hides_client(client)));
        assert!(!proxies.hides_client(&client("192.168.1.5", "", &[])), "another device");
        clock.advance(NOTICED_FOR);
        let proxies = started(&clock, &db).await;
        assert!(proxies.hides_client(&there[0]) && !proxies.hides_client(&through), "the times go on");
        // Too old to count, they're cleared.
        run(&clock, &proxies, https::KEPT_FOR - NOTICED_FOR - Duration::from_millis(1)).await;
        assert!(proxies.hides_client(&there[0]));
        assert_eq!(times(&db).await.len(), 3);
        run(&clock, &proxies, Duration::from_millis(1)).await;
        assert!(times(&db).await.is_empty() && !proxies.hides_client(&there[0]));
    }

    #[tokio::test]
    async fn an_address_is_written_again_only_once_an_hour() {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let clock = Arc::new(ManualClock::at_unix_secs(0));
        let proxies = started(&clock, &db).await;
        let peer = ip("192.168.1.2");
        let note = || proxies.0.https.note(peer, proxies.0.context.now_ms());
        assert!(note(), "new");
        proxies.keep_https().await;
        for _ in 0..59 {
            clock.advance(Duration::from_secs(60));
            assert!(!note());
            proxies.keep_https().await;
        }
        assert_eq!(times(&db).await, [row("192.168.1.2", 0)]);
        clock.advance(Duration::from_secs(60));
        assert!(note());
        assert!(!proxies.0.https.note(ip("192.168.1.3"), HOUR), "already asked for");
        proxies.keep_https().await;
        assert_eq!(times(&db).await, [row("192.168.1.2", HOUR), row("192.168.1.3", HOUR)]);
    }

    #[tokio::test]
    async fn while_they_cant_be_read_a_proxy_may_be_anywhere() {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let sql = async |sql: &'static str| {
            let mut tx = db.write().await.unwrap();
            sqlx::query(sql).execute(&mut *tx).await.unwrap();
            tx.commit().await.unwrap();
        };
        sql("INSERT INTO proxies_https (address, at) VALUES ('192.168.1.2', 0), ('192.168.1.3', 0), ('?', 0)").await;
        sql("ALTER TABLE proxies_https RENAME TO away").await;
        let context = Context::new(Arc::new(ManualClock::at_unix_secs(5)), Arc::new(SeededRandom::new(1)));
        let proxies = Proxies::configured(context, Trusted::default(), SetBy::File);
        let device = client("192.168.1.5", "", &[]);
        assert!(!proxies.hides_client(&device));
        assert!(proxies.remember_https(db.clone()).await.is_err());
        assert!(proxies.hides_client(&device));
        proxies.note_https(ip("192.168.1.2"));
        proxies.keep_https().await;
        assert!(proxies.hides_client(&device));
        sql("ALTER TABLE away RENAME TO proxies_https").await;
        proxies.keep_https().await;
        assert!(!proxies.hides_client(&device));
        assert!(proxies.hides_client(&client("192.168.1.3", "", &[])));
        assert_eq!(times(&db).await, [row("192.168.1.2", 5_000), row("192.168.1.3", 0)]);

        // One that couldn't be written is, at the next look.
        sql("ALTER TABLE proxies_https RENAME TO away").await;
        proxies.note_https(ip("192.168.1.4"));
        proxies.keep_https().await;
        sql("ALTER TABLE away RENAME TO proxies_https").await;
        proxies.keep_https().await;
        assert_eq!(times(&db).await.len(), 3);
    }

    #[tokio::test]
    async fn a_clock_that_is_wrong_for_a_while_loses_no_address() {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let (start, year) = (std::time::UNIX_EPOCH, Duration::from_secs(365 * 24 * 3600));
        let clock = Arc::new(ManualClock::new(start + year));
        let (peer, there) = (ip("192.168.1.2"), client("192.168.1.2", "", &[]));
        let proxies = started(&clock, &db).await;
        proxies.note_https(peer);
        proxies.keep_https().await;

        // A computer that starts without the time, and a page that comes
        // before it's learned.
        clock.set(start);
        let proxies = started(&clock, &db).await;
        assert!(proxies.hides_client(&there), "a time ahead counts as now");
        proxies.note_https(peer);
        proxies.keep_https().await;
        clock.set(start + year);
        proxies.keep_https().await;
        assert!(proxies.hides_client(&there));
        // One ahead for some minutes.
        clock.set(start + 2 * year);
        run(&clock, &proxies, Duration::from_secs(600)).await;
        clock.set(start + year);
        proxies.keep_https().await;
        assert!(proxies.hides_client(&there));
        assert_eq!(times(&db).await, [row("192.168.1.2", context::ms(year))]);
        // Set back for good, it ends like any other.
        clock.set(start);
        run(&clock, &proxies, Duration::from_secs(3600)).await;
        assert_eq!(times(&db).await, [row("192.168.1.2", HOUR)]);
        run(&clock, &proxies, https::KEPT_FOR).await;
        assert!(times(&db).await.is_empty() && !proxies.hides_client(&there));
    }

    #[tokio::test]
    async fn the_kept_list_changes_at_once_and_stays() {
        let (_dir, proxies) = kept().await;
        assert!(proxies.trusted().is_empty(), "none by default");
        let added = proxies.add("127.0.0.1, 172.18.0.0/16", &[], None, 1000).await.unwrap();
        assert_eq!(added.iter().map(ToString::to_string).collect::<Vec<_>>(), ["127.0.0.1", "172.18.0.0/16"]);
        assert!(proxies.trusted().contains(ip("172.18.3.4")));
        // A refusal adds none of what was typed.
        let refused = proxies.add("10.0.0.1, 127.0.0.1/32", &[], None, 1000).await.unwrap_err();
        assert!(matches!(refused, ProxiesError::Refused(Refused { why: Refusal::Listed, .. })), "{refused}");
        assert!(!proxies.trusted().contains(ip("10.0.0.1")));
        // Kept: read again as the server starts.
        let again = Proxies::kept(Context::system(), proxies.0.db.clone().unwrap()).await.unwrap();
        assert_eq!(again.trusted(), proxies.trusted());
        assert_eq!(proxies.remove("127.0.0.1/32").await.unwrap().to_string(), "127.0.0.1");
        assert!(!proxies.trusted().contains(ip("127.0.0.1")));
        assert!(matches!(proxies.remove("127.0.0.1").await, Err(ProxiesError::NotListed)));
        assert!(matches!(proxies.remove("nonsense").await, Err(ProxiesError::NotListed)));
    }

    #[tokio::test]
    async fn an_address_on_the_internet_needs_confirming() {
        let (_dir, proxies) = kept().await;
        let asked = proxies.add("127.0.0.1, 203.0.113.80", &[], None, 1000).await.unwrap_err();
        assert!(matches!(&asked, ProxiesError::OnTheInternet(public) if public.len() == 1), "{asked}");
        assert!(proxies.trusted().is_empty(), "none added");
        let by = Uuid::from_u128(7);
        proxies.add("127.0.0.1, 203.0.113.80", &[], Some(by), 2000).await.unwrap();
        let entries = proxies.entries();
        assert_eq!(entries[0].confirmed, None, "a local one needs no confirming");
        assert_eq!(entries[1].confirmed, Some(Confirmed { by, at: 2000 }));
    }

    #[tokio::test]
    async fn one_in_the_homes_own_ipv6_prefix_isnt_on_the_internet() {
        let (_dir, proxies) = kept().await;
        let home = ["2001:db8:1::/64".parse().unwrap()];
        proxies.add("2001:db8:1::5", &home, None, 0).await.unwrap();
        assert_eq!(proxies.entries()[0].confirmed, None);
        assert!(matches!(proxies.add("2001:db8:2::5", &home, None, 0).await, Err(ProxiesError::OnTheInternet(_))));
    }

    #[tokio::test]
    async fn one_written_by_hand_otherwise_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let mut tx = db.write().await.unwrap();
        sqlx::query("INSERT INTO proxies_trusted (network, added) VALUES ('127.0.0.1/32', 0)")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let proxies = Proxies::kept(Context::system(), db.clone()).await.unwrap();
        assert_eq!(proxies.trusted().to_string(), "127.0.0.1");
        proxies.remove("127.0.0.1").await.unwrap();
        assert!(proxies.trusted().is_empty());
        assert!(store::list(&db).await.unwrap().is_empty(), "gone from the database too");
    }

    #[test]
    fn an_ipv4_mapped_network_is_its_ipv4_one() {
        let mapped = ip("::ffff:192.168.1.10");
        assert_eq!(Network::new(mapped, 120).unwrap().to_string(), "192.168.1.0/24");
        assert_eq!(Network::new(mapped, 16).unwrap().to_string(), "::/16");
    }

    #[tokio::test]
    async fn a_configured_list_isnt_changed() {
        let proxies = Proxies::configured(Context::system(), trusted("127.0.0.1"), SetBy::Environment);
        let err = proxies.add("10.0.0.1", &[], None, 0).await.unwrap_err();
        assert!(matches!(err, ProxiesError::SetBy(SetBy::Environment)));
        assert!(matches!(proxies.remove("127.0.0.1").await, Err(ProxiesError::SetBy(_))));
        assert!(matches!(Proxies::default().add("10.0.0.1", &[], None, 0).await, Err(ProxiesError::NotKept)));
    }

    #[tokio::test]
    async fn each_entrys_last_request_and_a_proxy_not_named_are_noticed() {
        use axum::body::Body;
        use axum::routing::get;
        use tower::ServiceExt;

        let (_dir, proxies) = kept().await;
        proxies.add("172.18.0.0/16", &[], None, 0).await.unwrap();
        let router: Router = layer(Router::new().route("/", get(|| async { "" })), proxies.clone());
        let ask = |peer: &str, forwarded: bool| {
            let mut request = Request::builder().uri("/");
            if forwarded {
                request = request.header("x-forwarded-for", "203.0.113.9");
            }
            let mut request = request.body(Body::empty()).unwrap();
            request.extensions_mut().insert(ConnectInfo(SocketAddr::new(ip(peer), 50000)));
            router.clone().oneshot(request)
        };
        proxies.add("172.18.0.5", &[], None, 0).await.unwrap();
        assert_eq!(proxies.entries()[0].last_request, None);
        ask("172.18.0.5", true).await.unwrap();
        assert!(proxies.entries()[0].last_request.is_some());
        assert!(proxies.entries()[1].last_request.is_some(), "each entry holding it");
        // Anyone on the internet sending the headers isn't suggested.
        ask("198.51.100.4", true).await.unwrap();
        assert_eq!(proxies.noticed(), None);
        // Nor a nearby peer that sends none.
        ask("127.0.0.1", false).await.unwrap();
        assert_eq!(proxies.noticed(), None);
        ask("127.0.0.1", true).await.unwrap();
        assert_eq!(proxies.noticed(), Some(ip("127.0.0.1")));
        // Another isn't noticed while this one is.
        ask("192.168.1.2", true).await.unwrap();
        assert_eq!(proxies.noticed(), Some(ip("127.0.0.1")));
        // Trusted, it's no longer suggested.
        proxies.add("127.0.0.1", &[], None, 0).await.unwrap();
        assert_eq!(proxies.noticed(), None);
        // The other can be, now.
        ask("192.168.1.2", true).await.unwrap();
        assert_eq!(proxies.noticed(), Some(ip("192.168.1.2")));
    }

    #[tokio::test]
    async fn a_named_proxy_that_sends_no_forwarded_header_for_a_day_is_told() {
        let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
        let (_dir, proxies) = kept_at(&clock).await;
        let told = || {
            let entries = proxies.entries().into_iter();
            entries
                .flat_map(|e| e.sends_none.into_iter().map(move |ip| format!("{} at {ip}", e.network)))
                .collect::<Vec<_>>()
        };
        let through = |peer: &str, pairs: &[(&str, &str)]| {
            proxies.client(Some(ip(peer)), &headers(pairs));
        };
        proxies.add("127.0.0.1, 10.0.0.2, 172.18.0.0/16", &[], None, 0).await.unwrap();
        assert!(told().is_empty(), "nothing came through any yet");
        through("127.0.0.1", &[("user-agent", "Firefox")]);
        through("172.18.0.5", &[]);
        assert_eq!(told(), ["127.0.0.1 at 127.0.0.1", "172.18.0.0/16 at 172.18.0.5"]);
        // One that says something, though no address, would be noticed.
        through("10.0.0.2", &[("x-forwarded-proto", "https")]);
        // Another proxy in a network gives one.
        through("172.18.0.6", &[("x-forwarded-for", "203.0.113.9")]);
        assert_eq!(told(), ["127.0.0.1 at 127.0.0.1"]);

        // A browser on the proxy's own computer sends none, beside those that do.
        clock.advance(NOTICED_FOR / 2);
        through("10.0.0.2", &[]);
        assert_eq!(told(), ["127.0.0.1 at 127.0.0.1"]);
        clock.advance(NOTICED_FOR / 2);
        assert_eq!(told(), ["10.0.0.2 at 10.0.0.2", "127.0.0.1 at 127.0.0.1"], "not the network, whose last had one");

        // Kept as the list changes. While another entry names it too, removing one changes nothing.
        proxies.add("127.0.0.0/8", &[], None, 0).await.unwrap();
        through("127.0.0.1", &[]);
        assert_eq!(told(), ["10.0.0.2 at 10.0.0.2"]);
        // Another in the wider one is told of, whichever came last.
        through("127.0.0.9", &[]);
        through("127.0.0.1", &[]);
        assert_eq!(told(), ["10.0.0.2 at 10.0.0.2", "127.0.0.0/8 at 127.0.0.9"]);
        // The one left is told of at once, before another request.
        proxies.remove("127.0.0.1").await.unwrap();
        assert_eq!(told(), ["10.0.0.2 at 10.0.0.2", "127.0.0.0/8 at 127.0.0.1", "127.0.0.0/8 at 127.0.0.9"]);
        // However many there are, the latest are kept.
        for n in 10..30 {
            through(&format!("127.0.0.{n}"), &[]);
        }
        assert_eq!(told().len(), 1 + BARE_KEPT);

        // Noticed for sending them, and trusted for it: one without since is a browser beside it.
        through("192.168.1.2", &[("x-forwarded-for", "203.0.113.9")]);
        clock.advance(Duration::from_secs(1));
        proxies.add("192.168.1.2", &[], None, 0).await.unwrap();
        through("192.168.1.2", &[]);
        assert!(!told().iter().any(|t| t.starts_with("192.168.1.2")), "{:?}", told());
    }

    #[tokio::test]
    async fn a_check_of_the_servers_health_says_nothing_of_a_proxy_beside_it() {
        use axum::body::Body;
        use axum::routing::get;
        use tower::ServiceExt;

        let (_dir, proxies) = kept().await;
        proxies.add("127.0.0.1", &[], None, 0).await.unwrap();
        let routes = Router::new().route("/health/ready", get(|| async { "" })).route("/", get(|| async { "" }));
        let router: Router = layer(routes, proxies.clone());
        for (path, sends_none) in [("/health/ready", vec![]), ("/", vec![ip("127.0.0.1")])] {
            let mut request = Request::builder().uri(path).body(Body::empty()).unwrap();
            request.extensions_mut().insert(ConnectInfo(SocketAddr::new(ip("127.0.0.1"), 50000)));
            router.clone().oneshot(request).await.unwrap();
            assert_eq!(proxies.entries()[0].sends_none, sends_none, "{path}");
        }
    }

    #[tokio::test]
    async fn a_proxy_that_stopped_forwarding_is_suggested_for_a_day() {
        let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
        let (_dir, proxies) = kept_at(&clock).await;
        let mut headers = HeaderMap::new();
        headers.insert(X_FORWARDED_FOR, "203.0.113.9".parse().unwrap());
        let half = NOTICED_FOR / 2;

        proxies.client(Some(ip("192.168.1.2")), &headers);
        clock.advance(half);
        // Each request keeps it a day more; another's doesn't.
        proxies.client(Some(ip("192.168.1.2")), &headers);
        clock.advance(half);
        proxies.client(Some(ip("192.168.1.3")), &headers);
        assert_eq!(proxies.noticed(), Some(ip("192.168.1.2")));
        clock.advance(half);
        assert_eq!(proxies.noticed(), None);
        // Then another that forwards is.
        proxies.client(Some(ip("192.168.1.3")), &headers);
        assert_eq!(proxies.noticed(), Some(ip("192.168.1.3")));
    }
}
