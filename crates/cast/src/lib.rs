//! Casting ([casting.md](../../../specs/casting.md)): playing works on the
//! Google Cast and AirPlay devices of the server's network, with the server
//! as the sender. It finds the devices (mDNS, or an administrator's
//! address), tells their models apart, pairs with AirPlay devices, and
//! plays a cast as a playback session of the caster's profile, whose keyed
//! stream the device fetches; then it follows the device, keeping progress
//! as any player's reports would.
//!
//! Brought over from Pley's `cast`, `airplay`, `nearby` and mDNS modules
//! (commit 63a0e7d90): each file says what it came from.
//!
//! Who may cast is the caller's to decide: the API lets the profiles of the
//! household's accounts, the owner's and those marked home, cast and see
//! devices (casting.md#who-may-cast).

pub mod airplay;
mod casts;
pub mod channels;
pub mod devices;
pub mod discovery;
pub mod googlecast;
mod http;
mod mdns;
mod menu;
pub mod network;
pub mod player;
pub mod profiles;
pub mod store;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use catalog::Catalog;
use context::Context;
use db::Db;
use playback::{PlayLimits, Playback};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub use casts::synchronized;
pub use casts::{CAST_WITHIN, Cast, PlayingCast, Started};
pub use channels::{
    ChannelCast, ChannelCaster, ChannelError, ChannelStarted, ChannelStopped, LiveLimit, LiveRules, OnChannel,
    StopReason,
};
pub use devices::{Found, Protocol};
pub use menu::{TAKEN_WITHIN, said, target_id};
pub use network::{Listening, docker_bridge};
pub use player::State as PlayerState;
pub use store::{Pairing, StoreError};

use crate::airplay::connection::Channel;
use crate::airplay::pairing::{self, Failed, Identity};
use crate::devices::Kept;
use crate::googlecast::setup::{self, Hardware};
use crate::store::Sealer;

/// How long a look for devices waits for answers.
const LOOK_FOR: Duration = Duration::from_millis(1500);
/// Casts a second to one device at most (casting.md#security).
const CASTS_A_SECOND: usize = 10;
/// Wrong PINs to one device at most, in [`WRONG_PINS_FOR`].
const WRONG_PINS: usize = 5;
/// Wrong PINs one account types at most in [`WRONG_PINS_FOR`], whatever the
/// device: it bounds how many devices have a count.
const WRONG_PINS_OF_ACCOUNT: usize = 20;
const WRONG_PINS_FOR: Duration = Duration::from_secs(15 * 60);
/// How often a device may be asked to show a PIN: each ask shows a new one.
const PIN_EVERY: Duration = Duration::from_secs(3);
/// How long a setup API that didn't answer is left before it is asked
/// again: it may only have been slow.
const ASK_SETUP_AGAIN: Duration = Duration::from_secs(10 * 60);
/// Entries kept per table of what the server learned of devices.
const KNOWN_AT_MOST: usize = 256;
/// The longest PIN or password a device is sent.
const PIN_AT_MOST: usize = 32;
/// How often the device menu's targets are made the devices listed again,
/// as devices not seen for 5 minutes go.
const TARGETS_SYNCED_EVERY: Duration = Duration::from_secs(30);
/// Ports a device added by address is tried on, when none is given.
pub const CAST_PORT: u16 = 8009;
pub const AIRPLAY_PORT: u16 = 7000;

#[derive(Debug, thiserror::Error)]
pub enum CastError {
    /// A device the server can't find (or casting is off), a work the
    /// profile can't see, a session that isn't the caller's.
    #[error("there's no such device, work or cast")]
    NotFound,
    #[error("the device doesn't play it")]
    NotCastable,
    /// `device`, its name as the cast menu lists it: whoever may cast to it
    /// sees it there.
    #[error("the device wants a PIN: pair with it first")]
    PairingNeeded { device: String },
    #[error("the server listens on no address the device can reach")]
    Unreachable,
    /// Why, as a key of the server's catalogs ("casting.failed.…").
    #[error("the device didn't play it: {}", i18n::Text::new(.0))]
    Failed(&'static str),
    /// A newer cast to the device took its place before it played.
    #[error("a newer cast to the device took its place")]
    Superseded,
    /// Its caster stopped it before it played.
    #[error("it was stopped before it played")]
    Stopped,
    #[error("the device keeps its volume to itself")]
    KeepsVolume,
    #[error("the PIN was wrong")]
    WrongPin,
    #[error("too many tries: wait {0:?}")]
    TooMany(Duration),
    /// Why, as a key of the server's catalogs ("casting.invalid.…").
    #[error("{}", i18n::Text::new(.0))]
    Invalid(&'static str),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl CastError {
    pub(crate) fn pairing_needed(device: &Found) -> Self {
        Self::PairingNeeded { device: targets::cut(device.name.clone()) }
    }
}

/// Who casts: a profile of an account the caller let cast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caster {
    pub account: Uuid,
    pub profile: Uuid,
}

/// Looks for devices on the network: mDNS, or a test's own.
pub trait Look: Send + Sync + 'static {
    fn look<'a>(&'a self, from: &'a [Ipv4Addr]) -> Pin<Box<dyn Future<Output = Vec<Found>> + Send + 'a>>;
}

