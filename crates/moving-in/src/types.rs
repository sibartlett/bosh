//! What the move shows and takes, as the API gives and takes it
//! (moving-in.md#the-api): the servers, what was found (the plan), the
//! choices, and the move's progress.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// One of the Plex account's servers.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = PlexServer)]
pub struct ServerInfo {
    /// Plex's machine identifier.
    pub id: String,
    pub name: String,
    /// Whether the account owns it: only an owned server can be moved in
    /// (moving-in.md#the-steps).
    pub owned: bool,
    /// Whether it answered at one of the addresses plex.tv gives, as the
    /// list was made; when not, it's chosen by its address.
    pub reachable: bool,
    /// The Plex Media Server's version, where plex.tv says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// Signing in with Plex's PIN flow: the code, and the page to allow the
/// server on.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SignInStarted {
    pub code: String,
    pub url: String,
}

/// Whether the server is signed in to Plex now.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SignInState {
    pub signed_in: bool,
    /// A new sign-in with Plex's window waits to be allowed: a sign-in
    /// before still holds meanwhile, so `signed_in` alone isn't the new one.
    #[serde(default)]
    pub waiting: bool,
    /// The account doesn't own the server the move under way is from: the
    /// move doesn't go on with it, and keeps the owner's sign-in if it has
    /// one.
    #[serde(default)]
    pub wrong_account: bool,
    /// The Plex account's name, once signed in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The server chosen, once one is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<ServerInfo>,
}

/// What a Plex library becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LibraryStatus {
    /// Its files are in one of this server's libraries.
    AlreadyHere,
    /// Some are, or they're split across libraries: it goes into the one
    /// with most.
    CheckThis,
    /// A library made from Plex's folders, with Plex's name.
    New,
    /// A folder this server couldn't find: where it is is asked.
    WhereIsIt,
    /// Photos: this server has none.
    StaysBehind,
}

/// How a folder was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FolderHow {
    /// At the same path, or in one of this server's libraries.
    Known,
    /// Looked for by the end of its path.
    LookedFor,
    /// The administrator said where.
    Answered,
    /// Worked out from where another was said to be.
    Derived,
    /// Not found yet.
    NotFound,
}

/// One of a Plex library's folders, and where this server sees it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PlanFolder {
    pub plex_path: String,
    /// Where this server sees it; null until found.
    pub path: Option<String>,
    /// Of Plex's files checked there, how many were there by name and size.
    pub checked: u32,
    pub sampled: u32,
    pub how: FolderHow,
}

/// One of the libraries a Plex library's files are split across.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SplitInto {
    pub library: Uuid,
    pub name: String,
    /// Of Plex's files checked, how many are in it.
    pub files: u32,
}

/// A Plex library, what it holds and where it goes.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PlanLibrary {
    /// Plex's key for it.
    pub section: String,
    pub title: String,
    /// `movies`, `shows`, `music` or `photos`.
    pub kind: String,
    /// How many titles it holds (movies, shows, artists).
    pub items: u32,
    pub status: LibraryStatus,
    /// The library it goes into, when it's already here (or the one with
    /// most, to check).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub into: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub into_name: Option<String>,
    pub folders: Vec<PlanFolder>,
    /// For `check_this`: the libraries its files are in.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub split: Vec<SplitInto>,
    /// A title of Plex's in it, for the administrator to look for when a
    /// folder is asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub example: Option<String>,
}

/// What a Plex person is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PersonKind {
    /// The signed-in account: the administrator moving in.
    You,
    /// A managed user (kids' among them), with no Plex account of their own.
    Managed,
    /// A Home member with a Plex account of their own.
    Member,
}

/// What a Plex person becomes here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Becomes {
    /// A profile of the administrator's account.
    Profile,
    /// Joined to a profile already here (it keeps its own limits).
    Join,
    /// An account of their own (a member with a Plex account).
    Account,
    /// Left out: nothing of theirs comes over.
    LeaveOut,
}

