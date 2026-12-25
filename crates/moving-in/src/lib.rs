//! Moving in from Plex ([moving-in.md](../../../specs/moving-in.md)):
//! signing in with Plex, choosing the server, looking through it (a dry
//! run: nothing is written), the choices, and the move itself, a job in the
//! server's queue that survives a restart.
//!
//! The Plex token is kept in memory only, for the move: never stored,
//! logged or shown, and forgotten when the move ends, is stopped, or the
//! server restarts (moving-in.md#security). A move that needs Plex after a
//! restart waits for a fresh sign-in, while what needs no Plex goes on.
//!
//! The move is a list of steps ([`STEPS`]), each done once and saved as
//! it's done, so a stop or a restart goes on from the step it was on: the
//! libraries, the people and their watch state, resume points and ratings,
//! and their plays; then the library's care (collections, playlists, edits and labels,
//! artwork, markers and recording rules), each a step of its own between
//! `finding` and `report`, reading the titles `reading` keeps with the
//! works `finding` found for them.

pub mod folders;
pub mod plex;
pub mod types;

mod care;
mod dvr;
#[cfg(feature = "test-util")]
pub mod fake;
pub mod filters;
mod find;
mod matches;
mod restrictions;
mod run;
mod store;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use accounts::Accounts;
use backups::Backups;
use catalog::Catalog;
use context::Context;
use db::Db;
use integrations::{Budget, Connections, Secret};
use jobs::{Class, Handler, Jobs};
use tokio::sync::broadcast;
use url::Url;
use uuid::Uuid;

pub use plex::{PlexError, PlexUrls};
pub use types::*;

use crate::folders::Sample;
use crate::plex::{PlexServer, PlexTv, Resource};
use crate::store::{Choices, LibraryChoice, PersonChoice, Store};

/// The move's job kind: one job per run, listed in Activity → Tasks as the
/// move, which is stopped in Moving in (moving-in.md#progress-and-the-report).
pub const MOVE: &str = "moving_in.plex";
/// What a run waits for ([`Progress::waiting`]) while it needs a sign-in.
const SIGN_IN: &str = "sign_in";
/// Why a run stopped when its job failed for good.
const FAILED: &str = "failed";

/// The move's steps, in order. Part of the API: a client shows them.
pub const STEPS: &[&str] = &[
    "backup",
    "libraries",
    "people",
    "reading",
    "finding",
    "plays",
    "collections",
    "playlists",
    "edits",
    "artwork",
    "markers",
    "recordings",
    "report",
];

/// A report is kept a week (moving-in.md#progress-and-the-report).
pub const REPORT_KEPT_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// Something the move can't do now.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MoveError {
    /// Not signed in to Plex, or the sign-in was forgotten.
    #[error("not signed in to Plex")]
    SignedOut,
    /// Plex refused the token.
    #[error("Plex refused the sign-in")]
    Refused,
    /// The server chosen isn't the account's own.
    #[error("the Plex server chosen isn't the account's own")]
    NotOwned,
    /// Plex can't be reached at any address.
    #[error("Plex can't be reached")]
    Unreachable,
    /// A move is already running.
    #[error("a move is already running")]
    Running,
    /// No server is chosen yet.
    #[error("no Plex server is chosen")]
    NoServer,
    /// A choice that can't be used: which field, why (a key of the
    /// server's catalogs), and which Plex person or library.
    #[error("{field} can't be used: {why}")]
    Invalid { field: &'static str, why: &'static str, about: Option<String> },
    #[error("there's no such thing")]
    NotFound,
    #[error("{0}")]
    Internal(String),
}

impl From<PlexError> for MoveError {
    fn from(err: PlexError) -> Self {
        match err {
            PlexError::Refused | PlexError::Forbidden => Self::Refused,
            PlexError::NotFound => Self::NotFound,
            PlexError::Unreachable(_) | PlexError::Unreadable(_) => {
                tracing::warn!("Plex didn't answer as hoped: {err}");
                Self::Unreachable
            }
        }
    }
}

impl From<db::DbError> for MoveError {
    fn from(err: db::DbError) -> Self {
        Self::Internal(err.to_string())
    }
}

impl From<catalog::CatalogError> for MoveError {
    fn from(err: catalog::CatalogError) -> Self {
        Self::Internal(err.to_string())
    }
}

impl From<accounts::AccountsError> for MoveError {
    fn from(err: accounts::AccountsError) -> Self {
        Self::Internal(err.to_string())
    }
}

fn invalid(field: &'static str, why: &'static str, about: impl Into<Option<String>>) -> MoveError {
    MoveError::Invalid { field, why, about: about.into() }
}

/// A change to the move, for the event stream (administrators only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub state: MoveStateName,
    pub step: Option<String>,
}

/// The server chosen, and how it's reached.
#[derive(Clone)]
struct Chosen {
    info: ServerInfo,
    address: Url,
    server: PlexServer,
    /// The token the server is read with: the owner's.
    token: Secret,
}

/// What looking through Plex found, with what checking folders needs.
#[derive(Clone)]
struct Looked {
    plan: Plan,
    /// Plex's files sampled in each of its folders, by Plex's library and
    /// folder.
    samples: HashMap<(String, String), Vec<Sample>>,
    /// Each person's Plex uuid and account name, by their id.
    users: HashMap<String, (String, Option<String>)>,
}

#[derive(Clone, Default)]
enum Looking {
    #[default]
    Not,
    Busy(Checks),
    Ready(Box<Looked>),
    Failed(MoveError),
}

/// A move that was waiting for a sign-in when a tab began one, and the
/// sign-in it had then ([`Session::signed_in_at`]): one Plex refused, or
/// none.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Waiting {
    run: Uuid,
    signed_in_at: u64,
}

/// Whose a token is, and the servers they have, where plex.tv was asked.
type Checked = (plex::Account, Option<Vec<Resource>>);

/// `server`, of those an account has, if it owns it.
fn own<'a>(resources: &'a [Resource], server: &str) -> Option<&'a Resource> {
    resources.iter().find(|r| r.owned && r.client_identifier == server)
}

/// The sign-in, held in memory only.
#[derive(Default)]
struct Session {
    /// Plex's PIN and the move that was waiting when this tab asked for it.
    pin: Option<(i64, Option<Waiting>)>,
    token: Option<Secret>,
    account: Option<plex::Account>,
    /// The account's servers, its own and those shared with it, as plex.tv
    /// last listed them: none while it hasn't.
    resources: Option<Vec<Resource>>,
    chosen: Option<Chosen>,
    looking: Looking,
    /// Each Home user's token for the chosen server, by their id.
    people: HashMap<String, Secret>,
    /// The account of the administrator moving in.
    admin: Option<Uuid>,
    /// Raised each time the sign-in changes, so what was started for an
    /// earlier one is dropped.
    generation: u64,
    /// The generation the sign-in was made at: 0 while signed out. Choices
    /// since raise [`Session::generation`], not this.
    signed_in_at: u64,
    /// In the job's session, the tab whose sign-in it was given.
    from_tab: Option<Arc<Mutex<Session>>>,
    /// In the job's session, the sign-in ([`Session::signed_in_at`]) the
    /// move last couldn't use: 0 when it had none, or has ended a step since.
    refused: u64,
    /// In the job's session, whether that tab signed in to resume the
    /// move, rather than started it.
    resumed: bool,
}

impl Session {
    /// Invalidate outstanding requests even if the next tab or job signs in immediately.
    fn take_and_reset(&mut self) -> Self {
        let generation = self.generation + 1;
        std::mem::replace(self, Self { generation, ..Self::default() })
    }

    /// Takes `token`'s sign-in in place of the one before, and of what was
    /// found with it.
    fn sign_in(&mut self, token: Secret, (account, resources): Checked, admin: Option<Uuid>) {
        let admin = admin.or(self.admin);
        let generation = self.generation + 1;
        *self = Self {
            generation,
            signed_in_at: generation,
            token: Some(token),
            account: Some(account),
            resources,
            admin,
            ..Self::default()
        };
    }

    fn sign_in_state(&self) -> SignInState {
        SignInState {
            signed_in: self.token.is_some(),
            waiting: self.pin.is_some(),
            wrong_account: false,
            account: self.account.as_ref().map(|a| a.title.clone()).filter(|t| !t.is_empty()),
            server: self.chosen.as_ref().map(|c| c.info.clone()),
        }
    }

    /// Whether the account is known not to own `server`.
    fn lacks(&self, server: &str) -> bool {
        self.owns(server) == Some(false)
    }

    /// Whether the account owns `server`, if that's known.
    fn owns(&self, server: &str) -> Option<bool> {
        self.resources.as_ref().map(|resources| own(resources, server).is_some())
    }

    /// In the job's session, whether `run` can go on with the sign-in, as
    /// far as is known: signed in, not to an account that doesn't own its
    /// server, nor with one it couldn't use on this step.
    fn serves(&self, run: &store::Run) -> bool {
        self.token.is_some() && !self.lacks(&run.server_id) && self.signed_in_at != self.refused
    }

    /// Whether nothing is lost by dropping it.
    fn is_empty(&self) -> bool {
        self.token.is_none() && self.pin.is_none()
    }
}

fn lock(session: &Mutex<Session>) -> MutexGuard<'_, Session> {
    session.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Wizard {
    account: Uuid,
    tab: Uuid,
    touched: i64,
    session: Arc<Mutex<Session>>,
}