/// mDNS on each of `from`'s networks.
pub struct Mdns;

impl Look for Mdns {
    fn look<'a>(&'a self, from: &'a [Ipv4Addr]) -> Pin<Box<dyn Future<Output = Vec<Found>> + Send + 'a>> {
        Box::pin(async move {
            if from.is_empty() {
                return Vec::new();
            }
            let services = [googlecast::discovery::SERVICE, airplay::discovery::SERVICE];
            discovery::browse(&services, from, LOOK_FOR).await.unwrap_or_else(|err| {
                tracing::warn!("couldn't look for devices on the network: {err}");
                Vec::new()
            })
        })
    }
}

/// Whether a profile may see a work, by the catalog's access rules and the
/// profile's limits: a cast device shows what it plays only to those that
/// may (casting.md#who-may-cast).
pub trait Sees: Send + Sync + 'static {
    fn sees<'a>(&'a self, profile: Uuid, work: Uuid) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>>;

    /// What the profile's limits allow in playing: what a cast it starts
    /// may choose and convert. None by default.
    fn play_limits<'a>(&'a self, _profile: Uuid) -> Pin<Box<dyn Future<Output = PlayLimits> + Send + 'a>> {
        Box::pin(std::future::ready(PlayLimits::default()))
    }
}

/// The catalog's rule, within each profile's limits where the household
/// has them (accounts.md#limits): a work in a library the profile sees,
/// that its age limit and labels let through.
struct CatalogSees {
    catalog: Catalog,
    seer: Option<limits::Seer>,
}

impl CatalogSees {
    /// What applies to `profile`; with its limits unreadable, nothing, so
    /// a cast shows nothing rather than everything.
    async fn effective(&self, profile: Uuid) -> limits::Effective {
        let Some(seer) = &self.seer else { return limits::Effective::none() };
        seer.effective(profile, false).await.unwrap_or_else(|err| {
            tracing::warn!("casting can't read a profile's limits: {err}");
            limits::Effective::closed()
        })
    }
}

impl Sees for CatalogSees {
    fn sees<'a>(&'a self, profile: Uuid, work: Uuid) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        Box::pin(async move {
            let access = self.effective(profile).await.access;
            matches!(self.catalog.sees(&access, work).await, Ok(true))
        })
    }

    fn play_limits<'a>(&'a self, profile: Uuid) -> Pin<Box<dyn Future<Output = PlayLimits> + Send + 'a>> {
        Box::pin(async move { self.effective(profile).await.into() })
    }
}

/// How casting is set up.
pub struct Options {
    pub listening: Listening,
    /// Where Cast devices' setup API answers: 8008, but in tests.
    pub setup_port: u16,
    pub look: Box<dyn Look>,
    /// The server runs on a container's bridge network ([`docker_bridge`]).
    pub docker_bridge: bool,
    /// How long a cast may take to start: [`CAST_WITHIN`], but in tests.
    pub cast_within: Duration,
    /// Who may see a work: the catalog's rule, but in tests.
    pub sees: Option<Box<dyn Sees>>,
    /// Profiles' limits, for the catalog's rule: without, none apply.
    pub seer: Option<limits::Seer>,
    /// Profiles' Live TV limits, for casting a channel: the profiles'
    /// limits (`seer`), but in tests.
    pub live_rules: Option<Box<dyn LiveRules>>,
}

impl Options {
    /// The server's own: mDNS, port 8008, Docker as it is found.
    pub fn new(listening: Listening) -> Self {
        Self {
            listening,
            setup_port: setup::SETUP_PORT,
            look: Box::new(Mdns),
            docker_bridge: network::docker_bridge(),
            cast_within: CAST_WITHIN,
            sees: None,
            seer: None,
            live_rules: None,
        }
    }
}

/// Whether devices can be cast to, and why not, for the cast menu and
/// Settings → Network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub casting: bool,
    /// The server listens on an address devices may reach.
    pub reachable: bool,
    /// On a container's bridge network: discovery doesn't cross it.
    pub docker_bridge: bool,
}

/// A device as the cast menu lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub found: Found,
    /// An AirPlay device that wants a PIN before it plays; `None`, not
    /// known until it is cast to.
    pub paired: Option<bool>,
    /// The digits of the PIN it shows, where known.
    pub pin_digits: Option<u8>,
    /// Added by address.
    pub added: bool,
}