/// The limits a profile gets from Plex's restrictions
/// (moving-in.md#people-and-limits).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct PlanLimits {
    /// An age limit: the lower of Plex's preset's (5 for Little kid, 11
    /// for Older kid, 14 for Teen) and its rating filters' (the oldest
    /// rating allowed, or under the youngest denied).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age: Option<u8>,
    /// With the age, whether unrated works show: where Plex's rating
    /// filters let them through.
    pub unrated: bool,
    /// The Plex libraries shared with them (Plex's keys); null for every
    /// library.
    pub sections: Option<Vec<String>>,
    /// Labels never shown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
    /// Labels shown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shown: Vec<String>,
    /// How the labels shown show: `as_well` as what the age allows (Plex
    /// showed a label or a rating), or `instead` of the rest (only titles
    /// with them), the default.
    #[schema(required = true)]
    pub show: limits::ShowMode,
    /// What of Plex's restrictions can't be kept, as codes:
    /// `content_rating_filter` (a rating filter no age keeps exactly),
    /// `rating_gap` (ratings skipped, so the age stops below the gap),
    /// `rating_unknown` (a denied rating not known here: titles for all
    /// ages only), `unrated_hidden` (Plex showed titles rated "NR", or
    /// with no rating, that stay hidden), `other_filter`, `filters_by_type`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_kept: Vec<String>,
}

impl Default for PlanLimits {
    fn default() -> Self {
        Self {
            age: None,
            unrated: false,
            sections: None,
            hidden: Vec::new(),
            shown: Vec::new(),
            show: limits::ShowMode::Instead,
            not_kept: Vec::new(),
        }
    }
}

/// What a person has on Plex, in counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct Counts {
    pub watched: u32,
    pub in_progress: u32,
    pub ratings: u32,
}

/// A Plex Home user, and what they'll get.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PlanPerson {
    /// Plex's id for them.
    pub plex_user: String,
    pub name: String,
    pub kind: PersonKind,
    /// Plex's preset for a managed user: `little_kid`, `older_kid`, `teen`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restriction: Option<String>,
    /// Switching to them on Plex asks for their PIN: typed, it becomes
    /// their profile's. For the owner, whether their own Plex profile has
    /// a PIN, so one is offered for their profile here.
    pub protected: bool,
    /// Whether they may become an account of their own.
    pub can_be_account: bool,
    /// What they become unless chosen otherwise.
    pub becomes: Becomes,
    /// A profile of the administrator's account named as they are, offered
    /// to join; or the profile an earlier move made for them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
    /// Made by an earlier move: found again, keeping its limits.
    pub found_again: bool,
    pub limits: PlanLimits,
    /// What they watched on Plex; null when it can't be read now (their
    /// PIN is needed).
    pub counts: Option<Counts>,
}

/// What was found on Plex, in all.
#[derive(Debug, Clone, Copy, Default, Serialize, ToSchema)]
pub struct Found {
    pub watched: u32,
    pub in_progress: u32,
    pub ratings: u32,
}

/// Where looking through Plex has got to, while it does.
#[derive(Debug, Clone, Copy, Default, Serialize, ToSchema)]
pub struct Checks {
    pub libraries: bool,
    pub folders: bool,
    pub people: bool,
    pub watched: bool,
}

/// What was found on Plex: the dry run, with nothing written.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Plan {
    pub server: ServerInfo,
    pub libraries: Vec<PlanLibrary>,
    pub people: Vec<PlanPerson>,
    /// Friends the server shares with, outside its Home: they don't come
    /// over (moving-in.md#what-stays-behind).
    pub friends: u32,
    pub found: Found,
}

/// The plan, or where looking has got to.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PlanAnswer {
    /// Whether looking through Plex is done.
    pub ready: bool,
    pub checks: Checks,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<Plan>,
}

/// Checking where this server sees one of Plex's folders.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct FolderCheck {
    pub found: bool,
    pub checked: u32,
    pub sampled: u32,
    /// A title of Plex's to look for there, when it isn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub example: Option<String>,
    /// The other folders this answer found, worked out from it.
    pub also: Vec<PlanFolder>,
}

/// What to bring (moving-in.md#the-steps, step 5): each on at first.
/// Labels and markers come whatever's chosen; collections and playlists,
/// edits and artwork, and recording rules as chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct Bring {
    pub watch_history: bool,
    pub collections_and_playlists: bool,
    pub matches_and_edits: bool,
    pub recording_rules: bool,
}

impl Default for Bring {
    fn default() -> Self {
        Self { watch_history: true, collections_and_playlists: true, matches_and_edits: true, recording_rules: true }
    }
}

