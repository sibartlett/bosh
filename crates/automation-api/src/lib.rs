//! The `Fulfiller` role's traits
//! ([integrations.md](../../../specs/integrations.md#roles),
//! [automation.md](../../../specs/automation.md#phase-7-requests-through-radarr-and-sonarr)):
//! a service that gets a wanted title by its own means (Radarr for movies,
//! Sonarr for shows), and says how it's going until a file arrives. How
//! each talks to its service is its own; which want asks for what, what's
//! monitored for whom, and what's taken out again are the `automation`
//! part's.
//!
//! A connection with the role hands out a [`Fulfiller`] ([`fulfiller_of`]).
//! Titles are the fulfiller's own, by its own id ([`TitleId`]), and found by
//! the ids the catalog keeps ([`TitleIds`]). A show's episodes are named by
//! season and number, as the catalog names them.
//!
//! Everything a fulfiller reports is untrusted: it bounds what it reads,
//! and nothing it says is shown as it is. Why a download failed is a
//! [`Failure`], never the service's own words.

#[cfg(feature = "conformance")]
pub mod conformance;

use std::sync::Arc;

use integrations::{BoxFuture, Connection, RoleHandle};

/// The most titles a fulfiller's list keeps: a large Radarr has some
/// thousands.
pub const TITLES_AT_MOST: usize = 50_000;
/// The most episodes a show lists (a daily show's run has some thousands).
pub const EPISODES_AT_MOST: usize = 20_000;
/// The most downloads read from a queue.
pub const QUEUE_AT_MOST: usize = 2_000;
/// The most events read from a history at once.
pub const HISTORY_AT_MOST: usize = 5_000;
/// The most characters a title's name or a folder's path keeps.
pub const TEXT_AT_MOST: usize = 1_000;

/// A connection's reason while its service answers that it's busy or failing
/// ([`FulfillerError::Failing`]).
pub const FAILING: &str = "fulfiller.failing";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FulfillerError {
    /// The service refused the connection's key.
    #[error("the service refused the key")]
    Refused,
    /// The service couldn't be reached, or doesn't have what's asked for
    /// ready yet: worth trying later.
    #[error("the service can't be reached: {0}")]
    Unavailable(String),
    /// The service was reached, and answered that it's busy or failing:
    /// worth trying later.
    #[error("the service is busy or failing: {0}")]
    Failing(String),
    /// The service answered with something that isn't what it should be:
    /// asking again won't help.
    #[error("the service's answer can't be read: {0}")]
    Malformed(String),
    /// The service doesn't know the title asked for: no such id in its
    /// own list, or in what it can look up.
    #[error("the service has no such title")]
    NotFound,
    /// The title is already the service's: [`Fulfiller::add`] adds only
    /// what isn't.
    #[error("the service has the title already, as {0}")]
    Exists(TitleId),
    /// The service refused this request (a root folder or quality profile
    /// it no longer has, a title it won't take). What it said is for logs
    /// only, never shown as it is.
    #[error("the service refused the request: {0}")]
    Rejected(String),
}

impl FulfillerError {
    /// Whether it may pass by itself: worth trying the same again later.
    pub fn may_pass(&self) -> bool {
        matches!(self, Self::Unavailable(_) | Self::Failing(_))
    }
}

pub type Result<T, E = FulfillerError> = std::result::Result<T, E>;

/// What a fulfiller gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Radarr's.
    Movies,
    /// Sonarr's.
    Shows,
}

/// A title, by the fulfiller's own id for it.
pub type TitleId = i64;

/// Something the fulfiller was told to do, by its own id for it.
pub type CommandId = i64;

/// An episode, by the fulfiller's own id for it.
pub type EpisodeId = i64;

/// The ids a title is known by outside the fulfiller: those the catalog
/// keeps. A movie is found by its TMDB id; a show by its TVDB id, or its
/// TMDB id where the service can look those up.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct TitleIds {
    pub tmdb: Option<u64>,
    pub tvdb: Option<u64>,
    /// `tt0113277`.
    pub imdb: Option<String>,
}

/// A season of a show, as the fulfiller has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeasonState {
    /// `0` for specials.
    pub number: u32,
    pub monitored: bool,
    /// Its episodes that have aired, or are due, as the fulfiller counts
    /// them, and how many of those have a file.
    pub episodes: u32,
    pub files: u32,
}