/// A PIN tried, counted as a wrong one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Try {
    at: Duration,
    /// Whose profile typed it.
    account: Uuid,
}

/// A try at a PIN counted as a wrong one, taken back when dropped unless
/// kept.
struct CountedTry<'a> {
    casting: &'a Casting,
    key: &'a str,
    counted: Option<Try>,
}

impl CountedTry<'_> {
    /// The PIN was wrong: it stays counted.
    fn keep(&mut self) {
        self.counted = None;
    }
}

impl Drop for CountedTry<'_> {
    fn drop(&mut self) {
        let Some(counted) = self.counted else { return };
        let mut state = self.casting.state();
        if let Some(wrong) = state.wrong.get_mut(self.key)
            && let Some(at) = wrong.iter().rposition(|t| *t == counted)
        {
            wrong.remove(at);
        }
    }
}

/// Plays casts and keeps what they need. Cheap to clone.
#[derive(Clone)]
pub struct Casting {
    inner: Arc<Inner>,
}

pub(crate) struct Inner {
    context: Context,
    db: Db,
    catalog: Catalog,
    playback: Playback,
    sealer: Sealer,
    identity: Identity,
    #[cfg(feature = "test-util")]
    fake_receiver: OnceLock<airplay::player::fake::Receivers>,
    listening: Listening,
    setup_port: u16,
    look: Box<dyn Look>,
    docker_bridge: bool,
    cast_within: Duration,
    sees: Box<dyn Sees>,
    live_rules: Box<dyn LiveRules>,
    /// Live TV's tuning, once the server has Live TV.
    tuning: OnceLock<live::tuning::Tuning>,
    /// Channel casts that stopped, for their casters.
    stopped: tokio::sync::broadcast::Sender<ChannelStopped>,
    #[cfg(test)]
    channel_media_ended: tokio::sync::Notify,
    /// The device menu's targets, once the API serves them.
    targets: OnceLock<targets::Targets>,
    state: Mutex<State>,
    /// One look at a time.
    looking: tokio::sync::Mutex<()>,
}

#[derive(Default)]
pub(crate) struct State {
    /// The switch, once read.
    casting: Option<bool>,
    timings: synchronized::Timings,
    kept: Kept,
    /// Device ids added by address, by their key, with their row's id.
    added: HashMap<String, Uuid>,
    /// What each Cast device's setup API said, by its key, and when.
    hardware: HashMap<String, (Option<Hardware>, Duration)>,
    /// Models that refused their stream: they get the basic profile until
    /// the server restarts.
    refused: HashSet<String>,
    /// AirPlay devices that took a transient pairing, by key: no PIN.
    open: HashSet<String>,
    /// When each AirPlay device was last asked to show a PIN.
    asked: HashMap<String, Duration>,
    /// Wrong PINs typed for each device, by when, with the pairings under
    /// way counted as wrong until they finish.
    wrong: HashMap<String, Vec<Try>>,
    /// Casts to each device in the last second.
    casts: HashMap<String, VecDeque<Duration>>,
    /// The cast starting on each device, by key: a newer one replaces it.
    pending: HashMap<String, (u64, CancellationToken)>,
    /// The cast playing on each device, by key: a new one ends it once it
    /// plays.
    playing: HashMap<String, (u64, CancellationToken)>,
    /// The casts playing, by their session.
    sessions: HashMap<Uuid, casts::Live>,
    /// Casts asked for that don't play yet, by a number of their own: Stop
    /// gives them up ([`Casting::stop_asked`]).
    asked_for: HashMap<u64, casts::AskedFor>,
    /// Casts given up before they were heard of, oldest first.
    given_up: Vec<casts::GivenUp>,
    /// Channel casts changing channel on their device, by their session:
    /// the change, until the cast's follower has read how it came out.
    changing: HashMap<Uuid, channels::Change>,
    /// Channel casts stopped as their channel moved to another device at
    /// the streams limit, by their session: why, for their caster.
    moved: HashMap<Uuid, channels::StopReason>,
    /// What AirPlay casts' subtitled playlists are made of, by their
    /// stream's key, while they start and play.
    subtitled: HashMap<String, casts::Subbed>,
    synchronized: HashMap<u64, synchronized::Route>,
    next_cast: u64,
    /// How many times casting was turned off: a cast starting meanwhile
    /// gives up.
    turned_off: u64,
    /// The household's accounts, as last read: their profiles reach the
    /// devices.
    home: HashSet<Uuid>,
    /// Changes of the household noted ([`Casting::follow_home`]): a read of the
    /// accounts begun before the last is from before it, and isn't kept.
    home_read: u64,
    /// The devices listed as the menu's targets, by key, as listed.
    registered: HashMap<String, (Found, targets::Registration)>,
    /// The cast starting on each device, by key, with its cast's number.
    starting: HashMap<String, (u64, casts::Starting)>,
    /// The last cast on each device whose stream reached it and didn't play,
    /// by key: why the device dropped what it played.
    undone: HashMap<String, casts::Undone>,
    /// Why the last cast a remote sent each device didn't play, by key.
    problems: HashMap<String, i18n::Text>,
}