/// A Plex library's choice.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LibraryRequest {
    pub section: String,
    pub bring: bool,
    /// The library it goes into; left out, where the plan says.
    #[serde(default)]
    pub into: Option<Uuid>,
    /// A new library made from Plex's folders, even where the plan puts
    /// it into one here.
    #[serde(default)]
    pub new: bool,
    /// A new library's name; Plex's if not sent.
    #[serde(default)]
    pub name: Option<String>,
}

/// A Plex person's choice.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PersonRequest {
    pub plex_user: String,
    pub becomes: Becomes,
    /// The profile to join, for `join`.
    #[serde(default)]
    pub profile: Option<Uuid>,
    /// Their Plex PIN, for a protected user: checked by Plex, it becomes
    /// their profile's where it has none of its own. With `again`, only
    /// the PIN is read: typed again for a catch-up or a stopped move, as
    /// a restart forgets them, with the other choices as they were.
    #[serde(default)]
    pub pin: Option<String>,
}

/// The choices that start a move; or, with `again`, Move in again: a
/// catch-up with the last move's choices, or picking up a stopped move,
/// with any PINs typed again in `people`. A catch-up also takes Plex
/// libraries the last move didn't bring, in `libraries`, merged with the
/// earlier choices (it needs the server chosen again and looked through);
/// picking up reads only the PINs.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct StartRequest {
    pub again: bool,
    /// Libraries not named go as the plan says.
    pub libraries: Vec<LibraryRequest>,
    /// People not named become what the plan says.
    pub people: Vec<PersonRequest>,
    pub bring: Option<Bring>,
    /// A PIN for the administrator's own profile, so the Home's users
    /// can't switch to it; optional.
    pub pin: Option<String>,
}

/// A step's progress.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct StepProgress {
    /// `backup`, `libraries`, `people`, `reading`, `finding`, `plays`,
    /// `collections`, `playlists`, `edits`, `artwork`, `markers`,
    /// `recordings`, `report`; more may come.
    pub step: String,
    /// When it started and ended (milliseconds since 1970).
    pub started: Option<i64>,
    pub ended: Option<i64>,
    /// What it brought, in counts, by name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub brought: BTreeMap<String, u64>,
}

/// A library's part in the move.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct LibraryProgress {
    pub section: String,
    pub title: String,
    pub library: Option<Uuid>,
    /// Made by the move.
    pub made: bool,
    /// Why it couldn't be made or used, as a code: `folder_missing`,
    /// `library_gone`, `cant_make`, `plex_unreadable`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Plex's collections brought into it (made, or found again).
    #[serde(default)]
    pub collections: u64,
    /// Works given Plex's edits, and Plex's labels.
    #[serde(default)]
    pub edited: u64,
    /// Pictures chosen or uploaded on Plex brought to its works.
    #[serde(default)]
    pub pictures: u64,
    /// Copies given Plex's intro and credits markers.
    #[serde(default)]
    pub markers: u64,
}

/// Where a person's part is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PersonState {
    /// Still to come.
    #[default]
    Next,
    /// Their history is being read.
    Reading,
    /// Read, and brought as their titles are found.
    Read,
    /// Plex refused some of it: what came stays, and the report says why.
    Incomplete,
    /// Left out by choice.
    LeftOut,
}

/// A person's part in the move.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct PersonProgress {
    pub plex_user: String,
    pub name: String,
    pub becomes: Option<Becomes>,
    pub profile: Option<Uuid>,
    pub account: Option<Uuid>,
    pub state: PersonState,
    /// Why it's incomplete, or why they couldn't be made, as a code:
    /// `needs_pin` (Plex asks for their PIN, which a restart or a
    /// catch-up forgets: type it and Move in again),
    /// `plex_refused`, `too_many_profiles`, `cant_make`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The Plex libraries whose history of theirs is read.
    #[serde(default)]
    pub sections_read: Vec<String>,
    pub watched: u64,
    pub resume_points: u64,
    pub ratings: u64,
    /// What of their Plex restrictions couldn't be kept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_kept: Vec<String>,
    /// An account made for them, whose password an administrator sets.
    #[serde(default)]
    pub password_needed: bool,
    /// What became of their Plex PIN, for a protected Home user or one
    /// whose PIN was typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<PinOutcome>,
    /// Their Plex playlists brought (made, or found again).
    #[serde(default)]
    pub playlists: u64,
    /// Their plays brought into History (brought by an earlier move too).
    #[serde(default)]
    pub plays: u64,
    /// Their plays of titles not found here, which stay behind.
    #[serde(default)]
    pub plays_not_found: u64,
}

