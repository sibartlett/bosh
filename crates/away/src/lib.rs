//! Bosh's address ([remote.md](../../../specs/remote.md#one-address)): the one
//! HTTPS address the household uses at home and away, how it's reached,
//! and the two checks of it ([remote.md](../../../specs/remote.md#the-check)).
//!
//! - **The address** is kept in the database, set by the owner alone (the
//!   API's to enforce), unless the server's environment sets it. Setting
//!   another clears both checks' results.
//! - **The check from away** is one check open at a time, in memory: an id
//!   for the QR code, a short code to type instead, each working once, for
//!   10 minutes. A phone at home doesn't use it up, nor one through a proxy
//!   that hides where it is; one taken for a device at home, or a report,
//!   ends it. The result is kept, but one that only says a proxy hid the
//!   phone ends with what's wrong, or after a day.
//! - **The check from home** is a nonce the browser fetches the signed
//!   answer with at Bosh's address, so the server sees how that request
//!   arrived. A request from the internet when the browser is at home came
//!   the long way, and its address is learned as the home's.
//! - **The long way**: devices that reached Bosh's address from one of the
//!   home's public addresses this week, by name, in memory.
//!
//! What's said and to whom is the API's; this part keeps and decides.

mod daily;
pub mod name;
pub use daily::{Daily, Occasion, Resolution};
mod report;
pub mod sign;
mod store;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use context::Context;
use db::Db;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

pub use report::{AwayOutcome, AwayReport, EnoughFor, FoundBy, HomeOutcome, HomeReport, LongWayDevice, enough_for};
pub use sign::Signer;
pub use store::StoreError;

/// How long a check from away's id and code work.
pub const CHECK_FOR_MS: i64 = 10 * 60 * 1000;
/// How long a check from home waits for its browser.
const HOME_CHECK_FOR_MS: i64 = 2 * 60 * 1000;
/// Wrong codes typed while a check is open before it's closed: a code is
/// short, so it can't be guessed at from many addresses.
const WRONG_CODES_AT_MOST: u32 = 50;
/// Downloads of the 10 MB a check allows: a phone may try again.
const DOWNLOADS_AT_MOST: u32 = 3;
/// How long a result that only says a proxy hid the phone is kept.
const HIDDEN_FOR_MS: i64 = 24 * 60 * 60 * 1000;
/// Proxies remembered as putting an old pass in doubt, at most.
const DOUBTS_AT_MOST: usize = 8;
/// How long a device that came the long way is remembered.
const LONG_WAY_FOR_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Devices remembered as coming the long way, at most.
const LONG_WAY_AT_MOST: usize = 20;
/// Home's public addresses remembered, at most: the newest are kept.
const HOME_PUBLIC_AT_MOST: usize = 4;
/// How often one requester is noted the long way, at most.
const LONG_WAY_NOTED_EVERY_MS: i64 = 60_000;
/// Addresses whose requests are counted for the rate limits, at most.
const COUNTED_AT_MOST: usize = 4096;
/// The short code's letters: no 0 and O, 1 and I, 5 and S, 8 and B, 2 and Z.
const CODE_LETTERS: &[u8] = b"ACDEFGHJKMNPQRTUVWXY3479";

/// How Bosh's address is reached ([remote.md](../../../specs/remote.md#the-ways)).
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    /// No address: Bosh is reached on the home network alone.
    #[default]
    Home,
    /// Its own domain, pointed at the server in the home's DNS: HTTPS at
    /// home, and nothing away.
    HomeHttps,
    /// Tailscale Serve, inside the tailnet.
    Tailscale,
    /// Tailscale Funnel, on the internet.
    Funnel,
    /// A reverse proxy with a domain, on the internet.
    Proxy,
}

impl Way {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::HomeHttps => "home_https",
            Self::Tailscale => "tailscale",
            Self::Funnel => "funnel",
            Self::Proxy => "proxy",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Home, Self::HomeHttps, Self::Tailscale, Self::Funnel, Self::Proxy]
            .into_iter()
            .find(|way| way.as_str() == text)
    }

    /// Whether it puts the sign-in on the internet.
    pub fn on_internet(self) -> bool {
        matches!(self, Self::Funnel | Self::Proxy)
    }

    /// Whether it plays away from home, so the check from away applies.
    pub fn away(self) -> bool {
        matches!(self, Self::Tailscale | Self::Funnel | Self::Proxy)
    }

    /// Whether it's one of Tailscale's.
    pub fn tailscale(self) -> bool {
        matches!(self, Self::Tailscale | Self::Funnel)
    }
}

/// Bosh's address: how it's reached, and its name, which every way but
/// Home only has.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct Address {
    pub way: Way,
    pub name: Option<String>,
}

impl std::fmt::Display for Address {
    /// `bosh.example.com (proxy)`, for the log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.name.as_deref().unwrap_or("none"), self.way.as_str())
    }
}