impl Casting {
    /// Casting for the server whose `secret.key` holds `secret_key`.
    pub fn new(
        context: Context,
        db: Db,
        catalog: Catalog,
        playback: Playback,
        secret_key: &[u8; 32],
        options: Options,
    ) -> Self {
        let live_rules: Box<dyn LiveRules> = match (options.live_rules, &options.seer) {
            (Some(rules), _) => rules,
            (None, Some(seer)) => Box::new(channels::SeerRules(seer.clone())),
            (None, None) => Box::new(channels::NoLiveRules),
        };
        let catalog_sees = CatalogSees { catalog: catalog.clone(), seer: options.seer };
        Self {
            inner: Arc::new(Inner {
                context,
                db,
                catalog,
                playback,
                sealer: Sealer::derive(secret_key),
                identity: Identity::from_secret(secret_key),
                #[cfg(feature = "test-util")]
                fake_receiver: OnceLock::new(),
                listening: options.listening,
                setup_port: options.setup_port,
                look: options.look,
                docker_bridge: options.docker_bridge,
                cast_within: options.cast_within,
                sees: options.sees.unwrap_or_else(|| Box::new(catalog_sees)),
                live_rules,
                tuning: OnceLock::new(),
                stopped: tokio::sync::broadcast::channel(64).0,
                #[cfg(test)]
                channel_media_ended: tokio::sync::Notify::new(),
                targets: OnceLock::new(),
                state: Mutex::new(State::default()),
                looking: tokio::sync::Mutex::new(()),
            }),
        }
    }

    pub(crate) fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn now(&self) -> Duration {
        self.inner.context.clock().elapsed()
    }

    /// Reads what is kept: the switch, the devices added by address and
    /// the household's accounts.
    pub async fn load(&self) -> Result<(), CastError> {
        let casting = store::casting(&self.inner.db).await?;
        let added = store::added(&self.inner.db).await?;
        let home = store::home_accounts(&self.inner.db).await?;
        let mut state = self.state();
        state.casting = Some(casting);
        state.home = home.into_iter().collect();
        for device in added {
            state.added.insert(device.found.key(), device.id);
            state.kept.add(device.found);
        }
        Ok(())
    }

    pub async fn casting(&self) -> Result<bool, CastError> {
        if let Some(casting) = self.state().casting {
            return Ok(casting);
        }
        let casting = store::casting(&self.inner.db).await?;
        self.state().casting = Some(casting);
        Ok(casting)
    }

    /// Turns casting on or off. Off, the devices found are forgotten, the
    /// casts playing stop and those starting give up.
    pub async fn set_casting(&self, on: bool) -> Result<(), CastError> {
        store::set_casting(&self.inner.db, on).await?;
        {
            let mut state = self.state();
            state.casting = Some(on);
            if !on {
                state.kept.forget_found();
                state.timings = Default::default();
                state.turned_off += 1;
                // In one look: what plays stops its device only where
                // nothing newer is starting there.
                let starting = state.pending.values().map(|(_, token)| token);
                for stop in state.sessions.values().map(|live| &live.stop).chain(starting) {
                    stop.cancel();
                }
            }
        }
        self.sync_targets().await;
        Ok(())
    }