struct Inner {
    context: Context,
    store: Store,
    catalog: Catalog,
    accounts: Accounts,
    limits: limits::ProfileLimits,
    backups: Backups,
    connections: Connections,
    jobs: OnceLock<Jobs>,
    urls: PlexUrls,
    /// The server's client id to Plex: the same while it runs.
    client_id: String,
    /// Plex Media Server's budget, shared by every call to it.
    budget: Budget,
    /// Only the job uses this sign-in. Planning stays private to a tab.
    session: Mutex<Session>,
    wizards: Mutex<Vec<Wizard>>,
    /// Held to read the move's state, and to end a run and forget its
    /// sign-in, as one: else a state read between the two could see an
    /// ended move still signed in, or a running one signed out.
    ending: tokio::sync::RwLock<()>,
    /// Raised as a stopped run is picked up, or another begun, holding
    /// [`Inner::ending`]: a job begun before then, still finishing a step
    /// of the run as it was stopped, brings, saves and tells nothing more
    /// ([`MovingIn::write`]), so what picking up set stands.
    picked_up: AtomicU64,
    /// The run whose job last ran here, with the sign-in as it began
    /// ([`Session::signed_in_at`]): its give-up forgets the sign-in only if
    /// it's still that one, not one made since (after a restart, say).
    ran_with: Mutex<Option<(Uuid, u64)>>,
    /// A run whose job gave up, but whose stop couldn't be saved: stopped
    /// as the move is next read ([`MovingIn::settle`]), as it has no job
    /// left to go on with it.
    unended: Mutex<Option<Unended>>,
    changes: broadcast::Sender<Change>,
    /// Told of each library whose works' ratings and labels the move wrote
    /// ([`MovingIn::ratings_written`]).
    ratings_written: context::Listeners<Uuid>,
    works_written: context::Listeners<Uuid>,
    /// Where else to look for Plex's folders (tests): the usual places
    /// otherwise.
    bases: Option<Vec<PathBuf>>,
    /// The blob store, for pictures chosen on Plex: given once it's made.
    blobs: OnceLock<metadata::Blobs>,
    /// Live TV's recordings, for Plex's DVR rules: given once they're made.
    recordings: OnceLock<live::recordings::Recordings>,
    /// Told as `finding` has looked for every title, before it decides
    /// whether to look again (tests).
    #[cfg(feature = "test-util")]
    looked: Option<OnLooked>,
}

/// A failed run whose stop couldn't be saved ([`Inner::unended`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Unended {
    id: Uuid,
    /// Whether stopping it forgets the sign-in: not for a run never queued.
    forget: bool,
    /// The sign-in as it failed ([`Session::signed_in_at`]): a sign-in
    /// since is kept.
    signed_in_at: u64,
}

/// What [`MovingIn::on_looked`] is told with: for tests.
#[cfg(feature = "test-util")]
pub type OnLooked = Arc<dyn Fn() -> jobs::BoxFuture<'static, ()> + Send + Sync>;

/// Moving in. Cheap to clone.
#[derive(Clone)]
pub struct MovingIn {
    inner: Arc<Inner>,
    wizard: Option<Arc<Mutex<Session>>>,
}

impl MovingIn {
    #[expect(clippy::too_many_arguments, reason = "the parts the move uses")]
    pub fn new(
        context: Context,
        db: Db,
        catalog: Catalog,
        accounts: Accounts,
        limits: limits::ProfileLimits,
        backups: Backups,
        connections: Connections,
        urls: PlexUrls,
    ) -> Self {
        let client_id = context.new_id().to_string();
        let budget = Budget::new(context.clone(), plex::limits());
        let (changes, _) = broadcast::channel(64);
        Self {
            wizard: None,
            inner: Arc::new(Inner {
                store: Store::new(db),
                context,
                catalog,
                accounts,
                limits,
                backups,
                connections,
                jobs: OnceLock::new(),
                urls,
                client_id,
                budget,
                session: Mutex::new(Session::default()),
                wizards: Mutex::default(),
                ending: tokio::sync::RwLock::new(()),
                picked_up: AtomicU64::new(0),
                ran_with: Mutex::new(None),
                unended: Mutex::new(None),
                changes,
                ratings_written: context::Listeners::default(),
                works_written: context::Listeners::default(),
                bases: None,
                blobs: OnceLock::new(),
                recordings: OnceLock::new(),
                #[cfg(feature = "test-util")]
                looked: None,
            }),
        }
    }

    /// Looks for Plex's folders under `bases` only: for tests.
    #[cfg(feature = "test-util")]
    pub fn with_bases(self, bases: Vec<PathBuf>) -> Self {
        let mut inner = Arc::try_unwrap(self.inner).unwrap_or_else(|_| unreachable!("not shared yet"));
        inner.bases = Some(bases);
        Self { inner: Arc::new(inner), wizard: self.wizard }
    }

    /// Tells `looked` each time `finding` has looked for every title, and
    /// waits for it: for tests of what changes while it looks.
    #[cfg(feature = "test-util")]
    pub fn on_looked(self, looked: OnLooked) -> Self {
        let mut inner = Arc::try_unwrap(self.inner).unwrap_or_else(|_| unreachable!("not shared yet"));
        inner.looked = Some(looked);
        Self { inner: Arc::new(inner), wizard: self.wizard }
    }

    /// Queues the move's job through `jobs`, given once the queue is made
    /// (the queue is made with the move's handler).
    pub fn set_jobs(&self, jobs: Jobs) {
        let _ = self.inner.jobs.set(jobs);
    }

    /// Keeps pictures chosen on Plex in `blobs`. Without it, they stay
    /// behind.
    pub fn set_blobs(&self, blobs: metadata::Blobs) {
        let _ = self.inner.blobs.set(blobs);
    }

    /// Brings Plex's DVR rules into `recordings`. Without it, they're
    /// listed in the report as Live TV not set up.
    pub fn set_recordings(&self, recordings: live::recordings::Recordings) {
        let _ = self.inner.recordings.set(recordings);
    }

    /// The move's job's handler.
    pub fn handler(&self) -> Arc<dyn Handler> {
        Arc::new(run::Mover(self.clone()))
    }

    /// Each change to the move from now on.
    pub fn changes(&self) -> broadcast::Receiver<Change> {
        self.inner.changes.subscribe()
    }

    /// Works whose fields, labels, pictures or dates added changed, for
    /// the event stream. A work may be in more than one library.
    pub fn works_written(&self) -> tokio::sync::mpsc::UnboundedReceiver<Uuid> {
        self.inner.works_written.listen()
    }

    /// Each library whose works' ratings or labels the move wrote from now
    /// on, told as its edits are done (or the step halts or fails): what
    /// plays is checked against them (accounts.md#limits), as for a scan's.
    pub fn ratings_written(&self) -> tokio::sync::mpsc::UnboundedReceiver<Uuid> {
        self.inner.ratings_written.listen()
    }

    /// Tells [`MovingIn::ratings_written`] of `library`.
    fn tell_ratings_written(&self, library: Uuid) {
        self.inner.ratings_written.send(library);
    }

    fn changed(&self, state: MoveStateName, step: Option<&str>) {
        let _ = self.inner.changes.send(Change { state, step: step.map(str::to_owned) });
    }

    /// A tab's sign-in and dry run. Bound the plans held for abandoned
    /// tabs. Any page of an administrator's asks about the move, so those
    /// that never signed in go first, but not the one the move may give its
    /// sign-in back to.
    pub fn for_tab(&self, account: Uuid, tab: Uuid) -> Self {
        let now = self.now();
        let from_tab = self.job_session().from_tab.clone();
        let mut wizards = self.inner.wizards.lock().unwrap_or_else(PoisonError::into_inner);
        let given_back = |w: &Wizard| from_tab.as_ref().is_some_and(|tab| Arc::ptr_eq(tab, &w.session));
        wizards.retain(|w| now - w.touched < 60 * 60 * 1000 || given_back(w));
        let session = if let Some(i) = wizards.iter().position(|w| w.account == account && w.tab == tab) {
            wizards.remove(i).session
        } else {
            if wizards.len() >= 32 {
                let unused = wizards.iter().position(|w| lock(&w.session).is_empty() && !given_back(w));
                let oldest = || wizards.iter().position(|w| !given_back(w));
                let gone = unused.or_else(oldest).unwrap_or(0);
                wizards.remove(gone);
            }
            Arc::default()
        };
        wizards.push(Wizard { account, tab, touched: now, session: session.clone() });
        Self { inner: self.inner.clone(), wizard: Some(session) }
    }