impl Address {
    /// Whether the server looks the name up: not a Tailscale one, which
    /// only the tailnet finds, and the server's own DNS may not ask it.
    pub fn looked_up(&self) -> bool {
        self.name.is_some() && self.way != Way::Tailscale
    }

    fn elsewhere(&self, ips: &[IpAddr], home: &[IpAddr]) -> bool {
        self.way == Way::Proxy
            && !home.is_empty()
            && !ips.is_empty()
            && ips.iter().all(|ip| public(*ip) && !home.contains(ip))
    }

    /// The address with its scheme: `https://bosh.example.com`.
    pub fn url(&self) -> Option<String> {
        self.name.as_ref().map(|name| format!("https://{name}"))
    }

    /// Whether `host`, as a request asked for it, is this address. A host
    /// without a port matches a name with one, as a proxy that passes on
    /// `$host` drops the port.
    pub fn is(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        self.name.as_deref().is_some_and(|name| match name.split_once(':') {
            // A name on its own port: that port, or none.
            Some((bare, _)) => host == name || host == bare,
            // A name on 443: HTTPS's port, said or not.
            None => host.strip_suffix(":443").unwrap_or(&host) == name,
        })
    }
}

/// Where a check from away stands.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Waiting for a phone.
    Waiting,
    /// A phone reached Bosh from home: it's to turn Wi-Fi off and try again.
    AtHome,
    /// A phone came through a proxy that hides where it is: the result says
    /// so, and the phone may try again.
    ThroughProxy,
    /// A phone is checking.
    Running,
}

/// The check from away open now.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct OpenCheck {
    /// The check's id, for the QR code's link.
    pub id: String,
    /// The short code to type instead: `KQ7-4F2`.
    pub code: String,
    /// When its code was shown, or last shown again, in milliseconds since
    /// 1970: how long no phone has come is counted from here.
    pub opened_at: i64,
    /// When its id and code stop working.
    pub until: i64,
    pub phase: Phase,
    /// A phone that came through a proxy has its page open: it can check
    /// again there, without scanning.
    pub again: bool,
}

/// Everything Settings shows.
#[derive(Debug, Clone)]
pub struct View {
    pub address: Address,
    /// The profile that saved the one Settings has, and when.
    pub set_by: Option<Uuid>,
    pub set_at: Option<i64>,
    pub away: Option<AwayReport>,
    pub home: Option<HomeReport>,
    pub open: Option<OpenCheck>,
    pub daily: Option<Daily>,
    pub home_public: Vec<IpAddr>,
}

/// What the name led to, as the API looked it up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// These addresses.
    Found(Vec<IpAddr>),
    /// It isn't found.
    NotFound,
    /// Not looked up (a Tailscale name, which only the tailnet finds), or
    /// the lookup failed for another reason.
    Skipped,
}

/// Where a phone that opened the check page is, as the API places it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneAt {
    /// On the server's own home network.
    Lan,
    /// Not on it, but counted as home: outside taken for home.
    CountsHome,
    /// Not known: it came through this proxy, which Bosh doesn't trust.
    Untrusted(IpAddr),
    /// Not known: it came through this trusted proxy, which gave no address
    /// for it.
    Silent(IpAddr),
    /// Away.
    Away,
}

/// What a phone found, as its page reports it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhoneReport {
    pub round_trip_ms: u32,
    pub mbps: f64,
    /// Whether the answer's signature was this server's, where the page
    /// had the key to check it with.
    pub signed: Option<bool>,
    /// Profiles `/Users/Public` listed from there.
    pub listed: u32,
}

/// What a phone that opened the check page is told.
#[derive(Debug, Clone, PartialEq)]
pub enum PhoneStarted {
    /// It's to check: the check's id, and the address checked.
    Check { id: String, name: String },
    /// It's at home: Wi-Fi off, and again. The check stays open.
    AtHome { name: String },
    /// It was taken for a device at home: the check is done.
    TakenForHome { name: String, seen: IpAddr },
    /// It came through a proxy Bosh doesn't trust. The check stays open.
    ThroughProxy { name: String },
    /// It came through a trusted proxy that gave no address for it. The
    /// check stays open.
    ProxySilent { name: String },
}

/// Why a phone's page was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PhoneRefused {
    /// No check open has that id or code.
    #[error("no check has that id or code")]
    Unknown,
    /// Its check was used, or ran out.
    #[error("that check was used or ran out")]
    Expired,
}

/// What the owner said the phone showed, when none got through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Told {
    /// It couldn't open the page.
    Unreachable,
    /// It couldn't find the name.
    NotFound,
    /// It warned about the certificate.
    Certificate,
    /// Something else opened.
    OtherServer,
}

/// How the check from home's request arrived at Bosh's address, as the
/// API reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrival {
    /// The client, as the server believes it.
    pub client: Option<IpAddr>,
    /// The named proxy it came through.
    pub via: Option<IpAddr>,
    /// A nearby peer that isn't named but sent forwarded headers.
    pub untrusted: Option<IpAddr>,
    /// The named proxy it came through, when it gave no address for it.
    pub silent: Option<IpAddr>,
    pub network: ArrivalNetwork,
    /// Whether `client` is the home's own address if it came the long way:
    /// false when a named proxy gave no address, or a peer Bosh doesn't
    /// name forwarded the request (a public proxy's edge isn't the home).
    pub learnable: bool,
}