/// What became of a Home user's Plex PIN (moving-in.md#people-and-limits).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PinOutcome {
    /// Their profile took the PIN typed, which Plex checked.
    Kept,
    /// Their profile had a PIN of its own already, which stays.
    HadOne,
    /// None was typed: their profile has no PIN. Type it and Move in
    /// again to keep it, and to bring their history where Plex asks for it.
    NotTyped,
    /// An account of their own, or an administrator's profile: it signs in
    /// with a password, and takes no Plex PIN.
    NotThisProfile,
}

/// Titles found so far.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct TitleCounts {
    pub read: u64,
    pub found: u64,
    pub not_found: u64,
}

/// A run's progress.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct Progress {
    pub steps: Vec<StepProgress>,
    pub libraries: Vec<LibraryProgress>,
    pub people: Vec<PersonProgress>,
    pub titles: TitleCounts,
    /// The Plex libraries whose titles are read.
    #[serde(default)]
    pub sections_read: Vec<String>,
    /// The Plex users whose plays are brought.
    #[serde(default)]
    pub plays_read: Vec<String>,
    /// What it waits for: `sign_in` (the server restarted, and Plex's
    /// sign-in with it), `plex` (Plex can't be reached, asked every
    /// minute), `files` (new libraries' files being read, to find titles
    /// by).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<String>,
    /// When finding titles began, to stop waiting for files after a while.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finding_since: Option<i64>,
    /// When the move began to wait for TMDB to have Plex's matches, to stop
    /// waiting after a while.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(ignore)]
    pub matching_since: Option<i64>,
    /// How many titles were found when Plex's matches were last looked at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(ignore)]
    pub matches_looked: Option<u64>,
    /// Why the backup couldn't be made, as the backups' reason code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_error: Option<String>,
    /// When the backup started, set as it does, so the backup holds it: a
    /// run found at the backup with this set and no backup is one a
    /// restore of that backup brought back (Undo), which doesn't start
    /// again, or one the server stopped during.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backing_up: Option<i64>,
    /// What's being made, kept before it is, so a retry finds it made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub making: Option<Making>,
    /// Picked up: the profile pictures Plex didn't give are looked for
    /// again before the step it stopped at goes on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[schema(ignore)]
    pub pictures_again: bool,
    /// What the library's care brought: collections, playlists, edits,
    /// artwork, markers and recording rules.
    #[serde(default)]
    pub care: Care,
}

/// What the steps after finding brought, and what they couldn't
/// (moving-in.md#the-librarys-care).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct Care {
    /// What's done, by step and Plex library or person (`collections:1`,
    /// `playlists:3`), so a stop goes on from the next.
    pub done: Vec<String>,
    pub collections: Vec<CollectionBrought>,
    pub playlists: Vec<PlaylistBrought>,
    /// Plex's matches, with matches and edits.
    pub matches: MatchCounts,
    pub edits: EditCounts,
    pub artwork: ArtworkCounts,
    pub markers: MarkerCounts,
    /// Works whose date added moved earlier, to when Plex had them.
    pub dates_added: u64,
    pub recording_rules: Vec<RuleBrought>,
    /// Whole parts Plex wouldn't give, as codes: `recording_rules_unread`
    /// (Plex refused its DVR rules, or they couldn't be read), and for a
    /// library's lists `collections_unread`, `edits_unread`,
    /// `labels_unread`, `artwork_unread` and `markers_unread`
    /// (`edits_unread` and `artwork_unread` also when Plex wouldn't give
    /// some of the library's items whole).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

/// What became of the matches Plex had (moving-in.md#matches): its movies
/// and shows found here by their files, each counted once.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct MatchCounts {
    /// Matched here as on Plex, or to be once a provider's added.
    pub matched: u64,
    /// Of those, what this move changed the match of here.
    pub changed: u64,
    /// Matched otherwise by someone here, who's kept to.
    pub kept_here: u64,
    /// Those whose match here isn't Plex's, by why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_kept: Vec<MatchesNotKept>,
}