    fn job_session(&self) -> MutexGuard<'_, Session> {
        lock(&self.inner.session)
    }

    /// Only the winning start hands its credentials to the job, under
    /// the ending lock. Invalidate pending lookups on both sides.
    fn hand_over(&self, resumed: bool) {
        let Some(wizard) = &self.wizard else { return };
        let mut tab = lock(wizard);
        let mut job = self.job_session();
        let generation = job.generation + 1;
        *job = tab.take_and_reset();
        job.generation = generation;
        job.signed_in_at = if job.token.is_some() { generation } else { 0 };
        job.pin = None;
        job.from_tab = Some(wizard.clone());
        job.resumed = resumed;
    }

    /// Gives the job's sign-in back to the tab it came from, to start again
    /// with, unless that tab signed in again meanwhile: nothing else can
    /// use it once the move isn't running.
    fn hand_back(&self) {
        let (tab, old) = {
            let mut job = self.job_session();
            let Some(tab) = job.from_tab.take() else { return };
            (tab, job.take_and_reset())
        };
        let mut tab = lock(&tab);
        if tab.is_empty() {
            let generation = tab.generation + 1;
            let signed_in_at = if old.token.is_some() { generation } else { 0 };
            *tab = Session { generation, signed_in_at, ..old };
        }
    }

    /// Whether the running move has the sign-in this tab made to resume it.
    fn handed_over(&self) -> bool {
        let job = self.job_session();
        job.resumed
            && job.token.is_some()
            && self.wizard.as_ref().zip(job.from_tab.as_ref()).is_some_and(|(tab, from)| Arc::ptr_eq(tab, from))
    }

    fn session(&self) -> MutexGuard<'_, Session> {
        lock(self.wizard.as_deref().unwrap_or(&self.inner.session))
    }

    fn now(&self) -> i64 {
        self.inner.context.now_ms()
    }

    /// plex.tv's client, with every token held in its redactor.
    fn tv(&self) -> Result<PlexTv, MoveError> {
        let session = self.session();
        let mut tokens: Vec<&Secret> = session.token.iter().collect();
        tokens.extend(session.people.values());
        Ok(PlexTv::new(self.inner.context.clone(), self.inner.urls.clone(), self.inner.client_id.clone(), &tokens)?)
    }

    fn token(&self) -> Result<(Secret, u64), MoveError> {
        let session = self.session();
        session.token.clone().map(|t| (t, session.generation)).ok_or(MoveError::SignedOut)
    }

    /// Forgets the sign-in, and everything found with it.
    pub fn forget(&self) {
        self.session().take_and_reset();
    }

    // Signing in ----------------------------------------------------------------

    /// Starts Plex's PIN flow: the code, and the page to allow the server
    /// on. A sign-in before holds until this one is allowed.
    pub async fn start_sign_in(&self) -> Result<SignInStarted, MoveError> {
        let waiting = self.waiting_for_sign_in().await?;
        let (pin, url) = self.tv()?.start_pin().await?;
        let mut session = self.session();
        session.pin = Some((pin.id, waiting));
        Ok(SignInStarted { code: pin.code, url: url.to_string() })
    }

    /// Signs in with a token typed: checked with plex.tv. With an address,
    /// the server there is chosen too.
    pub async fn sign_in_with_token(
        &self,
        admin: Uuid,
        token: &str,
        address: Option<&str>,
    ) -> Result<SignInState, MoveError> {
        let token = token.trim();
        if token.is_empty() || token.len() > 256 || token.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(invalid("token", "movingIn.tokenUnusable", None));
        }
        let address = match address.map(str::trim).filter(|a| !a.is_empty()) {
            Some(address) => Some(parse_address(address)?),
            None => None,
        };
        let waiting = self.waiting_for_sign_in().await?;
        let token = Secret::new(token.to_owned());
        let tv =
            PlexTv::new(self.inner.context.clone(), self.inner.urls.clone(), self.inner.client_id.clone(), &[&token])?;
        // Checked first: one Plex refuses leaves the sign-in before as it is.
        let checked = self.whose(&tv, &token).await?;
        self.session().sign_in(token, checked, Some(admin));
        if let Some(address) = address {
            self.choose(None, Some(address)).await?;
        }
        let state = self.sign_in_state().await?;
        self.resumed(waiting).await?;
        Ok(state)
    }

    /// Whether the server is signed in to Plex: asks plex.tv whether the
    /// PIN was allowed, while one waits.
    pub async fn sign_in_state(&self) -> Result<SignInState, MoveError> {
        let (state, pin) = {
            let session = self.session();
            (session.sign_in_state(), session.pin)
        };
        let Some((pin, waiting)) = pin else {
            // The answer that said the move goes on may have been lost.
            let state = SignInState { signed_in: state.signed_in || self.handed_over(), ..state };
            return Ok(self.with_wrong_account(state).await);
        };
        let tv = self.tv()?;
        let Some(token) = tv.check_pin(pin).await? else {
            // Not allowed yet: a sign-in before still holds.
            let state = SignInState { waiting: true, ..self.session().sign_in_state() };
            return Ok(self.with_wrong_account(state).await);
        };
        let checked = self.whose(&tv.with_tokens(self.inner.context.clone(), &[&token])?, &token).await?;
        let (state, taken) = {
            // Checked and taken under one lock: another sign-in started
            // meanwhile (or this one taken by another poll) drops this one.
            let mut session = self.session();
            let taken = session.pin == Some((pin, waiting));
            if taken {
                session.sign_in(token, checked, None);
            }
            (session.sign_in_state(), taken)
        };
        let state = self.with_wrong_account(state).await;
        if taken {
            self.resumed(waiting).await?;
        }
        Ok(state)
    }

    /// `state`, saying whether this tab's account doesn't own the server the
    /// move under way is from, if that's known. Asked before the move may
    /// take its sign-in, and never what keeps it from that.
    async fn with_wrong_account(&self, state: SignInState) -> SignInState {
        let run = self.inner.store.latest().await.ok().flatten().filter(|run| run.state == store::RUNNING);
        let wrong_account = run.is_some_and(|run| {
            self.session().lacks(&run.server_id) || (self.handed_over() && self.job_session().lacks(&run.server_id))
        });
        SignInState { wrong_account, ..state }
    }

    /// Whose `token` is. With a move there already is, also which servers
    /// they have, so it's known at once whether they own its server; plex.tv
    /// not saying, the move finds out ([`Self::server_for`]).
    async fn whose(&self, tv: &PlexTv, token: &Secret) -> Result<Checked, MoveError> {
        if self.inner.store.latest().await?.is_none() {
            return Ok((tv.account(token).await?, None));
        }
        // Not waited for as long as an answer that's needed.
        let servers = tokio::time::timeout(plex::TRY_TIMEOUT, tv.servers(token));
        let (account, servers) = tokio::join!(tv.account(token), servers);
        Ok((account?, servers.ok().and_then(Result::ok)))
    }

    /// Refuses to move in again from `server` signed in to an account that
    /// doesn't own it. Not signed in, or with plex.tv not saying, the move
    /// goes on until it needs Plex.
    pub(crate) async fn owns(&self, server: &str) -> Result<(), MoveError> {
        let Ok((token, generation)) = self.token() else { return Ok(()) };
        let known = self.session().owns(server);
        if known == Some(true) {
            return Ok(());
        }
        let owned = match self.listed(&self.tv()?, &token, generation).await {
            Ok(resources) => own(&resources, server).is_some(),
            Err(_) => known.is_none(),
        };
        if owned { Ok(()) } else { Err(MoveError::NotOwned) }
    }

    /// The servers of the account signed in at `generation`, asked of
    /// plex.tv and kept with its sign-in, if it's still that one.
    async fn listed(&self, tv: &PlexTv, token: &Secret, generation: u64) -> Result<Vec<Resource>, PlexError> {
        let resources = tv.servers(token).await?;
        let mut session = self.session();
        if session.generation == generation {
            session.resources = Some(resources.clone());
        }
        Ok(resources)
    }

    /// An approval in a planning tab must not sign in a different move
    /// that started waiting while Plex's window was open.
    async fn waiting_for_sign_in(&self) -> Result<Option<Waiting>, MoveError> {
        if self.wizard.is_none() {
            return Ok(None);
        }
        let signed_in_at = self.job_session().signed_in_at;
        Ok(self
            .inner
            .store
            .latest()
            .await?
            .filter(|run| run.state == store::RUNNING && run.progress.waiting.as_deref() == Some(SIGN_IN))
            .map(|run| Waiting { run: run.id, signed_in_at }))
    }

    /// A run waiting for a sign-in goes on once there's one.
    async fn resumed(&self, waiting: Option<Waiting>) -> Result<(), MoveError> {
        if self.wizard.is_some() && waiting.is_none() {
            return Ok(());
        }
        let Some(jobs) = self.inner.jobs.get().cloned() else { return Ok(()) };
        let id = {
            let _ending = self.inner.ending.write().await;
            let Some(run) = self.inner.store.latest().await? else { return Ok(()) };
            if run.state != store::RUNNING {
                return Ok(());
            }
            if self.wizard.is_some() {
                let Some(waiting) = waiting.filter(|w| w.run == run.id) else { return Ok(()) };
                // Taken by a move with no sign-in it can go on with. One it
                // has gives way to the owner's, and, nobody knowing whose
                // either is, to a newer one; a sign-in as good that another
                // tab gave it since this window opened stays. Plex may have
                // gone away meanwhile: this one is needed once it's back.
                let owns = self.session().owns(&run.server_id);
                let needed = {
                    let job = self.job_session();
                    let known = job.owns(&run.server_id);
                    let newer = job.signed_in_at == waiting.signed_in_at;
                    !job.serves(&run) || (owns == Some(true) && known.is_none()) || (owns == known && newer)
                };
                if !needed || !matches!(run.progress.waiting.as_deref(), Some(SIGN_IN | "plex")) {
                    return Ok(());
                }
                self.hand_over(true);
                self.job_session().looking = Looking::Not;
                // Whose sign-in it has may be all that changes.
                self.changed(state_name(&run, self.waits_for(&run)), Some(&run.step));
            }
            run.id
        };
        jobs.wake();
        tokio::spawn(async move {
            let _ = jobs.hurry(MOVE, Some(&id.to_string())).await;
        });
        Ok(())
    }

    /// What `run`, under way, waits for now: not a sign-in once it has one
    /// it can go on with. That it waited stays saved until its step ends, so
    /// a restart, which forgets the sign-in, asks for one again.
    fn waits_for<'a>(&self, run: &'a store::Run) -> Option<&'a str> {
        run.progress.waiting.as_deref().filter(|waiting| *waiting != SIGN_IN || !self.job_session().serves(run))
    }

    /// What is told of as it changes, `run` staying on its step: what it
    /// waits for, and whether its sign-in is an account's that doesn't own
    /// its server.
    fn seen(&self, run: &store::Run) -> (Option<String>, bool) {
        (self.waits_for(run).map(str::to_owned), self.job_session().lacks(&run.server_id))
    }

    // The server ----------------------------------------------------------------

    /// The account's servers; owned ones are tried at the addresses plex.tv
    /// gives, briefly, to say whether they answer.
    pub async fn servers(&self) -> Result<Vec<ServerInfo>, MoveError> {
        let (token, generation) = self.token()?;
        let resources = self.listed(&self.tv()?, &token, generation).await?;
        let mut tries = tokio::task::JoinSet::new();
        for (index, resource) in resources.iter().enumerate() {
            if !resource.owned {
                continue;
            }
            let (this, resource, token) = (self.clone(), resource.clone(), server_token(resource, &token));
            tries.spawn(async move { (index, this.reach(&resource, &token, None).await.is_some()) });
        }
        let mut reachable = vec![false; resources.len()];
        while let Some(done) = tries.join_next().await {
            if let Ok((index, yes)) = done {
                reachable[index] = yes;
            }
        }
        let mut servers: Vec<ServerInfo> = resources
            .iter()
            .zip(reachable)
            .map(|(r, reachable)| ServerInfo {
                id: r.client_identifier.clone(),
                name: plex::trimmed(&r.name),
                owned: r.owned,
                reachable,
                version: r.product_version.clone(),
            })
            .collect();
        servers.sort_by_key(|s| !s.owned);
        Ok(servers)
    }

    /// The first of `resource`'s addresses (or `address`) where it answers
    /// as itself: local ones first, the relay last.
    async fn reach(&self, resource: &Resource, token: &Secret, address: Option<&Url>) -> Option<(Url, PlexServer)> {
        let mut connections: Vec<&plex::Connection> = resource.connections.iter().collect();
        connections.sort_by_key(|c| (c.relay, !c.local));
        let addresses: Vec<Url> = match address {
            Some(address) => vec![address.clone()],
            None => connections.iter().filter_map(|c| parse_address(&c.uri).ok()).collect(),
        };
        for address in addresses {
            let Ok(server) = PlexServer::new(
                self.inner.context.clone(),
                address.clone(),
                self.inner.client_id.clone(),
                self.inner.budget.clone(),
                &[token],
            )
            .await
            else {
                continue;
            };
            if server.identity().await.is_ok_and(|id| id == resource.client_identifier) {
                return Some((address, server));
            }
        }
        None
    }

    /// Chooses the server by its id (one of the account's, which it must
    /// own), or by its address (a server not reachable at the addresses
    /// plex.tv gives), and starts looking through it.
    pub async fn choose_server(
        &self,
        admin: Uuid,
        id: Option<&str>,
        address: Option<&str>,
    ) -> Result<ServerInfo, MoveError> {
        self.session().admin = Some(admin);
        let address = match address.map(str::trim).filter(|a| !a.is_empty()) {
            Some(address) => Some(parse_address(address)?),
            None => None,
        };
        if id.is_none() && address.is_none() {
            return Err(invalid("id", "movingIn.whichServer", None));
        }
        self.choose(id, address).await
    }

    async fn choose(&self, id: Option<&str>, address: Option<Url>) -> Result<ServerInfo, MoveError> {
        let (token, generation) = self.token()?;
        let known = self.session().resources.clone();
        // Listed anew where it isn't among those known: it may be theirs since.
        let owned = async |server: &str| {
            if let Some(resource) = known.as_deref().and_then(|resources| own(resources, server)) {
                return Ok(resource.clone());
            }
            match self.listed(&self.tv()?, &token, generation).await {
                Ok(listed) => own(&listed, server).cloned().ok_or(MoveError::NotOwned),
                Err(PlexError::Unreachable(_)) if known.is_some() => Err(MoveError::NotOwned),
                Err(err) => Err(err.into()),
            }
        };
        let (resource, address, server) = match (id, address) {
            (Some(id), address) => {
                let resource = owned(id).await?;
                let token = server_token(&resource, &token);
                let reached = match self.reach(&resource, &token, address.as_ref()).await {
                    Some(reached) => Some(reached),
                    // Chosen again by id (a catch-up): the address the last
                    // move reached it at, where plex.tv's don't answer.
                    None if address.is_none() => match self.inner.store.latest().await? {
                        Some(run) if run.server_id == id => match parse_address(&run.address) {
                            Ok(last) => self.reach(&resource, &token, Some(&last)).await,
                            Err(_) => None,
                        },
                        _ => None,
                    },
                    None => None,
                };
                let (address, server) = reached.ok_or(MoveError::Unreachable)?;
                (resource, address, server)
            }
            (None, Some(address)) => {
                // Which server is there, asked without a token: the token
                // goes to it only once it's the account's own.
                let unknown = PlexServer::new(
                    self.inner.context.clone(),
                    address.clone(),
                    self.inner.client_id.clone(),
                    self.inner.budget.clone(),
                    &[],
                )
                .await?;
                let machine = unknown.identity().await?;
                let resource = owned(&machine).await?;
                let token = server_token(&resource, &token);
                let server = PlexServer::new(
                    self.inner.context.clone(),
                    address.clone(),
                    self.inner.client_id.clone(),
                    self.inner.budget.clone(),
                    &[&token],
                )
                .await?;
                (resource, address, server)
            }
            (None, None) => return Err(invalid("id", "movingIn.whichServer", None)),
        };
        let info = ServerInfo {
            id: resource.client_identifier.clone(),
            name: plex::trimmed(&resource.name),
            owned: true,
            reachable: true,
            version: resource.product_version.clone(),
        };
        let chosen = Chosen { info: info.clone(), address, server, token: server_token(&resource, &token) };
        let generation = {
            let mut session = self.session();
            if session.generation != generation {
                return Err(MoveError::SignedOut);
            }
            // A look at a server chosen before, still going, writes nothing
            // more: what it found isn't this one's.
            session.generation += 1;
            session.chosen = Some(chosen);
            session.looking = Looking::Busy(Checks::default());
            session.people.clear();
            session.generation
        };
        self.look(generation);
        Ok(info)
    }

    /// Looks through the chosen server in the background: the dry run.
    fn look(&self, generation: u64) {
        let this = self.clone();
        tokio::spawn(async move {
            let found = find::find(&this, generation).await;
            let mut session = this.session();
            if session.generation != generation {
                return;
            }
            session.looking = match found {
                Ok(looked) => Looking::Ready(Box::new(looked)),
                Err(err) => {
                    tracing::warn!("Plex couldn't be looked through: {err}");
                    Looking::Failed(err)
                }
            };
        });
    }

    /// Notes how far looking has got.
    fn checked(&self, generation: u64, check: impl FnOnce(&mut Checks)) {
        let mut session = self.session();
        if session.generation == generation
            && let Looking::Busy(checks) = &mut session.looking
        {
            check(checks);
        }
    }

    /// What was found, or how far looking has got.
    pub async fn plan(&self) -> Result<PlanAnswer, MoveError> {
        let generation = {
            let session = self.session();
            if session.token.is_none() {
                return Err(MoveError::SignedOut);
            }
            if session.chosen.is_none() {
                return Err(MoveError::NoServer);
            }
            match &session.looking {
                Looking::Busy(checks) => return Ok(PlanAnswer { ready: false, checks: *checks, plan: None }),
                Looking::Ready(looked) => {
                    let checks = Checks { libraries: true, folders: true, people: true, watched: true };
                    return Ok(PlanAnswer { ready: true, checks, plan: Some(looked.plan.clone()) });
                }
                Looking::Failed(err) => return Err(err.clone()),
                Looking::Not => session.generation,
            }
        };
        self.session().looking = Looking::Busy(Checks::default());
        self.look(generation);
        Ok(PlanAnswer { ready: false, checks: Checks::default(), plan: None })
    }

    /// Checks where this server sees `plex_path`, one of Plex's folders:
    /// taken when one of Plex's files is there with its size. The other
    /// folders not found yet are looked for from it.
    pub async fn check_folder(&self, plex_path: &str, path: &str) -> Result<FolderCheck, MoveError> {
        let path = path.trim();
        let here = PathBuf::from(path);
        if path.is_empty() || !here.is_absolute() || path.contains('\0') || path.len() > 4096 {
            return Err(invalid("path", "movingIn.wholePath", None));
        }
        let (mut looked, generation) = {
            let session = self.session();
            let looked = match &session.looking {
                Looking::Ready(looked) => looked.as_ref().clone(),
                Looking::Busy(_) | Looking::Not => return Err(invalid("plex_path", "movingIn.stillLooking", None)),
                Looking::Failed(err) => return Err(err.clone()),
            };
            (looked, session.generation)
        };
        let (section, samples) = looked
            .samples
            .iter()
            .find(|((_, p), _)| p == plex_path)
            .map(|((s, _), samples)| (s.clone(), samples.clone()))
            .ok_or_else(|| invalid("plex_path", "movingIn.noSuchFolder", None))?;
        let mut listed = folders::Listed::default();
        let checked = folders::check(&here, &samples, &mut listed).await;
        let example = looked.plan.libraries.iter().find(|l| l.section == section).and_then(|l| l.example.clone());
        let sampled = samples.len().min(folders::SAMPLES_AT_MOST);
        // With none of Plex's files to check by, the folder must at least
        // be there.
        let there = tokio::fs::metadata(&here).await.is_ok_and(|m| m.is_dir());
        if (checked == 0 && sampled > 0) || !there {
            return Ok(FolderCheck { found: false, checked: 0, sampled: sampled as u32, example, also: Vec::new() });
        }
        let answered = (plex_path.to_owned(), path.to_owned());
        set_folder(&mut looked.plan, plex_path, path, checked as u32, sampled as u32, FolderHow::Answered);
        let mut also = Vec::new();
        let unfound: Vec<(String, String)> = looked
            .plan
            .libraries
            .iter()
            .flat_map(|l| {
                l.folders.iter().filter(|f| f.path.is_none()).map(|f| (l.section.clone(), f.plex_path.clone()))
            })
            .collect();
        for (other_section, other) in unfound {
            let samples = looked.samples.get(&(other_section, other.clone())).cloned().unwrap_or_default();
            for (base, under) in folders::derived(&other, std::slice::from_ref(&answered)) {
                let Some(candidate) = folders::resolve(&base, &under, &mut listed).await else { continue };
                let n = folders::check(&candidate, &samples, &mut listed).await;
                let there = tokio::fs::metadata(&candidate).await.is_ok_and(|m| m.is_dir());
                if there && (n > 0 || samples.is_empty()) {
                    let candidate = candidate.to_string_lossy().into_owned();
                    let sampled = samples.len().min(folders::SAMPLES_AT_MOST) as u32;
                    set_folder(&mut looked.plan, &other, &candidate, n as u32, sampled, FolderHow::Derived);
                    also.push(PlanFolder {
                        plex_path: other.clone(),
                        path: Some(candidate),
                        checked: n as u32,
                        sampled,
                        how: FolderHow::Derived,
                    });
                    break;
                }
            }
        }
        let here_libraries = self.libraries_here().await?;
        let mut session = self.session();
        if session.generation != generation {
            // Another server was chosen meanwhile, or the sign-in forgotten.
            return Err(invalid("plex_path", "movingIn.stillLooking", None));
        }
        // Into the plan as it is now: another check may have answered
        // meanwhile, and keeps its answer.
        if let Looking::Ready(current) = &mut session.looking {
            let current = current.as_mut();
            set_folder(&mut current.plan, plex_path, path, checked as u32, sampled as u32, FolderHow::Answered);
            for folder in &also {
                let open = current
                    .plan
                    .libraries
                    .iter()
                    .any(|l| l.folders.iter().any(|f| f.plex_path == folder.plex_path && f.path.is_none()));
                if open && let Some(found) = &folder.path {
                    set_folder(
                        &mut current.plan,
                        &folder.plex_path,
                        found,
                        folder.checked,
                        folder.sampled,
                        FolderHow::Derived,
                    );
                }
            }
            for library in &mut current.plan.libraries {
                find::classify(library, &here_libraries, &current.samples);
            }
        }
        drop(session);
        Ok(FolderCheck { found: true, checked: checked as u32, sampled: sampled as u32, example: None, also })
    }

    /// This server's libraries on this computer: their ids, names and
    /// folders.
    async fn libraries_here(&self) -> Result<Vec<find::Here>, MoveError> {
        let this_computer = sources_local::this_computer(&self.inner.connections)
            .await
            .map_err(|err| MoveError::Internal(err.to_string()))?;
        let mut out = Vec::new();
        for library in self.inner.catalog.libraries().await? {
            if let Some(detail) = self.inner.catalog.library(library.id).await? {
                let roots = detail
                    .locations
                    .iter()
                    .filter(|l| l.connection == this_computer)
                    .map(|l| (l.id, PathBuf::from(&l.root)))
                    .collect();
                out.push(find::Here { id: library.id, name: library.name, kind: library.kind, roots });
            }
        }
        Ok(out)
    }

    // Starting ------------------------------------------------------------------

    /// Starts the move with `request`'s choices, for the administrator of
    /// `account` and `profile`: checked against what was found, PINs typed
    /// checked with Plex. With `again`, Move in again: picks up a stopped
    /// move, or catches up with the last move's choices. The run's id.
    pub async fn start(&self, account: Uuid, profile: Uuid, request: StartRequest) -> Result<Uuid, MoveError> {
        let latest = self.latest().await?;
        if latest.as_ref().is_some_and(|r| r.state == store::RUNNING) {
            return Err(MoveError::Running);
        }
        if request.again {
            let latest = latest.ok_or(MoveError::NotFound)?;
            self.owns(&latest.server_id).await?;
            // PINs typed again, a restart or a catch-up having forgotten
            // them: checked with Plex, so they need the sign-in.
            let pins = self.pins_again(&latest, &request).await?;
            // Picking up needs no sign-in to start otherwise: a step that
            // reads Plex waits for one.
            if latest.state == store::STOPPED {
                // Its job may still be ending the step it was stopped at: it
                // brings and saves nothing once this is raised. The run is
                // read again under the lock, so what that job saved while
                // the PINs were checked stands. Queued and told of under it
                // too, so a give-up of that job sees the run was picked up
                // ([`Self::end_gave_up`]).
                let _ending = self.inner.ending.write().await;
                let stopped = self.inner.store.latest().await?.filter(|r| r.id == latest.id);
                let stopped = stopped.ok_or(MoveError::Running)?;
                let (step, progress, choices) = to_pick_up(stopped, pins);
                if !self.inner.store.resume(latest.id, &step, &progress, &choices).await? {
                    return Err(MoveError::Running);
                }
                self.inner.picked_up.fetch_add(1, Ordering::SeqCst);
                self.settled(latest.id);
                self.queue_held(latest.id).await?;
                self.changed(MoveStateName::Running, Some(&step));
                return Ok(latest.id);
            }
            // A catch-up, with the last move's choices, at the server it
            // was read at, and the PINs typed again.
            self.token()?;
            let mut choices = latest.choices.clone();
            // Plex libraries the last move didn't bring, chosen now: merged
            // with the earlier choices, from what looking through Plex found.
            let mut wanted: Vec<&LibraryRequest> = Vec::new();
            for asked in &request.libraries {
                if asked.bring
                    && !choices.libraries.iter().any(|l| l.section == asked.section)
                    && !wanted.iter().any(|w| w.section == asked.section)
                {
                    wanted.push(asked);
                }
            }
            if !wanted.is_empty() {
                let looked = {
                    let session = self.session();
                    let same = session.chosen.as_ref().is_some_and(|c| c.info.id == latest.server_id);
                    if !same {
                        // Another server chosen since, or none (a restart): it's chosen again first.
                        return Err(MoveError::NoServer);
                    }
                    match &session.looking {
                        Looking::Ready(looked) => looked.as_ref().clone(),
                        Looking::Failed(err) => return Err(err.clone()),
                        _ => return Err(invalid("libraries", "movingIn.stillLooking", None)),
                    }
                };
                let here = self.libraries_here().await?;
                for asked in wanted {
                    let library = looked
                        .plan
                        .libraries
                        .iter()
                        .find(|l| l.section == asked.section)
                        .ok_or_else(|| invalid("libraries", "movingIn.noSuchLibrary", asked.section.clone()))?;
                    if let Some(choice) = library_choice(library, Some(asked), &here)? {
                        choices.libraries.push(choice);
                    }
                }
            }
            for person in &mut choices.people {
                person.pin_hash = pins.iter().find(|(u, _)| *u == person.plex_user).map(|(_, h)| h.clone());
            }
            choices.admin_pin = None;
            return self
                .add_run(
                    "catch_up",
                    &latest.server_id,
                    &latest.server_name,
                    &latest.address,
                    account,
                    profile,
                    &choices,
                )
                .await;
        }
        let (token, generation) = self.token()?;
        let (chosen, looked) = {
            let session = self.session();
            let chosen = session.chosen.clone().ok_or(MoveError::NoServer)?;
            let looked = match &session.looking {
                Looking::Ready(looked) => looked.as_ref().clone(),
                Looking::Failed(err) => return Err(err.clone()),
                _ => return Err(invalid("libraries", "movingIn.stillLooking", None)),
            };
            (chosen, looked)
        };
        let choices = self.choices(&chosen, &looked, &token, generation, profile, account, &request).await?;
        let kind = if self.inner.store.finished_from(&chosen.info.id).await? { "catch_up" } else { "first" };
        self.add_run(kind, &chosen.info.id, &chosen.info.name, chosen.address.as_str(), account, profile, &choices)
            .await
    }

    /// Checks a Home user's Plex PIN with Plex, by switching to them, before
    /// the move starts: "Check with Plex" on People. Nothing is kept but
    /// the token Plex gives for them, in memory, to read their history
    /// with; the move checks the PIN again as it starts.
    pub async fn check_pin(&self, plex_user: &str, pin: &str) -> Result<(), MoveError> {
        let (token, generation) = self.token()?;
        let (server, uuid) = {
            let session = self.session();
            let chosen = session.chosen.as_ref().ok_or(MoveError::NoServer)?;
            let looked = match &session.looking {
                Looking::Ready(looked) => looked,
                Looking::Failed(err) => return Err(err.clone()),
                _ => return Err(invalid("pin", "movingIn.stillLooking", None)),
            };
            let person = looked
                .plan
                .people
                .iter()
                .find(|p| p.plex_user == plex_user && p.kind != PersonKind::You)
                .ok_or_else(|| invalid("plex_user", "movingIn.notInHome", plex_user.to_owned()))?;
            let uuid = looked.users.get(&person.plex_user).map(|(uuid, _)| uuid.clone()).unwrap_or_default();
            (chosen.info.id.clone(), uuid)
        };
        let pin = pin.trim();
        // The same check as a profile's PIN, before Plex is asked.
        self.inner.accounts.hash_pin(pin).await.map_err(|_| invalid("pin", "auth.pinDigits", plex_user.to_owned()))?;
        self.switch_to(&token, generation, &server, plex_user, &uuid, Some(pin)).await.map_err(|err| match err {
            MoveError::Refused => invalid("pin", "movingIn.wrongPin", plex_user.to_owned()),
            err => err,
        })?;
        Ok(())
    }

    /// The PINs `request` types again for `latest`'s protected people, each
    /// checked by switching to them on Plex (which keeps their token, to
    /// read their history with): by Plex user, hashed. The rest of the
    /// request is the last move's.
    async fn pins_again(
        &self,
        latest: &store::Run,
        request: &StartRequest,
    ) -> Result<Vec<(String, String)>, MoveError> {
        let typed: Vec<(&PersonRequest, &str)> = request
            .people
            .iter()
            .filter_map(|r| Some((r, r.pin.as_deref().map(str::trim).filter(|p| !p.is_empty())?)))
            .collect();
        if typed.is_empty() {
            return Ok(Vec::new());
        }
        let (token, generation) = self.token()?;
        let mut pins = Vec::new();
        for (asked, pin) in typed {
            let choice = latest
                .choices
                .people
                .iter()
                .find(|p| p.plex_user == asked.plex_user && !p.owner && p.becomes != Becomes::LeaveOut)
                .ok_or_else(|| invalid("people", "movingIn.noSuchPerson", asked.plex_user.clone()))?;
            let hash = self
                .inner
                .accounts
                .hash_pin(pin)
                .await
                .map_err(|_| invalid("people", "auth.pinDigits", asked.plex_user.clone()))?;
            self.switch_to(&token, generation, &latest.server_id, &choice.plex_user, &choice.uuid, Some(pin))
                .await
                .map_err(|err| match err {
                    MoveError::Refused => invalid("people", "movingIn.wrongPin", asked.plex_user.clone()),
                    err => err,
                })?;
            pins.push((choice.plex_user.clone(), hash));
        }
        Ok(pins)
    }

    #[expect(clippy::too_many_arguments, reason = "a run's columns")]
    async fn add_run(
        &self,
        kind: &str,
        server_id: &str,
        server_name: &str,
        address: &str,
        account: Uuid,
        profile: Uuid,
        choices: &Choices,
    ) -> Result<Uuid, MoveError> {
        let id = self.inner.context.new_id();
        let now = self.now();
        let store = &self.inner.store;
        let _ending = self.inner.ending.write().await;
        if !store.add_run(id, kind, server_id, server_name, address, account, profile, choices, STEPS[0], now).await? {
            return Err(MoveError::Running);
        }
        self.inner.picked_up.fetch_add(1, Ordering::SeqCst);
        self.queue_held(id).await?;
        tracing::info!(run = %id, kind, "moving in from Plex started");
        self.changed(MoveStateName::Running, Some(STEPS[0]));
        Ok(id)
    }

    /// Stops run `id` if it's running, saying `why`, and forgets the
    /// sign-in (with `forget`), as one, [`Inner::ending`] held: whether it
    /// was running. A failed run whose stop
    /// can't be saved is stopped as the move is next read
    /// ([`Self::settle`]); once saved, or picked up, it isn't. A sign-in
    /// kept goes back to its tab.
    async fn stop_held(&self, id: Uuid, why: &str, forget: bool) -> Result<bool, db::DbError> {
        let result = self.inner.store.stop_running(id, why, self.now()).await;
        if matches!(result, Ok(true)) {
            if forget {
                self.job_session().take_and_reset();
            } else {
                self.hand_back();
            }
        }
        match &result {
            Ok(_) => self.settled(id),
            Err(_) if why == FAILED => {
                let signed_in_at = self.job_session().signed_in_at;
                *self.unended() = Some(Unended { id, forget, signed_in_at });
            }
            Err(_) => {}
        }
        result
    }

    /// Run `id` needs no [settling](Self::settle): stopped, or picked up.
    /// Called holding [`Inner::ending`].
    fn settled(&self, id: Uuid) {
        let mut unended = self.unended();
        if unended.is_some_and(|u| u.id == id) {
            *unended = None;
        }
    }

    /// Stops run `id` as failed, its job having given up (or never
    /// queued: then, without `forget`, the sign-in is kept for starting
    /// again), and tells of it.
    pub(crate) async fn end_failed(&self, id: Uuid, forget: bool) -> Result<(), MoveError> {
        let _ending = self.inner.ending.write().await;
        let stopped = self.stop_held(id, FAILED, forget).await;
        self.ended_failed(id, stopped, false)
    }

    /// Run `id`'s job couldn't use the sign-in it began with.
    pub(crate) fn couldnt_sign_in(&self, id: Uuid) {
        let ran_with = *self.inner.ran_with.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, signed_in_at)) = ran_with.filter(|(run, _)| *run == id) {
            self.job_session().refused = signed_in_at;
        }
    }

    /// Run `id`'s job begins to run, with the sign-in as it is now.
    pub(crate) fn running(&self, id: Uuid) {
        let signed_in_at = self.job_session().signed_in_at;
        *self.inner.ran_with.lock().unwrap_or_else(PoisonError::into_inner) = Some((id, signed_in_at));
    }

    /// Stops run `id` as failed, its job having given up with `error`, and
    /// forgets the sign-in it ran with; not if the run was picked up again
    /// since its job began, as its job, queued again then, goes on with
    /// it. Picking up queues the job holding [`Inner::ending`], so this
    /// sees it under the lock.
    pub(crate) async fn end_gave_up(&self, id: Uuid, error: &str) -> Result<(), MoveError> {
        let _ending = self.inner.ending.write().await;
        let again = match self.inner.jobs.get() {
            Some(jobs) => jobs.queued_again(MOVE, &id.to_string()).await,
            None => Ok(false),
        };
        let stopped = match again {
            Ok(true) => return Ok(()),
            Ok(false) => {
                tracing::error!(run = %id, "moving in from Plex failed for good: {error}");
                let ran_with = *self.inner.ran_with.lock().unwrap_or_else(PoisonError::into_inner);
                let signed_in_at = self.job_session().signed_in_at;
                let forget = signed_in_at != 0 && ran_with == Some((id, signed_in_at));
                self.stop_held(id, FAILED, forget).await
            }
            Err(err) => Err(err),
        };
        self.ended_failed(id, stopped, false)
    }

    /// Says how stopping run `id` as failed went, still holding
    /// [`Inner::ending`], so it isn't told of after the run is picked up:
    /// `again`, as it's [settled](Self::settle), a failure is said quietly.
    fn ended_failed(&self, id: Uuid, stopped: Result<bool, db::DbError>, again: bool) -> Result<(), MoveError> {
        match stopped {
            Ok(stopped) => {
                if stopped {
                    self.changed(MoveStateName::Stopped, None);
                }
                Ok(())
            }
            Err(err) => {
                if again {
                    tracing::debug!(run = %id, "a failed move still can't be marked stopped: {err}");
                } else {
                    tracing::error!(run = %id, "a failed move couldn't be marked stopped: {err}");
                }
                Err(err.into())
            }
        }
    }

    /// Stops the run whose job gave up, if its stop couldn't be saved
    /// then: tried again before the move is read, so it doesn't stay
    /// running with no job to go on with it. Not if it was stopped, or
    /// picked up, while this waited for [`Inner::ending`].
    async fn settle(&self) -> Result<(), MoveError> {
        let Some(unended) = *self.unended() else { return Ok(()) };
        let _ending = self.inner.ending.write().await;
        if *self.unended() != Some(unended) {
            return Ok(());
        }
        let signed_in_at = self.job_session().signed_in_at;
        let forget = unended.forget && signed_in_at != 0 && signed_in_at == unended.signed_in_at;
        let stopped = self.stop_held(unended.id, FAILED, forget).await;
        self.ended_failed(unended.id, stopped, true)
    }

    /// The latest run, once a failed one is [settled](Self::settle).
    async fn latest(&self) -> Result<Option<store::Run>, MoveError> {
        self.settle().await?;
        Ok(self.inner.store.latest().await?)
    }

    /// At start: a run left running with no job to go on with it (its job
    /// gave up and its stop couldn't be saved, or the server stopped before
    /// its job was queued) stops, as failed; what a finished run read and
    /// kept goes, if it couldn't as it finished. Called before the move can
    /// be started, so no run is between its start and its job.
    pub async fn recover(&self) -> Result<(), MoveError> {
        let orphan = self.end_orphaned().await;
        if let Err(err) = self.inner.store.forget_finished().await {
            tracing::warn!("what finished moves read can't be cleared yet: {err}");
        }
        orphan
    }

    async fn end_orphaned(&self) -> Result<(), MoveError> {
        let Some(jobs) = self.inner.jobs.get() else { return Ok(()) };
        let Some(run) = self.inner.store.latest().await? else { return Ok(()) };
        if run.state != store::RUNNING || !jobs.queued(MOVE, &[run.id.to_string()]).await?.is_empty() {
            return Ok(());
        }
        tracing::warn!(run = %run.id, "a move left running with no job to go on with it stops, as failed");
        self.end_failed(run.id, true).await
    }

    fn unended(&self) -> MutexGuard<'_, Option<Unended>> {
        self.inner.unended.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues the job of `run`, just made running, [`Inner::ending`] held.
    /// One that can't be queued stops, as failed, keeping the sign-in,
    /// rather than stay running with no job.
    async fn queue_held(&self, run: Uuid) -> Result<(), MoveError> {
        self.hand_over(false);
        let queued = match self.inner.jobs.get() {
            Some(jobs) => {
                jobs.queue(MOVE, &run.to_string(), Class::Upkeep, true).await.map(|_| ()).map_err(MoveError::from)
            }
            None => Err(MoveError::Internal("the queue isn't there".into())),
        };
        if queued.is_ok() {
            if self.wizard.is_some() {
                self.job_session().looking = Looking::Not;
            }
        } else {
            // Before the stop, which may not be saved either.
            self.hand_back();
            let stopped = self.stop_held(run, FAILED, false).await;
            let _ = self.ended_failed(run, stopped, false);
        }
        queued
    }

    /// The choices, from what was found and what the request says, checked.
    #[expect(clippy::too_many_arguments, reason = "what checking the choices needs")]
    async fn choices(
        &self,
        chosen: &Chosen,
        looked: &Looked,
        token: &Secret,
        generation: u64,
        profile: Uuid,
        account: Uuid,
        request: &StartRequest,
    ) -> Result<Choices, MoveError> {
        let here = self.libraries_here().await?;
        let mut libraries = Vec::new();
        for library in &looked.plan.libraries {
            let asked = request.libraries.iter().find(|r| r.section == library.section);
            if let Some(choice) = library_choice(library, asked, &here)? {
                libraries.push(choice);
            }
        }
        if libraries.is_empty() {
            return Err(invalid("libraries", "movingIn.nothingToBring", None));
        }
        let own_profiles = self.inner.accounts.account_profiles(account).await?;
        let mut people = Vec::new();
        for person in &looked.plan.people {
            let asked = request.people.iter().find(|r| r.plex_user == person.plex_user);
            let (uuid, username) = looked.users.get(&person.plex_user).cloned().unwrap_or_default();
            let owner = person.kind == PersonKind::You;
            let mut becomes = asked.map_or(person.becomes, |r| r.becomes);
            if owner && becomes != Becomes::LeaveOut {
                becomes = Becomes::Profile;
            }
            let mut joined = None;
            match becomes {
                Becomes::Account if !person.can_be_account => {
                    return Err(invalid("people", "movingIn.cantBeAccount", person.plex_user.clone()));
                }
                Becomes::Join => {
                    let target = asked.and_then(|r| r.profile).or(person.profile);
                    let target = target.filter(|t| own_profiles.iter().any(|p| p.id == *t && *t != profile));
                    joined =
                        Some(target.ok_or_else(|| invalid("people", "movingIn.joinWhich", person.plex_user.clone()))?);
                }
                _ => {}
            }
            if becomes == Becomes::Profile && person.found_again {
                joined = person.profile;
            }
            let pin = asked.and_then(|r| r.pin.as_deref()).map(str::trim).filter(|p| !p.is_empty());
            let mut pin_hash = None;
            if let Some(pin) = pin
                && becomes != Becomes::LeaveOut
                && !owner
            {
                let hash = self
                    .inner
                    .accounts
                    .hash_pin(pin)
                    .await
                    .map_err(|_| invalid("people", "auth.pinDigits", person.plex_user.clone()))?;
                // Checked by switching to them on Plex: the token it gives
                // reads their history.
                self.switch_to(token, generation, &chosen.info.id, &person.plex_user, &uuid, Some(pin)).await.map_err(
                    |err| match err {
                        MoveError::Refused => invalid("people", "movingIn.wrongPin", person.plex_user.clone()),
                        err => err,
                    },
                )?;
                pin_hash = Some(hash);
            }
            people.push(PersonChoice {
                plex_user: person.plex_user.clone(),
                uuid,
                name: person.name.clone(),
                username,
                owner,
                // The owner's own PIN is typed, never checked with Plex.
                protected: person.protected && !owner,
                becomes,
                profile: joined,
                pin_hash,
                limits: person.limits.clone(),
            });
        }
        let admin_pin = match request.pin.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            Some(pin) => {
                Some(self.inner.accounts.hash_pin(pin).await.map_err(|_| invalid("pin", "auth.pinDigits", None))?)
            }
            None => None,
        };
        let _ = profile;
        Ok(Choices { libraries, people, bring: request.bring.unwrap_or_default(), admin_pin })
    }

    /// Switches to a Home user on Plex (with their PIN, where it's asked
    /// for), and keeps their token for the server: their history is read
    /// with it.
    async fn switch_to(
        &self,
        token: &Secret,
        generation: u64,
        server: &str,
        plex_user: &str,
        uuid: &str,
        pin: Option<&str>,
    ) -> Result<Secret, MoveError> {
        let tv = self.tv()?;
        let theirs = tv.switch(token, if uuid.is_empty() { plex_user } else { uuid }, pin).await?;
        let tv = tv.with_tokens(self.inner.context.clone(), &[token, &theirs])?;
        let resources = tv.servers(&theirs).await?;
        let for_server = resources
            .iter()
            .find(|r| r.client_identifier == server)
            .and_then(|r| r.access_token.clone())
            .map(Secret::new)
            .unwrap_or(theirs);
        let mut session = self.session();
        if session.generation == generation {
            session.people.insert(plex_user.to_owned(), for_server.clone());
        }
        Ok(for_server)
    }

    // The move as it is ---------------------------------------------------------

    /// The move's state, the latest run's progress, and what Undo restores.
    pub async fn state(&self) -> Result<MoveState, MoveError> {
        // The run and the sign-in as one: no run ends between the two.
        // Its failure is the stop's own, said as it's tried.
        let _ = self.settle().await;
        let (latest, signed_in, wrong_account) = {
            let _ending = self.inner.ending.read().await;
            let mut latest = self.inner.store.latest().await?;
            let running = latest.as_ref().is_some_and(|run| run.state == store::RUNNING);
            if let Some(run) = latest.as_mut().filter(|_| running) {
                run.progress.waiting = self.waits_for(run).map(str::to_owned);
            }
            let session = if running { self.job_session() } else { self.session() };
            let wrong_account = latest.as_ref().is_some_and(|run| session.lacks(&run.server_id));
            let signed_in = session.token.is_some();
            drop(session);
            (latest, signed_in, wrong_account)
        };
        let Some(run) = latest else {
            return Ok(MoveState {
                state: MoveStateName::None,
                signed_in,
                wrong_account,
                run: None,
                report: false,
                undo: None,
            });
        };
        let state = state_name(&run, run.progress.waiting.as_deref());
        let report = run.has_report && run.ended.is_some_and(|e| e >= self.now() - REPORT_KEPT_MS);
        let undo = match &run.backup {
            Some(backup) if run.state != store::RUNNING => match self.inner.backups.path_of(backup).await {
                Ok(Some(_)) => Some(UndoInfo {
                    backup: backup.clone(),
                    kind: if run.kind == "first" { "before_moving_in" } else { "before_catching_up" }.to_owned(),
                    run_kind: run.kind.clone(),
                    started: run.started,
                }),
                _ => None,
            },
            _ => None,
        };
        let info = RunInfo {
            id: run.id,
            kind: run.kind.clone(),
            server_id: run.server_id.clone(),
            server_name: run.server_name.clone(),
            step: run.step.clone(),
            steps: STEPS.iter().map(|s| (*s).to_owned()).collect(),
            started: run.started,
            ended: run.ended,
            why: run.why.clone(),
            progress: run.progress.clone(),
        };
        Ok(MoveState { state, signed_in, wrong_account, run: Some(info), report, undo })
    }

    /// The last run's report, for a week after it ended.
    pub async fn report(&self) -> Result<Option<serde_json::Value>, MoveError> {
        let now = self.now();
        self.inner.store.forget_reports(now - REPORT_KEPT_MS).await?;
        let Some(run) = self.inner.store.latest().await? else { return Ok(None) };
        Ok(self.inner.store.report(run.id, now - REPORT_KEPT_MS).await?)
    }

    /// Stops the move, keeping what came over, and forgets the sign-in.
    pub async fn stop(&self) -> Result<(), MoveError> {
        // Forgotten as the run stops (stop_run), not before: meanwhile the
        // move would read as running and signed out. Forgotten all the
        // same if the run couldn't be stopped.
        // Not settled first: stopping it settles a failed run too.
        let stopped = match self.inner.store.latest().await {
            Ok(Some(run)) => self.stop_run(run.id).await,
            Ok(None) => Ok(()),
            Err(err) => Err(err.into()),
        };
        self.forget();
        if stopped.is_err() {
            self.job_session().take_and_reset();
        }
        stopped
    }

    /// Stops run `id` if it's the one running, as Stop does (Activity →
    /// Tasks cancels the move's job so); its jobs waiting go.
    pub async fn stop_run(&self, id: Uuid) -> Result<(), MoveError> {
        // A failed move whose stop couldn't be saved stops as failed.
        let why = if self.unended().is_some_and(|u| u.id == id) { FAILED } else { "stopped" };
        // Its job cancelled and the stop told of under the lock too: picked
        // up in between, the job cancelled would be the one just queued.
        let _ending = self.inner.ending.write().await;
        if !self.stop_held(id, why, true).await? {
            return Ok(());
        }
        if let Some(jobs) = self.inner.jobs.get() {
            // Its job, waiting or running (asked to stop, which it does
            // between items).
            // It stopped all the same if they can't be: its job finds so.
            let cancelled = async {
                let (waiting, _) = jobs.of_kind(MOVE, None, 50).await?;
                let listed = jobs.list(200).await?;
                for job in waiting.iter().chain(&listed).filter(|j| j.kind == MOVE && j.subject == id.to_string()) {
                    if let Err(err) = jobs.cancel(job.id).await {
                        tracing::warn!(run = %id, "a stopped move's job can't be cancelled: {err}");
                    }
                }
                Ok::<_, db::DbError>(())
            };
            if let Err(err) = cancelled.await {
                tracing::warn!(run = %id, "a stopped move's jobs can't be read: {err}");
            }
        }
        tracing::info!(run = %id, "moving in from Plex was stopped");
        let step = self.inner.store.run(id).await.ok().flatten().map(|r| r.step);
        self.changed(MoveStateName::Stopped, step.as_deref());
        Ok(())
    }

    /// Home's line about the move for `profile`: an administrator's, while
    /// it runs; a profile's whose history is coming, one quiet line.
    pub async fn home_line(&self, profile: Uuid, admin: bool) -> Result<Option<HomeLine>, MoveError> {
        // A failed move whose stop still can't be saved shows as running.
        let _ = self.settle().await;
        // The run and the sign-in as one, as in [`Self::state`]. Nobody else
        // hears of the sign-in, or waits for a move that's ending.
        let _ending = if admin { Some(self.inner.ending.read().await) } else { None };
        let Some(run) = self.inner.store.latest().await? else { return Ok(None) };
        if run.state != store::RUNNING {
            return Ok(None);
        }
        if admin {
            let done = STEPS.iter().position(|s| *s == run.step).unwrap_or(0) as u32;
            return Ok(Some(HomeLine {
                step: Some(run.step.clone()),
                waiting: self.waits_for(&run).map(str::to_owned),
                wrong_account: self.job_session().lacks(&run.server_id),
                steps_done: Some(done),
                steps: Some(STEPS.len() as u32),
                history_coming: false,
            }));
        }
        if !run.choices.bring.watch_history {
            return Ok(None);
        }
        let Some(person) = run.progress.people.iter().find(|p| p.profile == Some(profile)) else {
            return Ok(None);
        };
        let coming = match person.state {
            PersonState::LeftOut | PersonState::Incomplete => false,
            PersonState::Next | PersonState::Reading => true,
            PersonState::Read => self.inner.store.coming_for(run.id, &person.plex_user).await?,
        };
        Ok(coming.then_some(HomeLine {
            step: None,
            waiting: None,
            wrong_account: false,
            steps_done: None,
            steps: None,
            history_coming: true,
        }))
    }
}