/// Where the check from home's request came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrivalNetwork {
    /// The home network, as playback counts it.
    Home,
    /// Tailscale's range.
    Tailscale,
    /// The internet.
    Public,
    /// A private network that isn't the home's.
    Private,
}

/// What may be asked of the public routes, each limited per address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Limited {
    /// The signed answer: 30 a minute.
    Answer,
    /// Opening a check by its id or code: 10 a minute.
    Phone,
}

impl Limited {
    fn per_minute(self) -> u32 {
        match self {
            Self::Answer => 30,
            Self::Phone => 10,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AwayError {
    /// Bosh's address isn't set.
    #[error("Bosh's address isn't set")]
    NotSet,
    /// The server's environment sets it.
    #[error("the server's environment sets Bosh's address")]
    Configured,
    /// The way in use doesn't play away, so there's no check from away.
    #[error("Bosh's address isn't reached from away")]
    NotAway,
    /// No check from home waits with that nonce.
    #[error("that check from home isn't waiting")]
    Gone,
    #[error(transparent)]
    Store(#[from] StoreError),
}

struct Open {
    check: OpenCheck,
    /// The proxy Bosh doesn't trust that a phone came through with it:
    /// trusting that one, once, starts its time again.
    untrusted: Option<IpAddr>,
    wrong_codes: u32,
    downloads: u32,
}

struct HomeCheck {
    nonce: String,
    name: String,
    started: i64,
    /// The trusted proxy that gave no address for the browser that started it.
    hidden_by: Option<IpAddr>,
    arrival: Option<Arrival>,
}

struct Inner {
    db: Db,
    context: Context,
    signer: Signer,
    /// The address the server's environment sets, over the one kept.
    configured: Option<Address>,
    kept: RwLock<store::Kept>,
    /// Held across a change's write, so changes land one at a time.
    writing: tokio::sync::Mutex<()>,
    open: Mutex<Option<Open>>,
    homes: Mutex<Vec<HomeCheck>>,
    long_way: Mutex<Vec<LongWayDevice>>,
    /// When each requester the long way was last noted, by a key the server gives.
    long_way_noted: Mutex<HashMap<u64, i64>>,
    counted: Mutex<HashMap<(IpAddr, Limited), (i64, u32)>>,
}

/// Bosh's address and its checks. Cheap to clone.
#[derive(Clone)]
pub struct Away(Arc<Inner>);

/// Whether a result found `at` is less than `HIDDEN_FOR_MS` old. One in
/// the future was before the clock was set back.
fn lately(at: i64, now: i64) -> bool {
    (0..HIDDEN_FOR_MS).contains(&(now - at))
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Away {
    /// Bosh's address as kept in `db`, its answers signed by `signer`.
    pub async fn open(db: Db, context: Context, signer: Signer) -> Result<Self, StoreError> {
        Ok(Self::with_configured(db, context, signer, None).await?.0)
    }

    /// As [`Self::open`], with the address the server's environment sets,
    /// if it does: it's used over the one saved, which stays as it is. Also
    /// the address in use at the last start, when it was another.
    pub async fn with_configured(
        db: Db,
        context: Context,
        signer: Signer,
        configured: Option<Address>,
    ) -> Result<(Self, Option<Address>), StoreError> {
        let (kept, before) = store::start(&db, configured.as_ref()).await?;
        let away = Self(Arc::new(Inner {
            db,
            context,
            signer,
            configured,
            kept: RwLock::new(kept),
            writing: tokio::sync::Mutex::new(()),
            open: Mutex::new(None),
            homes: Mutex::new(Vec::new()),
            long_way: Mutex::new(Vec::new()),
            long_way_noted: Mutex::new(HashMap::new()),
            counted: Mutex::new(HashMap::new()),
        }));
        Ok((away, before))
    }

    fn kept(&self) -> store::Kept {
        self.0.kept.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Writes `change` of what's kept, then keeps it in memory.
    async fn change(&self, change: impl FnOnce(&mut store::Kept)) -> Result<store::Kept, StoreError> {
        let _writing = self.0.writing.lock().await;
        let mut kept = self.kept();
        change(&mut kept);
        store::write(&self.0.db, &kept, self.0.configured.as_ref()).await?;
        *self.0.kept.write().unwrap_or_else(PoisonError::into_inner) = kept.clone();
        Ok(kept)
    }

    fn now(&self) -> i64 {
        self.0.context.now_ms()
    }

    /// The address in use, with `kept` kept.
    fn in_use<'a>(&'a self, kept: &'a store::Kept) -> &'a Address {
        self.0.configured.as_ref().unwrap_or(&kept.address)
    }

    /// Bosh's address now.
    pub fn address(&self) -> Address {
        self.in_use(&self.0.kept.read().unwrap_or_else(PoisonError::into_inner)).clone()
    }

    /// Whether the server's environment sets it, so it can't be set here.
    pub fn configured(&self) -> bool {
        self.0.configured.is_some()
    }

    /// The key the signed answer is signed with.
    pub fn signer(&self) -> &Signer {
        &self.0.signer
    }

    /// Everything Settings shows.
    pub fn view(&self) -> View {
        let kept = self.kept();
        let open = self.open_now();
        View {
            address: self.in_use(&kept).clone(),
            set_by: kept.set_by,
            set_at: kept.set_at,
            away: kept.away,
            home: kept.home,
            open,
            home_public: kept.home_public,
            daily: kept.daily,
        }
    }

    /// The check open now, once those run out are closed.
    fn open_now(&self) -> Option<OpenCheck> {
        let now = self.now();
        let mut open = lock(&self.0.open);
        if open.as_ref().is_some_and(|o| o.check.until <= now) {
            *open = None;
        }
        open.as_ref().map(|o| o.check.clone())
    }

    /// Sets Bosh's address, `by` the owner. The same address the same way
    /// changes nothing and keeps the checks (false); another clears them,
    /// and closes any check open. Refused while the environment sets it.
    pub async fn set(&self, address: Address, by: Uuid) -> Result<bool, AwayError> {
        if self.configured() {
            return Err(AwayError::Configured);
        }
        let address = match address.way {
            Way::Home => Address::default(),
            _ => address,
        };
        if self.address() == address {
            return Ok(false);
        }
        let now = self.now();
        self.change(|kept| {
            kept.address = address;
            kept.set_by = Some(by);
            kept.set_at = Some(now);
            kept.clear_checks();
        })
        .await?;
        *lock(&self.0.open) = None;
        lock(&self.0.homes).clear();
        lock(&self.0.long_way).clear();
        Ok(true)
    }

    /// Whether `ip` may ask for `what` again this minute: each address has
    /// its own count, an IPv6 one by its /64 (a device's network).
    pub fn allow(&self, ip: IpAddr, what: Limited) -> bool {
        let ip = match ip.to_canonical() {
            IpAddr::V6(v6) => IpAddr::V6((u128::from(v6) & !u128::from(u64::MAX)).into()),
            v4 => v4,
        };
        let minute = self.now().div_euclid(60_000);
        let mut counted = lock(&self.0.counted);
        if counted.len() >= COUNTED_AT_MOST {
            counted.retain(|_, (at, _)| *at == minute);
            // Still full this minute: the least used that's under its limit
            // goes, so a newcomer isn't refused and none at its limit starts over.
            if counted.len() >= COUNTED_AT_MOST && !counted.contains_key(&(ip, what)) {
                let gone = counted
                    .iter()
                    .filter(|((_, w), (_, n))| *n < w.per_minute())
                    .min_by_key(|(_, (_, n))| *n)
                    .map(|(key, _)| *key);
                match gone {
                    Some(gone) => {
                        counted.remove(&gone);
                    }
                    None => return false,
                }
            }
        }
        let entry = counted.entry((ip, what)).or_insert((minute, 0));
        if entry.0 != minute {
            *entry = (minute, 0);
        }
        entry.1 += 1;
        entry.1 <= what.per_minute()
    }

    // The check from away ---------------------------------------------------

    /// Starts a check from away: the name looked up first, unless `force`
    /// (the owner checks from a phone anyway). A name that isn't found
    /// ends it at once; for a reverse proxy, one that leads only to public
    /// addresses that aren't the home's ends it as a caution. Otherwise a
    /// check opens, in place of any open.
    pub async fn start_away(&self, lookup: Lookup, force: bool) -> Result<View, AwayError> {
        let address = self.address();
        let Some(name) = address.name.clone() else { return Err(AwayError::NotSet) };
        if !address.way.away() {
            return Err(AwayError::NotAway);
        }
        if !force {
            let home_public = self.0.kept.read().unwrap_or_else(PoisonError::into_inner).home_public.clone();
            let found = match lookup {
                Lookup::NotFound => Some((AwayOutcome::NotFound, Vec::new())),
                Lookup::Found(addresses) if address.elsewhere(&addresses, &home_public) => {
                    Some((AwayOutcome::Elsewhere, addresses.iter().map(ToString::to_string).collect()))
                }
                _ => None,
            };
            if let Some((outcome, leads_to)) = found {
                *lock(&self.0.open) = None;
                let report = AwayReport { leads_to, ..AwayReport::new(outcome, FoundBy::Lookup, self.now(), name) };
                self.change(|kept| kept.away = Some(report)).await?;
                return Ok(self.view());
            }
        }
        let now = self.now();
        let check = OpenCheck {
            id: self.random_id(),
            code: self.random_code(),
            opened_at: now,
            until: now + CHECK_FOR_MS,
            phase: Phase::Waiting,
            again: false,
        };
        *lock(&self.0.open) = Some(Open { check, untrusted: None, wrong_codes: 0, downloads: 0 });
        Ok(self.view())
    }

    /// Closes the check open, if any: the last result stands.
    pub fn cancel_away(&self) {
        *lock(&self.0.open) = None;
    }

    /// Puts the check that a phone reached from home, or through a proxy
    /// that hid it, back to waiting, to show its code again. Its time isn't
    /// started again.
    pub fn show_again(&self) {
        let now = self.now();
        if let Some(open) = lock(&self.0.open).as_mut()
            && matches!(open.check.phase, Phase::AtHome | Phase::ThroughProxy)
        {
            open.check.phase = Phase::Waiting;
            open.check.opened_at = now;
        }
    }

    /// The owner just trusted proxies, those `trusted` holds: when the open
    /// check's phone came through one of them, its 10 minutes start again,
    /// once, as the phone is to try again. Its counts of wrong codes and
    /// downloads go on.
    pub fn proxy_trusted(&self, trusted: impl Fn(IpAddr) -> bool) {
        let now = self.now();
        if let Some(open) = lock(&self.0.open).as_mut()
            && open.check.until > now
            && open.check.phase == Phase::ThroughProxy
            && open.untrusted.take_if(|proxy| trusted(*proxy)).is_some()
        {
            (open.check.opened_at, open.check.until) = (now, now + CHECK_FOR_MS);
        }
    }

    /// Drops the results a proxy's trust ends, going by the proxies
    /// `trusted` now: that a phone or this browser came through one Bosh
    /// didn't trust, once it does; that a trusted one hid the phone, once
    /// it isn't trusted; either of the phone's after a day; and a pass that
    /// was in doubt for a proxy, once that's trusted. Such a pass is put in
    /// doubt for the one `noticed`.
    pub async fn settle(&self, trusted: impl Fn(IpAddr) -> bool, noticed: Option<IpAddr>) -> Result<(), StoreError> {
        let now = self.now();
        let settled = |kept: &mut store::Kept| {
            kept.away.take_if(|away| match away.outcome {
                AwayOutcome::UntrustedProxy | AwayOutcome::ProxySilent => {
                    let silent = away.outcome == AwayOutcome::ProxySilent;
                    let stands = away.through().is_some_and(|proxy| trusted(proxy) == silent);
                    !stands || !lately(away.at, now)
                }
                _ if away.unplaced_pass() => {
                    if away.doubts.iter().any(|proxy| proxy.parse().is_ok_and(&trusted)) {
                        return true;
                    }
                    if let Some(noticed) = noticed.map(|ip| ip.to_string())
                        && !away.doubts.contains(&noticed)
                    {
                        away.doubts.push(noticed);
                        let over = away.doubts.len().saturating_sub(DOUBTS_AT_MOST);
                        away.doubts.drain(..over);
                    }
                    false
                }
                _ => false,
            });
            kept.home.take_if(|home| match home.outcome {
                HomeOutcome::Proxy => home.through().is_some_and(&trusted),
                HomeOutcome::ProxySilent => !home.through().is_some_and(&trusted) || !lately(home.at, now),
                _ => false,
            });
        };
        let before = self.kept();
        let mut after = before.clone();
        settled(&mut after);
        if (&after.away, &after.home) != (&before.away, &before.home) {
            self.change(settled).await?;
        }
        Ok(())
    }

    /// A request at Bosh's address came through a trusted proxy that gave
    /// no address for it: a pass from before Bosh asked where its phone was
    /// is set aside, until the next check's result.
    pub async fn doubt_old_pass(&self) -> Result<(), StoreError> {
        self.change(|kept| {
            if let Some(away) = kept.away.as_mut().filter(|away| away.unplaced_pass()) {
                away.doubted = true;
            }
        })
        .await?;
        Ok(())
    }

    /// The owner trusted a proxy: a pass from before Bosh asked where its
    /// phone was may have come through it, noticed or not, so it goes.
    pub async fn forget_old_pass(&self) -> Result<(), StoreError> {
        let kept = self.kept();
        if kept.away.is_some_and(|away| away.unplaced_pass()) {
            self.change(|kept| drop(kept.away.take_if(|away| away.unplaced_pass()))).await?;
        }
        Ok(())
    }

    /// Whether there's such a pass, not set aside yet: asked of every
    /// request through a trusted proxy that gives no address.
    pub fn old_pass_stands(&self) -> bool {
        let kept = self.0.kept.read().unwrap_or_else(PoisonError::into_inner);
        kept.away.as_ref().is_some_and(|away| away.unplaced_pass() && !away.doubted)
    }

    /// The proxy Bosh doesn't trust that the last phone came through, while
    /// that result is kept.
    pub fn untrusted(&self) -> Option<IpAddr> {
        let now = self.now();
        let kept = self.0.kept.read().unwrap_or_else(PoisonError::into_inner);
        let came = |away: &&AwayReport| away.outcome == AwayOutcome::UntrustedProxy && lately(away.at, now);
        kept.away.as_ref().filter(came)?.through()
    }

    /// The owner says what the phone showed, as no phone got through: the
    /// check open closes with that failure.
    pub async fn told(&self, told: Told) -> Result<View, AwayError> {
        let Some(name) = self.address().name else { return Err(AwayError::NotSet) };
        *lock(&self.0.open) = None;
        let outcome = match told {
            Told::Unreachable => AwayOutcome::Unreachable,
            Told::NotFound => AwayOutcome::NotFound,
            Told::Certificate => AwayOutcome::Certificate,
            Told::OtherServer => AwayOutcome::OtherServer,
        };
        let report = AwayReport::new(outcome, FoundBy::Told, self.now(), name);
        self.change(|kept| kept.away = Some(report)).await?;
        Ok(self.view())
    }

    /// A phone opened the check page with `key`, the check's id or its
    /// short code, from `at`. At home it's told so, and the check stays
    /// open, as it does through a proxy that hides where the phone is;
    /// taken for a device at home, the check ends; away, it checks.
    pub async fn phone_start(&self, key: &str, ip: IpAddr, at: PhoneAt) -> Result<PhoneStarted, PhoneRefused> {
        let name = self.address().name.ok_or(PhoneRefused::Unknown)?;
        // Through a proxy that hides the phone, `ip` isn't the phone's.
        let hidden = matches!(at, PhoneAt::Untrusted(_) | PhoneAt::Silent(_));
        let at = if !hidden && self.is_home_public(ip) { PhoneAt::Lan } else { at };
        let now = self.now();
        let found = |outcome| AwayReport::new(outcome, FoundBy::Phone, now, name.clone());
        let through = |outcome, proxy: IpAddr| AwayReport { proxy: Some(proxy.to_string()), ..found(outcome) };
        let was;
        let (id, report, started) = {
            let mut guard = lock(&self.0.open);
            names_open(&mut guard, key)?;
            let Some(open) = guard.as_mut() else { return Err(PhoneRefused::Unknown) };
            if open.check.until <= now || open.check.phase == Phase::Running {
                // A check runs once: a second phone, or the same one again, shows a new code.
                if open.check.until <= now {
                    *guard = None;
                }
                return Err(PhoneRefused::Expired);
            }
            if !hidden {
                open.check.again = false;
                open.untrusted = None;
            }
            let id = open.check.id.clone();
            was = (open.check.opened_at, open.check.phase);
            match at {
                PhoneAt::Lan => {
                    open.check.phase = Phase::AtHome;
                    return Ok(PhoneStarted::AtHome { name });
                }
                PhoneAt::Away => {
                    open.check.phase = Phase::Running;
                    return Ok(PhoneStarted::Check { id, name });
                }
                PhoneAt::CountsHome => {
                    *guard = None;
                    let seen = ip.to_canonical();
                    let report = AwayReport { seen: Some(seen.to_string()), ..found(AwayOutcome::TakenForHome) };
                    (id, report, PhoneStarted::TakenForHome { name: name.clone(), seen })
                }
                // The code hides once the result that says why is kept, below.
                PhoneAt::Untrusted(proxy) => {
                    let started = PhoneStarted::ThroughProxy { name: name.clone() };
                    (id, through(AwayOutcome::UntrustedProxy, proxy), started)
                }
                PhoneAt::Silent(proxy) => {
                    (id, through(AwayOutcome::ProxySilent, proxy), PhoneStarted::ProxySilent { name: name.clone() })
                }
            }
        };
        if let Err(err) = self.change(|kept| kept.away = Some(report)).await {
            tracing::error!("the check from away's result can't be kept: {err}");
        } else if hidden && let Some(open) = lock(&self.0.open).as_mut().filter(|open| open.check.id == id) {
            // Another phone may have started the check meanwhile, or the owner shown its code again: that stands.
            // One hidden too leaves the last result kept, so its proxy.
            if open.check.opened_at == was.0 && [was.1, Phase::ThroughProxy].contains(&open.check.phase) {
                open.check.phase = Phase::ThroughProxy;
                open.check.again = true;
                open.untrusted = if let PhoneAt::Untrusted(proxy) = at { Some(proxy) } else { None };
            }
        }
        Ok(started)
    }

    /// Whether the phone checking with `id` may download the 10 MB now:
    /// only while its check runs, a few times.
    pub fn may_download(&self, id: &str) -> bool {
        let now = self.now();
        let mut open = lock(&self.0.open);
        match open.as_mut() {
            Some(open)
                if open.check.id == id
                    && open.check.phase == Phase::Running
                    && open.check.until > now
                    && open.downloads < DOWNLOADS_AT_MOST =>
            {
                open.downloads += 1;
                true
            }
            _ => false,
        }
    }

    /// A phone opened the check `key` names at another name for this
    /// server: Bosh's address, to send it there, where `key` names the
    /// check open (a wrong code counts as a guess, as at the address).
    pub fn phone_elsewhere(&self, key: &str) -> Result<String, PhoneRefused> {
        let name = self.address().name.ok_or(PhoneRefused::Unknown)?;
        names_open(&mut lock(&self.0.open), key)?;
        Ok(name)
    }

    /// The phone checking with `id` reports: the check ends, and its
    /// result is kept.
    pub async fn phone_report(&self, id: &str, found: PhoneReport) -> Result<AwayReport, PhoneRefused> {
        let name = self.address().name.ok_or(PhoneRefused::Unknown)?;
        {
            let mut open = lock(&self.0.open);
            match open.as_ref() {
                Some(o) if o.check.id == id && o.check.phase == Phase::Running && o.check.until > self.now() => {
                    *open = None;
                }
                Some(o) if o.check.id == id => return Err(PhoneRefused::Expired),
                _ => return Err(PhoneRefused::Unknown),
            }
        }
        let mbps = if found.mbps.is_finite() { found.mbps.clamp(0.0, 100_000.0) } else { 0.0 };
        let outcome = if found.signed == Some(false) {
            AwayOutcome::OtherServer
        } else if found.listed > 0 {
            AwayOutcome::TakenForHome
        } else if enough_for(mbps) < EnoughFor::P1080 {
            AwayOutcome::Slow
        } else {
            AwayOutcome::Passed
        };
        let report = AwayReport {
            round_trip_ms: Some(found.round_trip_ms.min(600_000)),
            mbps: Some((mbps * 10.0).round() / 10.0),
            signed: found.signed,
            ..AwayReport::new(outcome, FoundBy::Phone, self.now(), name)
        };
        let kept = report.clone();
        if let Err(err) = self.change(|k| k.away = Some(kept)).await {
            tracing::error!("the check from away's result can't be kept: {err}");
        }
        Ok(report)
    }

    // The check from home ---------------------------------------------------

    /// Starts a check from home: the nonce the browser fetches the signed
    /// answer at Bosh's address with. `hidden_by` is the trusted proxy that gave no address for the browser
    /// asking, which may then be away.
    pub fn start_home(&self, hidden_by: Option<IpAddr>) -> Result<String, AwayError> {
        let Some(name) = self.address().name else { return Err(AwayError::NotSet) };
        let nonce = self.random_id();
        let now = self.now();
        let mut homes = lock(&self.0.homes);
        homes.retain(|h| h.started + HOME_CHECK_FOR_MS > now);
        // A few at once: other administrators may check too.
        if homes.len() >= 8 {
            homes.remove(0);
        }
        homes.push(HomeCheck { nonce: nonce.clone(), name, started: now, hidden_by, arrival: None });
        Ok(nonce)
    }

    /// The signed answer was asked for with `nonce`: if a check from home
    /// waits with it, how the request arrived is noted (the first time).
    pub fn arrived(&self, nonce: &str, arrival: Arrival) {
        let now = self.now();
        let mut homes = lock(&self.0.homes);
        if let Some(home) = homes.iter_mut().find(|h| h.nonce == nonce && h.started + HOME_CHECK_FOR_MS > now)
            && home.arrival.is_none()
        {
            home.arrival = Some(arrival);
        }
    }

    /// The browser of the check from home with `nonce` is done: whether it
    /// `reached` the name, and how its request arrived. A request from the
    /// internet came the long way, and its address is learned as the home's.
    pub async fn finish_home(&self, nonce: &str, reached: bool) -> Result<HomeReport, AwayError> {
        let home = {
            let mut homes = lock(&self.0.homes);
            let at = homes.iter().position(|h| h.nonce == nonce).ok_or(AwayError::Gone)?;
            homes.remove(at)
        };
        if self.address().name.as_deref() != Some(home.name.as_str()) {
            return Err(AwayError::Gone);
        }
        let arrival = home.arrival.filter(|_| reached);
        // The trusted proxy that hid this browser: from the answer's own
        // request, else from the one that started the check when the answer's
        // came from the internet, which is then no sign of the long way.
        let silent = arrival
            .filter(|a| a.untrusted.is_none())
            .and_then(|a| a.silent.or(home.hidden_by.filter(|_| a.network == ArrivalNetwork::Public)));
        let outcome = match arrival {
            _ if silent.is_some() => HomeOutcome::ProxySilent,
            None => HomeOutcome::Unreachable,
            Some(a) if a.untrusted.is_some() => HomeOutcome::Proxy,
            Some(a) => match a.network {
                ArrivalNetwork::Home => HomeOutcome::Passed,
                ArrivalNetwork::Tailscale => HomeOutcome::Tailscale,
                ArrivalNetwork::Public => HomeOutcome::LongWay,
                ArrivalNetwork::Private => HomeOutcome::OtherNetwork,
            },
        };
        let learned = arrival.filter(|a| outcome == HomeOutcome::LongWay && a.learnable).and_then(|a| a.client);
        if outcome == HomeOutcome::Passed {
            // Fixed: those noted before came the long way before the fix.
            lock(&self.0.long_way).clear();
            lock(&self.0.long_way_noted).clear();
        }
        let report = HomeReport {
            outcome,
            at: self.now(),
            name: home.name,
            from: arrival.filter(|_| silent.is_none()).and_then(|a| a.client).map(|ip| ip.to_string()),
            via: arrival.and_then(|a| a.via).map(|ip| ip.to_string()),
            proxy: arrival.and_then(|a| a.untrusted).or(silent).map(|ip| ip.to_string()),
            long_way: self.long_way(),
        };
        let kept = report.clone();
        self.change(|k| {
            if let Some(ip) = learned
                && !k.home_public.contains(&ip)
            {
                k.home_public.push(ip);
                let over = k.home_public.len().saturating_sub(HOME_PUBLIC_AT_MOST);
                k.home_public.drain(..over);
            }
            k.home = Some(kept);
        })
        .await?;
        Ok(report)
    }

    /// Whether `ip` is one of the home's public addresses, as learned.
    pub fn is_home_public(&self, ip: IpAddr) -> bool {
        self.0.kept.read().unwrap_or_else(PoisonError::into_inner).home_public.contains(&ip.to_canonical())
    }

    /// Whether the requester `key` (its address and how it names itself,
    /// hashed) is due to be noted the long way: at most once a minute, so
    /// a TV playing the long way isn't noted at every segment.
    pub fn long_way_due(&self, key: u64) -> bool {
        let now = self.now();
        let mut noted = lock(&self.0.long_way_noted);
        noted.retain(|_, at| *at + LONG_WAY_NOTED_EVERY_MS > now);
        if noted.contains_key(&key) || noted.len() >= COUNTED_AT_MOST {
            return false;
        }
        noted.insert(key, now);
        true
    }

    /// `device` reached Bosh's address the long way, now.
    pub fn note_long_way(&self, device: String) {
        let now = self.now();
        let mut devices = lock(&self.0.long_way);
        devices.retain(|d| d.device != device && d.at + LONG_WAY_FOR_MS > now);
        devices.insert(0, LongWayDevice { device, at: now });
        devices.truncate(LONG_WAY_AT_MOST);
    }

    /// The devices that came the long way this week, the latest first.
    pub fn long_way(&self) -> Vec<LongWayDevice> {
        let now = self.now();
        lock(&self.0.long_way).iter().filter(|d| d.at + LONG_WAY_FOR_MS > now).cloned().collect()
    }

    /// The devices that came the long way this week: those `kept` with a
    /// report (which outlast a restart) and those noted since, the latest first.
    pub fn long_way_with(&self, kept: &[LongWayDevice]) -> Vec<LongWayDevice> {
        let now = self.now();
        let mut devices = self.long_way();
        for device in kept {
            if device.at + LONG_WAY_FOR_MS > now && !devices.iter().any(|d| d.device == device.device) {
                devices.push(device.clone());
            }
        }
        devices.sort_by_key(|d| std::cmp::Reverse(d.at));
        devices.truncate(LONG_WAY_AT_MOST);
        devices
    }

    fn random_id(&self) -> String {
        use base64::Engine;
        let mut bytes = [0; 16];
        self.0.context.random().fill(&mut bytes);
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    }

    fn random_code(&self) -> String {
        // Bytes past the last whole run of the letters are drawn again, so each letter comes alike.
        let whole = 256 / CODE_LETTERS.len() * CODE_LETTERS.len();
        let mut letters = String::with_capacity(7);
        while letters.len() < 6 {
            let mut bytes = [0; 16];
            self.0.context.random().fill(&mut bytes);
            for b in bytes.iter().map(|b| usize::from(*b)).filter(|b| *b < whole) {
                if letters.len() < 6 {
                    letters.push(char::from(CODE_LETTERS[b % CODE_LETTERS.len()]));
                }
            }
        }
        format!("{}-{}", &letters[..3], &letters[3..])
    }
}

/// Whether `key` (an id, or a typed code) names the check open. Only a
/// typed code counts as a guess: an id is too long to guess.
fn names_open(guard: &mut Option<Open>, key: &str) -> Result<(), PhoneRefused> {
    let Some(open) = guard.as_mut() else { return Err(PhoneRefused::Unknown) };
    let by_id = key == open.check.id;
    let by_code = !by_id && code_of(key).is_some_and(|code| code == code_of(&open.check.code).unwrap_or_default());
    if by_id || by_code {
        return Ok(());
    }
    if code_of(key).is_some() {
        open.wrong_codes += 1;
        if open.wrong_codes >= WRONG_CODES_AT_MOST {
            *guard = None;
        }
    }
    Err(PhoneRefused::Unknown)
}

/// A typed code as it's compared: its letters and digits, uppercase, six
/// of them; none for what isn't one.
fn code_of(typed: &str) -> Option<String> {
    let code: String = typed.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect();
    (code.len() == 6).then_some(code)
}

/// Whether `ip` is on the internet.
fn public(ip: IpAddr) -> bool {
    !(addresses::local(ip) || addresses::tailscale(ip) || ip.is_unspecified())
}

#[cfg(test)]
mod tests;