/// Matches of Plex's that weren't kept, for one reason.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MatchesNotKept {
    /// As a code: `unknown` (TMDB doesn't know it), `apart` (kept apart
    /// here from the title that has it), `together` (Plex has several titles
    /// that are one here) or `not_asked` (TMDB couldn't be asked).
    pub why: String,
    /// How many there are.
    pub count: u64,
    /// Their titles, by title, the first of them when there are many.
    pub titles: Vec<String>,
}

/// A part of a Plex filter that couldn't be kept, and why
/// (moving-in.md#smart-collections-and-playlists).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NotKept {
    /// The part, as Plex writes it (`show.unwatched`, `sort`, `limit`);
    /// for `order`, the field Plex sorts by (`userRating`).
    pub part: String,
    /// As a code: `no_such_field`, `no_such_comparison`, `groups_mixed`,
    /// `kind`, `unit`, `value`, `limit`, `tag_unknown`, `other_libraries`,
    /// `poster` (a collection's, which stays behind), `order` (a smart
    /// one's sort, which rules here don't have: it lists the same titles
    /// by title).
    pub why: String,
    /// The same, in plain words.
    pub words: String,
}

/// How a Plex collection or playlist came over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BroughtAs {
    /// An ordinary one, with its titles in Plex's order.
    Manual,
    /// A smart one, its filter translated.
    Smart,
    /// A smart one on Plex brought as an ordinary one holding what Plex
    /// lists in it now: `not_kept` says why.
    AsListed,
    /// One here already (made by an earlier move, or of the same title):
    /// it gets the titles it lacks; nothing is reordered or removed.
    FoundAgain,
    /// It couldn't be made: `problem` says why.
    NotMade,
    /// An earlier move made it, and it was removed here since: it stays
    /// removed.
    RemovedHere,
    /// One of TMDB's film series: every title it holds is a film of one box
    /// set here, so the box set stands for it and nothing of it is brought
    /// (plex.md#plex-collections-that-are-box-sets).
    BoxSet,
}

/// How a translated filter's titles compare with Plex's, by the works
/// found: a difference beyond titles not found here.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Differs {
    /// Titles the rule lists here that Plex didn't.
    pub only_here: u64,
    /// Titles found here that Plex listed and the rule doesn't.
    pub only_on_plex: u64,
}

/// A Plex collection, and what it became.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CollectionBrought {
    /// Plex's library, and the collection's rating key there.
    pub section: String,
    pub plex_key: String,
    pub title: String,
    pub collection: Option<Uuid>,
    pub how: BroughtAs,
    /// The box set that stands for it, when it came as one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub box_set: Option<Uuid>,
    /// Titles it holds that were found here, and those that weren't. Those
    /// found that it had no room for are in neither.
    pub works: u64,
    pub not_found: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_kept: Vec<NotKept>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub differs: Option<Differs>,
    /// Plex marks it as kept by a tool: that tool puts it back on its next
    /// run, once pointed at this server.
    #[serde(default)]
    pub by_a_tool: bool,
    /// An ordinary one an earlier move made as Plex listed it, unchanged
    /// here since, made smart in place now that its filter translates.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub made_smart: bool,
    /// The rows it's on, as it was promoted on Plex: `home`, `library`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<String>,
    /// Why it couldn't be made, as the catalog's reason, or
    /// `plex_unreadable` when Plex wouldn't give what it holds. On one that
    /// was, `catalog.collections.tooManyWorks` when it had no room for all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// A person's Plex playlist, and what it became.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PlaylistBrought {
    pub plex_user: String,
    pub plex_key: String,
    pub title: String,
    pub playlist: Option<Uuid>,
    pub how: BroughtAs,
    /// As a collection's.
    pub works: u64,
    pub not_found: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_kept: Vec<NotKept>,
    /// As a collection's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub made_smart: bool,
    /// As a collection's: `catalog.playlists.tooManyEntries` when it had no
    /// room for all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// Plex's edits and labels, in counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct EditCounts {
    /// Works given one of Plex's locked fields, and the fields given.
    pub works: u64,
    pub fields: u64,
    /// Works given labels from Plex.
    pub labeled: u64,
    /// Fields edited here since an earlier move, which stay.
    pub kept_here: u64,
    /// Locked fields that can't be kept, by field: `studio`, `year` (a
    /// year alone, without a date).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub not_kept: BTreeMap<String, u64>,
}