    /// Lists the devices as targets of the device menu, from now on: after
    /// each look, and every [`TARGETS_SYNCED_EVERY`] as devices go.
    pub fn serve_targets(&self, targets: targets::Targets) {
        if self.inner.targets.set(targets).is_err() {
            return;
        }
        let inner = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            let mut every = tokio::time::interval(TARGETS_SYNCED_EVERY);
            loop {
                every.tick().await;
                let Some(inner) = inner.upgrade() else { return };
                let casting = Casting { inner };
                casting.stop_gone().await;
                casting.sync_targets().await;
            }
        });
    }

    /// Reads the household's accounts again each time `changes` says they
    /// may have changed (the accounts' `home_changes`), so an account marked
    /// home, or no longer, reaches the devices or not at once, not at the
    /// next sync ([`TARGETS_SYNCED_EVERY`]), and what one that's disabled or
    /// gone cast stops ([`Casting::stop_gone`]). A change already marked on `changes` is
    /// read at once: subscribe before [`Casting::load`] so none between
    /// is missed.
    pub fn follow_home(&self, mut changes: tokio::sync::watch::Receiver<()>) {
        let inner = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            loop {
                if !changes.has_changed().unwrap_or(false) && changes.changed().await.is_err() {
                    return;
                }
                changes.mark_unchanged();
                let Some(inner) = inner.upgrade() else { return };
                let casting = Casting { inner };
                casting.stop_gone().await;
                casting.home_changed().await;
            }
        });
    }

    /// Reads the household's accounts again, and tells remotes of each
    /// device listed if they changed: who reaches it did. Left as they
    /// were when they can't be read, until the next sync reads them.
    async fn home_changed(&self) {
        let read_at = {
            let mut state = self.state();
            state.home_read = state.home_read.wrapping_add(1);
            state.home_read
        };
        match store::home_accounts(&self.inner.db).await {
            Ok(home) => menu::set_home(&mut self.state(), read_at, home),
            Err(err) => tracing::warn!("the household's accounts can't be read again: {err}"),
        }
    }

    /// Stops what was cast, or is starting, by a profile whose account is
    /// disabled or deleted, or that was deleted itself, as its own Stop
    /// would: the device's player closes, and what others cast there stays.
    /// Left playing when the accounts can't be read, until the next sync
    /// reads them.
    async fn stop_gone(&self) {
        // Read before the accounts: a profile that casts was there by now.
        let casters: HashSet<Uuid> = casts::casters(&self.state());
        if casters.is_empty() {
            return;
        }
        match store::profiles_in_use(&self.inner.db).await {
            Ok(in_use) => {
                let gone: HashSet<Uuid> = casters.into_iter().filter(|caster| !in_use.contains(caster)).collect();
                if !gone.is_empty() {
                    casts::give_up_all(&self.state(), &gone);
                }
            }
            Err(err) => tracing::warn!("whose casts still play can't be checked: {err}"),
        }
    }

    pub async fn status(&self) -> Result<Status, CastError> {
        Ok(Status {
            casting: self.casting().await?,
            reachable: self.inner.listening.reachable(),
            docker_bridge: self.inner.docker_bridge,
        })
    }

    /// The devices to cast to, looking again when the last look is over 30
    /// seconds old. None while casting is off, or no device can reach the
    /// server.
    pub async fn devices(&self) -> Result<Vec<Device>, CastError> {
        if !self.casting().await? || !self.inner.listening.reachable() {
            return Ok(Vec::new());
        }
        self.look_if_due().await;
        self.sync_targets().await;
        let paired: HashSet<String> = store::pairings(&self.inner.db).await?.into_iter().map(|p| p.device_id).collect();
        let now = self.now();
        let mut state = self.state();
        let listed = state.kept.listed(now);
        Ok(listed
            .into_iter()
            .map(|found| {
                let key = found.key();
                let airplay = found.protocol == Protocol::AirPlay;
                Device {
                    paired: airplay.then(|| paired.contains(&found.id) || state.open.contains(&key)),
                    pin_digits: if airplay { profiles::pin_digits(found.model.as_deref()) } else { None },
                    added: state.added.contains_key(&key),
                    found,
                }
            })
            .collect())
    }

    /// Apple TV target ids and whether each is paired or open. Use the
    /// menu's registrations so a busy TV stays even after discovery expires.
    /// None when casting is off or devices can't reach the server.
    pub async fn group_tvs(&self) -> Result<Option<HashMap<Uuid, bool>>, CastError> {
        if !self.casting().await? || !self.inner.listening.reachable() {
            return Ok(None);
        }
        let paired = store::usable_pairings(&self.inner.db, &self.inner.sealer).await?;
        let state = self.state();
        let mut tvs = HashMap::new();
        for (key, (found, _)) in &state.registered {
            if found.group_tv() {
                tvs.insert(target_id(key), paired.contains(&found.id) || state.open.contains(key));
            }
        }
        Ok(Some(tvs))
    }

    async fn look_if_due(&self) {
        if !self.state().kept.due(self.now()) {
            return;
        }
        let _one = self.inner.looking.lock().await;
        if !self.state().kept.due(self.now()) {
            return;
        }
        let own = network::own_v4();
        let seen = self.inner.look.look(&own).await;
        let own: Vec<IpAddr> = own.into_iter().map(IpAddr::V4).collect();
        let now = self.now();
        let moved: Vec<(store::Moved, String, SocketAddr)> = {
            let mut state = self.state();
            // Turned off while it looked: nothing is kept.
            if state.casting != Some(true) {
                return;
            }
            let moved = state.kept.saw(seen, &own, now);
            let row = |key: &String| state.added.get(key).copied();
            moved
                .into_iter()
                .filter_map(|(key, from, to)| Some((store::Moved { id: row(&key)?, to }, key, from)))
                .collect()
        };
        // A device added by address that moved is kept at its new one, as
        // Settings → Network shows it and after a restart.
        if moved.is_empty() {
            return;
        }
        let moves: Vec<store::Moved> = moved.iter().map(|(m, _, _)| *m).collect();
        let stayed = match store::move_added(&self.inner.db, &moves).await {
            Ok(stayed) => {
                if !stayed.is_empty() {
                    tracing::warn!(
                        "{} devices' new addresses are kept by other devices added by address",
                        stayed.len()
                    );
                }
                stayed
            }
            Err(err) => {
                tracing::warn!("devices' new addresses couldn't be kept: {err}");
                moves.iter().map(|m| m.id).collect()
            }
        };
        // What wasn't kept is put back, so the next look tries again and
        // the server agrees with Settings → Network meanwhile.
        let mut state = self.state();
        for (m, key, from) in moved.iter().filter(|(m, _, _)| stayed.contains(&m.id)) {
            state.kept.put_back(key, m.to, *from);
        }
    }

    /// The device of `key` the cast menu lists, looking for it again when
    /// it isn't (a menu may be older than devices are kept).
    async fn device(&self, key: &str) -> Result<Found, CastError> {
        if Protocol::of(key).is_none() || !self.casting().await? {
            return Err(CastError::NotFound);
        }
        let now = self.now();
        if let Some(found) = self.state().kept.get(key, now) {
            return Ok(found);
        }
        self.look_if_due().await;
        let now = self.now();
        self.state().kept.get(key, now).ok_or(CastError::NotFound)
    }

    /// Counts a cast to `key`: [`CASTS_A_SECOND`] at most.
    fn count_cast(&self, key: &str) -> Result<(), CastError> {
        let now = self.now();
        let mut state = self.state();
        if state.casts.len() >= KNOWN_AT_MOST && !state.casts.contains_key(key) {
            state
                .casts
                .retain(|_, times| times.back().is_some_and(|t| now.saturating_sub(*t) < Duration::from_secs(1)));
        }
        let times = state.casts.entry(key.to_owned()).or_default();
        while times.front().is_some_and(|t| now.saturating_sub(*t) >= Duration::from_secs(1)) {
            times.pop_front();
        }
        if times.len() >= CASTS_A_SECOND {
            return Err(CastError::TooMany(Duration::from_secs(1)));
        }
        times.push_back(now);
        Ok(())
    }

    // Devices added by address.

    /// The devices added by address, with their rows' ids.
    pub async fn added(&self) -> Result<Vec<(Uuid, Found)>, CastError> {
        Ok(store::added(&self.inner.db).await?.into_iter().map(|a| (a.id, a.found)).collect())
    }

    /// Adds the device at `address` (an IP address, with a port or not),
    /// once it answers as a Google Cast or AirPlay device that shows video.
    pub async fn add(&self, address: &str) -> Result<(Uuid, Found), CastError> {
        let address = address.trim();
        let (ip, port) = match address.parse::<SocketAddr>() {
            Ok(at) => (at.ip(), Some(at.port())),
            Err(_) => {
                let ip = address.trim_start_matches('[').trim_end_matches(']');
                (ip.parse::<IpAddr>().map_err(|_| CastError::Invalid("casting.invalid.notAnIp"))?, None)
            }
        };
        if !network::local(ip, self.inner.listening.loopback) {
            return Err(CastError::Invalid("casting.invalid.notLocal"));
        }
        let found = match port {
            Some(port) => self.identify(SocketAddr::new(ip, port), None).await,
            None => match self.identify(SocketAddr::new(ip, CAST_PORT), Some(Protocol::Cast)).await {
                Some(found) => Some(found),
                None => self.identify(SocketAddr::new(ip, AIRPLAY_PORT), Some(Protocol::AirPlay)).await,
            },
        };
        let found = found.ok_or(CastError::Invalid("casting.invalid.noDevice"))?;
        let now = self.inner.context.now_ms();
        let id = self.inner.context.new_id();
        store::add(&self.inner.db, id, &found, now).await?;
        // The row kept is the one at the address: an earlier one's id.
        let id = self.added().await?.into_iter().find(|(_, f)| f.address == found.address).map_or(id, |(id, _)| id);
        {
            let mut state = self.state();
            // The row's earlier device, under another key, is replaced.
            let earlier: Vec<String> =
                state.added.iter().filter(|(_, row)| **row == id).map(|(k, _)| k.clone()).collect();
            for key in earlier {
                state.added.remove(&key);
                state.kept.remove_added(&key);
                state.timings.forget(&key);
            }
            state.added.insert(found.key(), id);
            state.kept.add(found.clone());
        }
        self.sync_targets().await;
        Ok((id, found))
    }

    /// What answers at `address`: a Cast device, or an AirPlay device.
    async fn identify(&self, address: SocketAddr, only: Option<Protocol>) -> Option<Found> {
        if only != Some(Protocol::AirPlay)
            && let Some(found) = self.identify_cast(address).await
        {
            return Some(found);
        }
        if only != Some(Protocol::Cast) {
            return airplay::info::ask(address).await;
        }
        None
    }

    async fn identify_cast(&self, address: SocketAddr) -> Option<Found> {
        if !googlecast::player::answers(address).await {
            return None;
        }
        let hardware = setup::ask(SocketAddr::new(address.ip(), self.inner.setup_port), setup::ASK_WITHIN).await;
        let id = hardware.as_ref().and_then(|h| h.id.clone()).unwrap_or_else(|| {
            // No setup API: the address names it.
            address.to_string().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
        });
        Some(Found {
            id,
            name: hardware.as_ref().and_then(|h| h.name.clone()).unwrap_or_else(|| "Google Cast device".to_owned()),
            model: hardware.as_ref().and_then(|h| h.model.clone()),
            address,
            video: true,
            protocol: Protocol::Cast,
        })
    }

    /// Forgets the device added as `id`: whether it was.
    pub async fn forget_added(&self, id: Uuid) -> Result<bool, CastError> {
        let forgotten = store::forget_added(&self.inner.db, id).await?;
        {
            let mut state = self.state();
            let keys: Vec<String> = state.added.iter().filter(|(_, row)| **row == id).map(|(k, _)| k.clone()).collect();
            for key in keys {
                state.added.remove(&key);
                state.kept.remove_added(&key);
                state.timings.forget(&key);
            }
        }
        self.sync_targets().await;
        Ok(forgotten)
    }

    // AirPlay pairing.

    pub async fn pairings(&self) -> Result<Vec<Pairing>, CastError> {
        Ok(store::pairings(&self.inner.db).await?)
    }

    /// Forgets device `device_id`'s pairing: whether there was one.
    pub async fn forget_pairing(&self, device_id: &str) -> Result<bool, CastError> {
        let forgotten = store::forget_pairing(&self.inner.db, device_id).await?;
        self.state().timings.forget(&format!("{}{device_id}", Protocol::AirPlay.prefix()));
        Ok(forgotten)
    }

    async fn airplay_device(&self, key: &str) -> Result<Found, CastError> {
        let device = self.device(key).await?;
        if device.protocol != Protocol::AirPlay {
            return Err(CastError::NotFound);
        }
        Ok(device)
    }

    /// Has the AirPlay device of `key` show a PIN, at most every 3 seconds.
    pub async fn ask_for_pin(&self, key: &str) -> Result<(), CastError> {
        let device = self.airplay_device(key).await?;
        {
            let now = self.now();
            let mut state = self.state();
            state.asked.retain(|_, at| now.saturating_sub(*at) < PIN_EVERY);
            if let Some(at) = state.asked.get(key) {
                return Err(CastError::TooMany(PIN_EVERY.saturating_sub(now.saturating_sub(*at))));
            }
            if state.asked.len() < KNOWN_AT_MOST {
                state.asked.insert(key.to_owned(), now);
            }
        }
        let mut channel =
            Channel::connect(device.address).await.map_err(|_| CastError::Failed("casting.failed.noAnswer"))?;
        pairing::ask_for_pin(&mut channel).await.map_err(|err| {
            tracing::warn!("an AirPlay device didn't show a PIN: {err}");
            match err {
                Failed::Wait(wait) => CastError::TooMany(wait),
                _ => CastError::Failed("casting.failed.noPin"),
            }
        })
    }

    /// Pairs with the AirPlay device of `key`, with the `pin` it shows, as
    /// typed by a profile of `account`: 5 wrong ones for the device, and 20
    /// of the account's, in 15 minutes at most.
    pub async fn pair(&self, account: Uuid, key: &str, pin: &str) -> Result<(), CastError> {
        let pin = pin.trim();
        if pin.is_empty() || pin.chars().count() > PIN_AT_MOST || pin.chars().any(char::is_control) {
            return Err(CastError::Invalid("casting.invalid.pin"));
        }
        let device = self.airplay_device(key).await?;
        // The try counts as a wrong PIN until it finishes otherwise, so
        // tries at once can't pass the limit together.
        // Taken back however it ends but with a wrong PIN, even should the
        // caller go away.
        let mut tried = self.try_pin(account, key)?;
        let paired = match self.pair_with(&device, pin).await {
            Ok(paired) => paired,
            Err(err) => {
                if matches!(err, CastError::WrongPin) {
                    tried.keep();
                }
                return Err(err);
            }
        };
        let now = self.inner.context.now_ms();
        store::save_pairing(
            &self.inner.db,
            &self.inner.sealer,
            self.inner.context.random(),
            &device.id,
            &device.name,
            &paired,
            now,
        )
        .await?;
        tried.keep();
        let mut state = self.state();
        state.timings.forget(key);
        state.open.remove(key);
        state.wrong.remove(key);
        tracing::info!("paired with an AirPlay device");
        Ok(())
    }

    /// Counts `account`'s try at pairing with `key` as a wrong PIN, unless 5
    /// were wrong for the device in the last 15 minutes, or 20 of the
    /// account's, whatever the device. A device's count goes only as its
    /// tries expire: the accounts' limit keeps the counts few, so none ever
    /// makes room for another, however many devices the network has or
    /// pretends to have, and an account past its own keeps no one else from
    /// pairing.
    fn try_pin<'a>(&'a self, account: Uuid, key: &'a str) -> Result<CountedTry<'a>, CastError> {
        let now = self.now();
        let mut state = self.state();
        state.wrong.retain(|_, tries| {
            tries.retain(|t| now.saturating_sub(t.at) < WRONG_PINS_FOR);
            !tries.is_empty()
        });
        // With `most` counted, the next may come once the oldest expires.
        let past = |tries: Vec<Duration>, most: usize| {
            let first = tries.iter().min().filter(|_| tries.len() >= most)?;
            Some(WRONG_PINS_FOR.saturating_sub(now.saturating_sub(*first)))
        };
        let of_device = state.wrong.get(key).into_iter().flatten().map(|t| t.at).collect();
        let of_account = state.wrong.values().flatten().filter(|t| t.account == account).map(|t| t.at).collect();
        if let Some(wait) = past(of_device, WRONG_PINS).max(past(of_account, WRONG_PINS_OF_ACCOUNT)) {
            return Err(CastError::TooMany(wait));
        }
        let this = Try { at: now, account };
        state.wrong.entry(key.to_owned()).or_default().push(this);
        Ok(CountedTry { casting: self, key, counted: Some(this) })
    }

    async fn pair_with(&self, device: &Found, pin: &str) -> Result<pairing::Paired, CastError> {
        let mut channel =
            Channel::connect(device.address).await.map_err(|_| CastError::Failed("casting.failed.noAnswer"))?;
        let mut random = [0u8; 32];
        self.inner.context.random().fill(&mut random);
        pairing::pair(&mut channel, &self.inner.identity, pin, random).await.map_err(|err| match err {
            Failed::WrongPin => CastError::WrongPin,
            Failed::Wait(wait) => CastError::TooMany(wait),
            err => {
                tracing::warn!("couldn't pair with an AirPlay device: {err}");
                CastError::Failed("casting.failed.pairingUnfinished")
            }
        })
    }

    // Casts.

    /// The casts playing for profiles of `account`.
    pub fn sessions(&self, account: Uuid) -> Vec<PlayingCast> {
        let state = self.state();
        let mut playing: Vec<PlayingCast> = state
            .sessions
            .iter()
            .filter(|(_, live)| live.caster.account == account)
            .map(|(id, live)| live.playing(*id))
            .collect();
        playing.sort_by_key(|p| p.session);
        playing
    }

    /// Sends `control` to the cast of `session`. AirPlay devices keep
    /// their volume to themselves. Who may is the caller's to decide: the
    /// device menu's reach.
    pub(crate) async fn control(&self, session: Uuid, control: casts::Control) -> Result<(), CastError> {
        let sender = {
            let state = self.state();
            let live = state.sessions.get(&session).ok_or(CastError::NotFound)?;
            if matches!(control, casts::Control::Volume(_)) && live.device.protocol == Protocol::AirPlay {
                return Err(CastError::KeepsVolume);
            }
            // A channel plays from live: no pause or seek on the device.
            if live.channel.is_some()
                && matches!(control, casts::Control::Play | casts::Control::Pause | casts::Control::Seek(_))
            {
                return Err(CastError::NotCastable);
            }
            live.commands.clone().ok_or(CastError::NotFound)?
        };
        let permit = sender.reserve().await.map_err(|_| CastError::NotFound)?;
        let mut state = self.state();
        let live = state.sessions.get(&session).ok_or(CastError::NotFound)?;
        if state.route(&live.device.key()).is_some()
            || !live.commands.as_ref().is_some_and(|tx| tx.same_channel(&sender))
        {
            return Err(CastError::NotFound);
        }
        if let Some((_, generation)) = state.sessions.get_mut(&session).and_then(|live| live.airplay.as_mut()) {
            *generation = generation.wrapping_add(1);
        }
        permit.send(control);
        Ok(())
    }

    /// The subtitled playlists of an AirPlay cast playing with the stream
    /// key `key`: `subtitled.m3u8` or `subtitles.m3u8`. `None` for any key
    /// of no such cast, or another file.
    pub async fn subtitled(&self, key: &str, file: &str) -> Option<String> {
        casts::subtitled(self, key, file).await
    }
}