/// Where `stopped`, a stopped run, goes on from when it's picked up, its
/// progress and its choices, with `pins` (each a person and their PIN's
/// hash) typed again.
fn to_pick_up(stopped: store::Run, pins: Vec<(String, String)>) -> (String, Progress, store::Choices) {
    let store::Run { mut step, mut progress, mut choices, .. } = stopped;
    let at = |s: &str| STEPS.iter().position(|n| *n == s);
    // Its backup still stands for it; one stopped before it had one makes
    // it now.
    progress.backing_up = None;
    progress.waiting = None;
    progress.matching_since = None;
    // Pictures Plex didn't give are looked for again.
    progress.pictures_again = progress.people.iter().any(|p| p.not_kept.iter().any(|n| n == "picture_unread"));
    for (plex_user, hash) in pins {
        if let Some(choice) = choices.people.iter_mut().find(|p| p.plex_user == plex_user) {
            choice.pin_hash = Some(hash);
        }
        // Their playlists are read again too, now they can be.
        let theirs = format!("playlists:{plex_user}");
        if let Some(person) = progress.people.iter_mut().find(|p| p.plex_user == plex_user)
            && person.not_kept.iter().any(|n| n == "playlists_unread")
        {
            person.not_kept.retain(|n| n != "playlists_unread");
            progress.care.done.retain(|d| *d != theirs);
            progress.care.playlists.retain(|p| p.plex_user != plex_user);
            if at(&step) > at("playlists") {
                step = "playlists".to_owned();
            }
        }
        // Theirs is read again, now Plex lets it be.
        if let Some(person) = progress.people.iter_mut().find(|p| p.plex_user == plex_user)
            && person.state == PersonState::Incomplete
            && person.why.as_deref() == Some("needs_pin")
        {
            person.state = PersonState::Next;
            person.why = None;
            if at(&step) > at("reading") {
                step = "reading".to_owned();
            }
        }
    }
    (step, progress, choices)
}