/// Pictures chosen or uploaded on Plex, in counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct ArtworkCounts {
    pub pictures: u64,
    /// Posters a tool drew its overlays on, left behind so it draws them
    /// again here.
    pub overlays_left: u64,
    /// Pictures chosen here since, which stay.
    pub kept_here: u64,
    /// Pictures Plex didn't give, or that weren't pictures.
    pub unreadable: u64,
}

/// Plex's intro and credits markers, in counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct MarkerCounts {
    /// Copies given Plex's markers.
    pub copies: u64,
    /// Copies with markers of their own (from chapters or set here), kept.
    pub had_own: u64,
    /// Copies of several files, whose markers aren't split between them.
    pub parts: u64,
}

/// A Plex DVR recording rule, and what it became
/// (moving-in.md#recording-rules).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RuleBrought {
    pub plex_key: String,
    pub title: String,
    pub rule: Option<Uuid>,
    /// Made, or found again from an earlier move.
    pub made: bool,
    /// Why it wasn't made, as a code: `live_tv_not_set_up`,
    /// `channel_not_found`, `program_not_found`, `library_not_brought`,
    /// `removed_here` (made by an earlier move, and removed here since),
    /// `not_kept` (the rule was refused; `problem` says why).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The channel Plex's rule names, as Plex names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// What of Plex's rule isn't kept: `prefer_hd`, `replace_lower`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_kept: Vec<String>,
}

/// A library, profile or account the move is making: which (`library:`
/// and a Plex library's key, or `person:` and a Plex person's id), and the
/// ids chosen for it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct Making {
    pub key: String,
    pub account: Option<Uuid>,
    pub profile: Option<Uuid>,
}

/// The move as it is: running, waiting, stopped or done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MoveStateName {
    /// No move yet.
    None,
    Running,
    /// Waiting for Plex to answer, asked every minute.
    WaitingForPlex,
    /// The server restarted, and the move waits for a fresh Plex sign-in;
    /// or the account signed in isn't one that can go on with it.
    NeedsSignIn,
    Stopped,
    Finished,
}

/// A run of the move.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RunInfo {
    pub id: Uuid,
    /// `first`, or `catch_up` (Move in again).
    pub kind: String,
    /// The Plex server's machine identifier: a catch-up chooses it again.
    pub server_id: String,
    pub server_name: String,
    /// The step it's on.
    pub step: String,
    /// The steps, in order.
    pub steps: Vec<String>,
    pub started: i64,
    pub ended: Option<i64>,
    /// Why it stopped, as a code: `stopped` (asked), `backup_failed`,
    /// `failed` (it kept failing; the log says why), or `undone` (the
    /// backup made before it was restored). More may come.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    pub progress: Progress,
}

/// What Undo restores: the latest run's backup, through Backups' restore.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct UndoInfo {
    /// The backup's id, as Backups lists it.
    pub backup: String,
    /// `before_moving_in` or `before_catching_up`.
    pub kind: String,
    /// The run it undoes: `first` or `catch_up`.
    pub run_kind: String,
    /// When the run started (milliseconds since 1970).
    pub started: i64,
}

/// The move's state, its progress, and what Undo restores.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MoveState {
    pub state: MoveStateName,
    pub signed_in: bool,
    /// Signed in, but the account doesn't own the Plex server the run is
    /// from: only the one that does can go on with it, or move in again.
    #[serde(default)]
    pub wrong_account: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<RunInfo>,
    /// Whether the last run's report can still be read (a week).
    pub report: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo: Option<UndoInfo>,
}

/// Home's line about the move.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HomeLine {
    /// For administrators: the step it's on; for a profile whose history
    /// is coming, null.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// For administrators: what it waits for (`sign_in`, `plex`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting: Option<String>,
    /// For administrators: as [`MoveState::wrong_account`].
    #[serde(default)]
    pub wrong_account: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps_done: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    /// For a profile whose history is coming: "What you watched on Plex is
    /// on its way".
    pub history_coming: bool,
}