/// A title as the fulfiller has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Title {
    pub id: TitleId,
    pub kind: Kind,
    pub ids: TitleIds,
    pub name: String,
    pub year: Option<i32>,
    /// It looks for it: a movie, or a show for its monitored episodes.
    pub monitored: bool,
    /// A movie has its file; a show has a file for every episode it counts
    /// ([`SeasonState::episodes`]) in the seasons it monitors, and counts
    /// at least one.
    pub has_file: bool,
    /// A show's seasons; none for a movie.
    pub seasons: Vec<SeasonState>,
    /// The folder its files go to, as the service sees it.
    pub path: Option<String>,
    /// When it was added, in milliseconds since 1970.
    pub added: Option<i64>,
}

/// An episode of a show, as the fulfiller has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeState {
    pub id: EpisodeId,
    pub season: u32,
    pub number: u32,
    pub monitored: bool,
    pub has_file: bool,
    /// When it airs or aired, in milliseconds since 1970; `None` while
    /// it has no date.
    pub airs: Option<i64>,
}

/// What of a title is asked for. A movie is always [`Part::Whole`]: any
/// other part of one is the movie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// The movie, or every season of a show but its specials, with the
    /// show itself.
    Whole,
    /// These seasons of a show.
    Seasons(Vec<u32>),
    /// These episodes of a show, by season and number.
    Episodes(Vec<(u32, u32)>),
    /// A show's episodes still to air, and its new seasons.
    Coming,
}

/// A title to add.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Add {
    pub ids: TitleIds,
    /// What the fulfiller monitors of it once it's added.
    pub part: Part,
    /// Look for what it monitors at once.
    pub search: bool,
    /// The root folder it goes in, as the service sees it: a library's
    /// own import target's; `None` for the connection's.
    pub root_folder: Option<String>,
}

/// A folder the fulfiller puts titles in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootFolder {
    /// As the service sees it.
    pub path: String,
    /// The service can reach it.
    pub accessible: bool,
    pub free_bytes: Option<u64>,
}

/// A quality profile the fulfiller can get titles in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualityProfile {
    pub id: i64,
    pub name: String,
}

/// Why a download failed, as a key the client words: never the service's
/// own words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Failure {
    /// The download client lost it or gave up.
    DownloadFailed,
    /// It downloaded, but the service won't import it by itself (a sample,
    /// the wrong title, no video in it): someone must look in the service.
    ImportBlocked,
    /// The service ignored it, as someone asked it to.
    Ignored,
}

impl Failure {
    /// The key the client words.
    pub fn key(self) -> &'static str {
        match self {
            Self::DownloadFailed => "download_failed",
            Self::ImportBlocked => "import_blocked",
            Self::Ignored => "ignored",
        }
    }
}

/// Where a download in the queue is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum QueueState {
    /// Waiting for the download client: delayed, queued or paused.
    Waiting,
    /// Downloading, `done` of it (0 to 1) so far.
    Downloading {
        done: f64,
    },
    /// Downloaded, and being imported.
    Importing,
    Failed(Failure),
}

/// A download in the fulfiller's queue.
#[derive(Debug, Clone, PartialEq)]
pub struct Queued {
    pub title: TitleId,
    /// A show's episode, by season and number; `None` for a movie, or a
    /// download the service hasn't matched to one.
    pub episode: Option<(u32, u32)>,
    pub state: QueueState,
    /// Its size and what's left of it, in bytes.
    pub size: Option<u64>,
    pub left: Option<u64>,
    /// When the download client expects it done, in milliseconds since
    /// 1970.
    pub done_at: Option<i64>,
    /// The download client's id for it, which its history events share.
    pub download: Option<String>,
}

/// What happened to a title, by the fulfiller's history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventKind {
    /// A release was found and sent to the download client.
    Grabbed,
    /// A file was imported.
    Imported,
    /// A download failed.
    Failed,
    /// A download was ignored.
    Ignored,
    /// A file was deleted.
    FileDeleted,
}

/// An event in the fulfiller's history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub title: TitleId,
    pub episode: Option<(u32, u32)>,
    pub kind: EventKind,
    /// When, in milliseconds since 1970.
    pub at: i64,
    pub download: Option<String>,
}

/// A search the fulfiller has queued or is running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Searching {
    /// Everything it monitors that's missing.
    All,
    /// A movie, or every monitored episode of a show.
    Title(TitleId),
    /// A season of a show.
    Season(TitleId, u32),
    /// These episodes.
    Episodes(Vec<EpisodeId>),
}