/// A Plex library's choice, from what was found and what `asked` says,
/// checked against this server's libraries `here`; none when it isn't
/// brought.
fn library_choice(
    library: &PlanLibrary,
    asked: Option<&LibraryRequest>,
    here: &[find::Here],
) -> Result<Option<LibraryChoice>, MoveError> {
    let bring = asked
        .map_or(library.status != LibraryStatus::StaysBehind && library.status != LibraryStatus::WhereIsIt, |r| {
            r.bring
        });
    if !bring {
        return Ok(None);
    }
    if library.status == LibraryStatus::StaysBehind {
        return Err(invalid("libraries", "movingIn.staysBehind", library.section.clone()));
    }
    let folders: Vec<(String, String)> =
        library.folders.iter().filter_map(|f| Some((f.plex_path.clone(), f.path.clone()?))).collect();
    if folders.len() < library.folders.len() {
        return Err(invalid("libraries", "movingIn.whereIsIt", library.section.clone()));
    }
    let into = match asked {
        Some(r) if r.into.is_some() => r.into,
        Some(r) if r.new => None,
        _ => library.into,
    };
    if let Some(into) = into {
        let target = here.iter().find(|h| h.id == into);
        if target.is_none_or(|t| t.kind != library.kind) {
            return Err(invalid("libraries", "movingIn.notThatLibrary", library.section.clone()));
        }
    }
    let name = asked.and_then(|r| r.name.clone()).map(|n| plex::trimmed(&n)).unwrap_or(library.title.clone());
    if into.is_none() && name.is_empty() {
        return Err(invalid("libraries", "catalog.invalid.nameEmpty", library.section.clone()));
    }
    Ok(Some(LibraryChoice {
        section: library.section.clone(),
        title: library.title.clone(),
        kind: library.kind.clone(),
        into,
        name,
        folders,
    }))
}

/// A run's state as the API names it, `waiting` for something.
fn state_name(run: &store::Run, waiting: Option<&str>) -> MoveStateName {
    match run.state.as_str() {
        store::RUNNING => match waiting {
            Some(SIGN_IN) => MoveStateName::NeedsSignIn,
            Some("plex") => MoveStateName::WaitingForPlex,
            _ => MoveStateName::Running,
        },
        store::STOPPED => MoveStateName::Stopped,
        _ => MoveStateName::Finished,
    }
}

/// The token a server is read with: its own access token for the account,
/// where plex.tv gives one, else the account's.
fn server_token(resource: &Resource, token: &Secret) -> Secret {
    resource.access_token.clone().filter(|t| !t.is_empty()).map(Secret::new).unwrap_or_else(|| token.clone())
}

/// A server's address: http or https, with a host.
fn parse_address(address: &str) -> Result<Url, MoveError> {
    let with_scheme = if address.contains("://") { address.to_owned() } else { format!("http://{address}") };
    let url = Url::parse(&with_scheme).map_err(|_| invalid("address", "movingIn.badAddress", None))?;
    if !matches!(url.scheme(), "http" | "https") || url.host().is_none() || url.cannot_be_a_base() {
        return Err(invalid("address", "movingIn.badAddress", None));
    }
    let mut url = url;
    url.set_query(None);
    url.set_fragment(None);
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    Ok(url)
}

/// Sets where this server sees Plex's `plex_path`, wherever it's a folder.
fn set_folder(plan: &mut Plan, plex_path: &str, path: &str, checked: u32, sampled: u32, how: FolderHow) {
    for folder in plan.libraries.iter_mut().flat_map(|l| l.folders.iter_mut()).filter(|f| f.plex_path == plex_path) {
        folder.path = Some(path.to_owned());
        folder.checked = checked;
        folder.sampled = sampled;
        folder.how = how;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_servers_address_is_read_as_a_base() {
        assert_eq!(parse_address("192.168.1.5:32400").unwrap().as_str(), "http://192.168.1.5:32400/");
        assert_eq!(parse_address("https://plex.example:32400/?x=1").unwrap().as_str(), "https://plex.example:32400/");
        assert!(parse_address("ftp://x").is_err());
        assert!(parse_address("").is_err());
    }
}