/// A connection's `Fulfiller` role. A connection is set up with the root
/// folder and quality profile titles it adds go in, chosen from
/// [`Fulfiller::root_folders`] and [`Fulfiller::quality_profiles`].
pub trait Fulfiller: Send + Sync {
    /// What it gets.
    fn kind(&self) -> Kind;

    /// The folders it can put titles in.
    fn root_folders(&self) -> BoxFuture<'_, Result<Vec<RootFolder>>>;

    /// The quality profiles it can get titles in.
    fn quality_profiles(&self) -> BoxFuture<'_, Result<Vec<QualityProfile>>>;

    /// The title `ids` name, if it's the fulfiller's already.
    fn title<'a>(&'a self, ids: &'a TitleIds) -> BoxFuture<'a, Result<Option<Title>>>;

    /// Every title it has, monitored or not, at most [`TITLES_AT_MOST`].
    fn titles(&self) -> BoxFuture<'_, Result<Vec<Title>>>;

    /// A show's episodes, at most [`EPISODES_AT_MOST`]; none for a movie.
    /// [`FulfillerError::NotFound`] when it has no such title.
    fn episodes(&self, title: TitleId) -> BoxFuture<'_, Result<Vec<EpisodeState>>>;

    /// Adds a title it hasn't, into [`Add::root_folder`] (else the
    /// connection's) and the connection's quality profile, monitoring [`Add::part`] of it. A title it has
    /// already is [`FulfillerError::Exists`]; one it can't look up,
    /// [`FulfillerError::NotFound`]. A show wanted for some
    /// [`Part::Episodes`] is added with none monitored, and none looked
    /// for: a new show's episodes are listed only once the service has
    /// read them, so they're monitored with [`Fulfiller::monitor`] and
    /// looked for with [`Fulfiller::search`] once [`Fulfiller::episodes`]
    /// lists them.
    fn add<'a>(&'a self, add: &'a Add) -> BoxFuture<'a, Result<Title>>;

    /// Monitors `part` of a title, or stops monitoring it. Stopping
    /// [`Part::Whole`] of a show stops monitoring the show itself, so it
    /// looks for nothing more; starting it monitors the show and its
    /// seasons but specials. Starting any other part of a show monitors
    /// the show too. Starting episodes the service doesn't list (yet) is
    /// [`FulfillerError::Unavailable`], to try again.
    fn monitor<'a>(&'a self, title: TitleId, part: &'a Part, monitored: bool) -> BoxFuture<'a, Result<()>>;

    /// Looks for `part` of a title now. Nothing still to air is looked
    /// for.
    fn search<'a>(&'a self, title: TitleId, part: &'a Part) -> BoxFuture<'a, Result<()>>;

    /// Has the service look at a title's files again, which takes it a
    /// while: it says it has one deleted outside it until then, and looks
    /// for nothing it has. It may stop monitoring what it finds gone.
    fn rescan(&self, title: TitleId) -> BoxFuture<'_, Result<CommandId>>;

    /// Whether a command is still queued or running: not once it's done,
    /// has failed, or is one the service doesn't know (any more).
    fn running(&self, command: CommandId) -> BoxFuture<'_, Result<bool>>;

    /// Takes a title out of the fulfiller. Its files stay where they are:
    /// they're never deleted from here.
    fn remove(&self, title: TitleId) -> BoxFuture<'_, Result<()>>;

    /// Its downloads, at most [`QUEUE_AT_MOST`].
    fn queue(&self) -> BoxFuture<'_, Result<Vec<Queued>>>;

    /// What happened since `since` (milliseconds since 1970), oldest
    /// first, at most [`HISTORY_AT_MOST`]: the newest, read a page at a
    /// time, so a long window never needs one answer the service can't
    /// give in time.
    fn history(&self, since: i64) -> BoxFuture<'_, Result<Vec<Event>>>;

    /// The searches it has queued or is running.
    fn searching(&self) -> BoxFuture<'_, Result<Vec<Searching>>>;
}

/// The [`Fulfiller`] a connection hands out, if it takes the role.
pub fn fulfiller_of(connection: &dyn Connection) -> Option<Arc<dyn Fulfiller>> {
    let handle = connection.role(integrations::Role::Fulfiller)?;
    handle.downcast_ref::<FulfillerHandle>().map(|handle| handle.0.clone())
}

/// What a connection's [`Connection::role`] returns for the role.
pub fn fulfiller_handle(fulfiller: Arc<dyn Fulfiller>) -> RoleHandle {
    Arc::new(FulfillerHandle(fulfiller))
}

struct FulfillerHandle(Arc<dyn Fulfiller>);
