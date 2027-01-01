//! The catalog ([catalog.md](../../../specs/catalog.md)): works, copies,
//! libraries and people's data. So far, libraries and their locations; the
//! rest comes with scanning in phase 1a.

use context::Context;
use db::Db;
use uuid::Uuid;

mod access;
mod activity;
mod alike;
mod artwork;
mod attention;
mod box_sets;
mod brought;
mod browse;
mod close_calls;
mod collections;
mod covers;
mod double_files;
mod editions;
mod edits;
mod filtered;
mod follows;
mod having;
mod home_rows;
mod item_data;
mod kept_pictures;
mod labels;
pub mod language;
mod libraries;
mod library_covers;
mod library_order;
mod listing;
mod local;
mod markers;
mod matched;
mod moved_in;
mod moved_matches;
mod my_list;
mod naming;
mod next_up;
mod not_here;
mod people;
mod personal_order;
mod played;
mod playlists;
mod previews;
mod probed;
mod profile_libraries;
mod queried;
mod queued;
mod ranks;
pub mod ratings;
mod related;
mod requested;
mod requests_again;
mod requests_merged;
mod rules;
mod run_time;
mod scanned;
mod search;
mod show_pages;
mod shows;
#[cfg(test)]
mod sql_copies;
mod tmdb_lists;
mod tracks;
mod viewing;
mod wants;
mod watch_state;
mod watched;

pub use access::{AGE_EXEMPT, Access, FILE_SQL, RULES_SQL, Rule, WorkAccess};
pub use activity::ActivityWork;
pub use alike::{alike, found_by, nearest_key, same_but_case};
pub use artwork::{
    ArtworkOwner, BlobMissing, FETCH_AGAIN_AT_MOST, FETCH_AGAIN_FIRST, FETCH_AGAIN_FOR_GOOD, FETCH_ERROR_AT_MOST,
    Later, Picture, SHOWN_FIRST, ToFetch, Toneless, fetch_again_after,
};
pub use attention::{
    ForgotUnplayable, LibraryCounts, LocationFacts, PROBLEMS_AT_MOST, ProblemFile, ProblemList, ProblemPlace,
    RetryProbe, UnplayableFiles, WAITING_AT_MOST, Waiting, WaitingList,
};
pub use box_sets::{
    BOX_SET_LISTED_FROM, BOX_SET_NAME_AT_MOST, BOX_SET_PARTS_AT_MOST, BOX_SET_SUMMARY_AT_MOST, BoxSet, BoxSetArt,
    BoxSetEntry, BoxSetInfo, BoxSetPart, BoxSetPartInfo, BoxSetPictures, BoxSetPoster, BoxSetToFetch, BoxSetView,
    BoxSetsPage,
};
pub use brought::{Brought, BroughtChanges, BroughtCounts, BroughtPlay, FoundWork};
pub use browse::{Arrived, HomeArrival, LibraryChanges};
pub use close_calls::{CLOSE_CALLS_AT_MOST, CloseCallList, CloseCallOf, Closed, Rechecked, Revisit};
pub use collections::{
    BUILT_IN, CHANGED_AT_MOST, COLLECTION_SORTS, COLLECTION_WORKS_AT_MOST, COLLECTIONS_AT_MOST, Collection,
    CollectionChange, CollectionKind, CollectionOrder, CollectionPlace, CollectionWorks, CollectionsAfter, MoveTo,
    NewCollection, ROWS_AT_MOST, RowPlace, RowWork, SUMMARY_AT_MOST, TITLE_AT_MOST, Tx, built_in_rule, built_in_title,
    merge_in_order,
};
pub use covers::{
    ArtChoice, ArtSet, COVER_LAYOUT, COVER_WORKS, CollectionArt, CollectionLook, ComposedCover, Cover, CoverShape,
    FIRST_WITH_PICTURES, SQUARE_LAYOUT, WIDE_LAYOUT, first_works,
};
pub use double_files::{FOLLOWS_SQL, OWN_FILE_SQL, seen_by_its_files};
pub use edits::{ArtworkChoice, ArtworkOption, EDITABLE, Edit, FieldValue, Replaced};
pub use filtered::{GenreCount, WatchStatus, WorksFilter};
pub use having::{Having, PictureSize};
pub use home_rows::{BecauseYouWatched, ComingEpisode};
pub use item_data::{ItemPatch, ItemPlay, ItemUpdate};
pub use kept_pictures::PICTURES_WAIT_MS;
pub use labels::{FileChecked, LABEL_AT_MOST, LABELS_AT_MOST, Moves, WorkChecked, clean_labels};
pub use libraries::{Defaults, DefaultsChanged, Follows, LibraryChange};
pub use library_covers::LIBRARY_COVER_WORKS;
pub use library_order::{LibraryOrder, LibraryPlace, LibraryWindow};
pub use listing::{EpisodeRow, EpisodesOf, MarkedBy, ShowCounts};
pub use local::{ArtworkSidecar, LocalFields, NameOf, Named, NfoSidecar, SubtitleSidecar};
pub use markers::{CHAPTERS_AT_MOST, Chapter, Marker, MarkerKind, Timeline, kind_named};
pub use matched::{
    CloseCall, CopyLengths, MatchCandidate, MatchReason, MatchedWork, Metadata, NewArtwork, Unmatched, WorkFacts,
    Written,
};
pub use moved_in::{CollectionCare, CollectionWritten, MARKER_KINDS, MarkersBrought, PlaylistWritten, in_order};
pub use moved_matches::{MatchNow, MatchPut};
pub use my_list::{ListChanged, MyListPage, RATING_LEAST, RATING_MOST};
pub use naming::CollectionUses;
pub use next_up::{
    Continuing, NextWhy, ShowEpisode, ShowNext, ShowPlace, first_episode, following, next_from, next_up, show_next,
    show_place, specials_are_the_run, started,
};
pub use not_here::{
    LISTED_TITLES_AT_MOST, NewTitle, PersonTitleNotHere, PersonTitlesDue, RecommendedNotHere, TITLES_KEPT_MS,
    TitleNotHere,
};
pub use people::{Credit, NewCredit, PersonDetail, PersonFacts, PersonFound, PersonToFetch, PersonWork, PhotoToFetch};
pub use played::{
    CopyToPlay, Kept, PartToPlay, PeopleData, PictureFormat, PlayedTo, Progress, RESUME_AFTER_MS, Resume, ShowAudio,
    ShowFormats, Unplayable, WATCHED_AT, WorkToPlay, past_watched, watched_from,
};
pub use playlists::{
    ADDED_AT_MOST, ENTRIES_AT_MOST, PLAYLIST_KINDS, PLAYLIST_TITLE_AT_MOST, PLAYLISTS_AT_MOST, Playlist,
    PlaylistEntries, PlaylistEntry, PlaylistPlace,
};
pub use previews::{
    Background, BackgroundChange, FailedPreview, FileNamed, FilePreviews, LibraryOff, PREVIEW_ERROR_AT_MOST,
    PreviewCounts, PreviewFailure, PreviewKey, PreviewRetry, PreviewSet, PreviewsMade, ToPreview,
};
pub use probed::{
    MediaSummary, PROBE_AGAIN_AT_MOST, PROBE_AGAIN_FIRST, PROBE_AT_MOST, PROBE_ERROR_AT_MOST, ProbeFailure, Probed,
    ToProbe, Track, TrackKind, probe_again_after,
};
pub use profile_libraries::ProfileLibrary;
pub use queried::{
    LIKE_AT_MOST, PageFacts, QUERIED_AT_MOST, Queried, QueriedPage, QueryFilters, SortKey, THEN_AT_MOST, WorkDetails,
    WorksAfter, WorksQuery, WorksSort,
};
pub use queued::{ListItems, ListKind, QUEUED_AT_MOST, QueueTitle};
pub use ranks::{
    ProfileAccess, RANK_ALL, RANK_ALL_EVERY, RANK_CHANGED, RANK_CHANGED_EVERY, RANKS, RankCursor, RankFilter, Ranked,
    Ranking, Ranks, SeesEverything, TIER_ADDED, TIER_MY_LIST, TIER_NEXT_UP, TIER_PLAYED, TIER_REST,
};
pub use related::{BoxSetFilms, Related, WithoutRelated};
pub use requested::{
    Asked, EpisodeOf, ImportTarget, Mirrored, NewRequest, RELEASE_RETRY_FIRST_MS, RELEASE_TRIES_AT_MOST,
    REQUEST_STATES, ReleasedRequest, RequestParts, RequestRow, Requestable, RequestsAfter, RequestsFilter,
    SavedRequest, WantListed, WantOn, WantProgress, WantsFilter,
};
pub use requests_again::RequestGone;
pub use rules::{
    CONDITIONS_AT_MOST, DEPTH_AT_MOST, RULE_KINDS, RULE_LIMIT_AT_MOST, RULE_SORTS, RULE_VERSION, RuleFound, RulePage,
    RulePlace, RuleProblem, RuleScope, SHOW_FIELDS, SHOW_SORTS, SmartRule, UNITS, rule_fields,
};
pub use scanned::{
    DriveFile, FileFacts, Group, GroupFile, GroupPart, Guess, KnownDrive, KnownFile, MISSING_FOR, NewPart, Regrouped,
    ScanTarget, WatchTarget, WorkSummary, WorksPage, edition_key, sort_title,
};
pub use search::{BUILD_EVERY, Found, QUERY_AT_MOST, RESULTS, RESULTS_AT_MOST, Search, fold, plain};
pub use show_pages::{AlsoInRow, EpisodeListed, EpisodePlace, SeasonListed, ShowOwnFacts};
pub use shows::{
    EPISODES_PER_WRITE, EpisodeFound, EpisodeGuess, SeasonFound, ShowFacts, ShowToFill, season_folder, season_title,
};
pub use tmdb_lists::{
    Fetched, LIKE_REQUESTED_AT_MOST, REQUESTS_LIST_AT_MOST, REQUESTS_ROW_AT_LEAST, REQUESTS_ROW_AT_MOST, RequestsRow,
    RequestsRowKind, RequestsRowTitle, TMDB_LISTS_EVERY_MS, TmdbLists,
};
pub use tracks::{AudioSetting, AudioWanted, SubtitleChoice, SubtitlesShow, SubtitlesWanted, TrackLike, TracksWanted};
pub use viewing::Viewing;
pub use wants::{NewWant, WANT_STATES, WANTS_KEPT_MS, WantMade};
pub use watch_state::{
    ShowWatch, WATCH_ALL, WATCH_ALL_EVERY, WATCH_CHANGED, WATCH_CHANGED_EVERY, WATCH_SQL, WATCH_STATES, WatchKept,
    WatchPass, WatchStates,
};
pub use watched::{DataField, Mark, Marked, PeopleChange, TIMES_AT_MOST, WatchedMark};

/// The kinds a library can be (catalog.md#libraries).
pub const KINDS: &[&str] = &["movies", "shows", "music", "audiobooks", "podcasts", "videos"];
/// A library's name, in characters.
pub const NAME_AT_MOST: usize = 100;
/// A location's root, in bytes.
pub const ROOT_AT_MOST: usize = 4096;
/// Locations in one library.
pub const LOCATIONS_AT_MOST: usize = 64;

/// A library, as a list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Library {
    pub id: Uuid,
    pub name: String,
    /// One of [`KINDS`].
    pub kind: String,
}

/// A library a work is in, with the language its metadata is fetched in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryOf {
    pub id: Uuid,
    pub name: String,
    /// One of [`KINDS`].
    pub kind: String,
    /// Its language, BCP 47 (`en`, `pt-BR`).
    pub language: String,
}

/// A library with its settings and locations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryDetail {
    pub library: Library,
    /// BCP 47 language and ISO 3166 country its metadata is fetched in.
    pub language: String,
    pub country: String,
    /// Which of them follow the server's, taking its new one when it
    /// changes, rather than being set for the library.
    pub follows: Follows,
    pub locations: Vec<Location>,
}

/// A place a library's files are: a connection's `Source` and a root in it
/// (sources.md#backends).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub id: Uuid,
    pub connection: Uuid,
    pub root: String,
    /// Whether its files can be read now.
    pub reachable: bool,
}

/// What a new library is made of. Its locations are checked by the caller
/// first: the catalog doesn't reach sources.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewLibrary {
    pub name: String,
    pub kind: String,
    pub language: String,
    pub country: String,
    pub locations: Vec<NewLocation>,
}

impl NewLibrary {
    /// Whether it can be added, by its fields alone: callers check these
    /// before the slower checks of its locations.
    pub fn check(&self) -> Result<(), CatalogError> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(invalid("name", "catalog.invalid.nameEmpty"));
        }
        if name.chars().count() > NAME_AT_MOST {
            return Err(invalid("name", "catalog.invalid.nameTooLong"));
        }
        if !KINDS.contains(&self.kind.as_str()) {
            return Err(invalid("kind", "catalog.invalid.noSuchKind"));
        }
        if !is_language(&self.language) {
            return Err(invalid("language", "catalog.invalid.notALanguage"));
        }
        if !is_country(&self.country) {
            return Err(invalid("country", "catalog.invalid.notACountry"));
        }
        if self.locations.is_empty() {
            return Err(invalid("locations", "catalog.invalid.needsAFolder"));
        }
        if self.locations.len() > LOCATIONS_AT_MOST {
            return Err(invalid("locations", "catalog.invalid.tooManyLocations"));
        }
        let mut seen = std::collections::HashSet::new();
        for location in &self.locations {
            if location.root.is_empty() || location.root.len() > ROOT_AT_MOST || location.root.contains('\0') {
                return Err(invalid("locations", "catalog.invalid.badRoots"));
            }
            if !seen.insert((location.connection, location.root.as_str())) {
                return Err(invalid("locations", "catalog.invalid.folderTwice"));
            }
        }
        Ok(())
    }
}

/// Where works are held ([`Catalog::libraries_holding`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Holding {
    /// The libraries holding any of them, each once, in order.
    pub libraries: Vec<Uuid>,
    /// Whether any of them is in no library.
    pub elsewhere: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewLocation {
    pub connection: Uuid,
    pub root: String,
}

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[error(transparent)]
    Write(#[from] db::DbError),
    /// Work off the async threads that didn't finish.
    #[error(transparent)]
    Cpu(#[from] jobs::CpuError),
    /// A field that can't be used: which, and why, for people (a key of
    /// the server's catalogs, `crates/i18n/locales`).
    #[error("{field} can't be used: {}", i18n::t(i18n::ENGLISH, why))]
    Invalid { field: &'static str, why: &'static str },
    /// A smart rule that can't be used: where, and why
    /// (catalog.md#smart-rules).
    #[error("the rule can't be used: {0}")]
    Rule(Box<RuleProblem>),
    /// A smart collection or playlist whose rule this version can't read
    /// can't be made a list: it would hold nothing, and the rule be lost.
    #[error("this version can't read the rule")]
    RuleUnreadable,
}

fn invalid(field: &'static str, why: &'static str) -> CatalogError {
    CatalogError::Invalid { field, why }
}

/// The catalog's interface. Cheap to clone.
#[derive(Clone)]
pub struct Catalog {
    pub(crate) context: Context,
    pub(crate) db: Db,
    /// Each change to a profile's data on a work, for the event stream.
    pub(crate) changes: tokio::sync::broadcast::Sender<PeopleChange>,
    /// Each change to rows, for the event stream ([`Catalog::rows_changes`]).
    pub(crate) rows: tokio::sync::broadcast::Sender<Option<Uuid>>,
    pub(crate) resume_hints: std::sync::Arc<profile_libraries::ResumeHints>,
    /// Each library's collections' cover works, kept a minute
    /// (catalog.md#a-collections-cover).
    pub(crate) cover_picks: std::sync::Arc<covers::Picks>,
    /// Each library's titles for its cover (catalog.md#a-librarys-cover).
    pub(crate) library_covers: std::sync::Arc<library_covers::LibraryCovers>,
    collection_pages: std::sync::Arc<collections::pages::Pages>,
    library_pages: std::sync::Arc<library_order::LibraryPages>,
}

impl Catalog {
    pub fn new(context: Context, db: Db) -> Self {
        let (changes, _) = tokio::sync::broadcast::channel(watched::CHANGES_KEPT);
        let (rows, _) = tokio::sync::broadcast::channel(collections::ROWS_KEPT);
        Self {
            context,
            db,
            changes,
            rows,
            resume_hints: std::sync::Arc::default(),
            cover_picks: std::sync::Arc::default(),
            library_covers: std::sync::Arc::default(),
            collection_pages: std::sync::Arc::default(),
            library_pages: std::sync::Arc::default(),
        }
    }

    /// Every library, in the shared order. Which ones a profile may see,
    /// and its own order, come with profiles' limits (phase 1b).
    pub async fn libraries(&self) -> Result<Vec<Library>, CatalogError> {
        let rows = sqlx::query!(r#"SELECT id AS "id!: Uuid", name, kind FROM libraries ORDER BY position, name"#)
            .fetch_all(self.db.read())
            .await?;
        Ok(rows.into_iter().map(|row| Library { id: row.id, name: row.name, kind: row.kind }).collect())
    }

    /// The library a location is in; none for a location that's gone.
    pub async fn library_of_location(&self, location: Uuid) -> Result<Option<Uuid>, CatalogError> {
        Ok(sqlx::query_scalar!(r#"SELECT library_id AS "id!: Uuid" FROM locations WHERE id = ?1"#, location)
            .fetch_optional(self.db.read())
            .await?)
    }

    /// The libraries that hold any of `works`, each once, in order, and
    /// whether any of `works` is in none (a film credited to someone, or
    /// a box set's part, that's not in a library); works no longer there
    /// count for neither.
    pub async fn libraries_holding(&self, works: &[Uuid]) -> Result<Holding, CatalogError> {
        if works.is_empty() {
            return Ok(Holding::default());
        }
        let asked = ids_json(works);
        // Each work still there, with each library holding it, or none: a
        // work gone meanwhile (merged, removed) is in no page to refresh.
        let rows = sqlx::query!(
            r#"SELECT library_works.library_id AS "library?: Uuid" FROM works
               LEFT JOIN library_works ON library_works.work_id = works.id
               WHERE works.id IN (SELECT unhex(value) FROM json_each(?1))"#,
            asked
        )
        .fetch_all(self.db.read())
        .await?;
        let elsewhere = rows.iter().any(|r| r.library.is_none());
        let mut libraries: Vec<Uuid> = rows.iter().filter_map(|r| r.library).collect();
        libraries.sort_unstable();
        libraries.dedup();
        Ok(Holding { libraries, elsewhere })
    }

    /// The libraries that hold a title `library` does, it among them,
    /// each once: their pages may show its files' comings and goings. Only
    /// `library` when the others can't be read.
    pub async fn libraries_sharing(&self, library: Uuid) -> Vec<Uuid> {
        // Films and shows: a season or episode is in a library its show is in.
        let mut libraries = sqlx::query_scalar!(
            r#"SELECT DISTINCT other.library_id AS "id!: Uuid" FROM library_works mine
               JOIN library_works other ON other.work_id = mine.work_id
               WHERE mine.library_id = ?1 AND mine.parent_id IS NULL"#,
            library
        )
        .fetch_all(self.db.read())
        .await
        .unwrap_or_else(|err| {
            tracing::warn!(%library, "the libraries sharing its titles can't be read: {err}");
            Vec::new()
        });
        if !libraries.contains(&library) {
            libraries.push(library);
        }
        libraries
    }

    /// One library, with its locations in order.
    pub async fn library(&self, id: Uuid) -> Result<Option<LibraryDetail>, CatalogError> {
        // One snapshot for both, so a library removed meanwhile isn't read
        // without its locations.
        let mut read = self.db.read().begin().await?;
        let Some(row) = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", name, kind, language, country,
                          language_follows AS "language_follows!: bool", country_follows AS "country_follows!: bool"
                   FROM libraries WHERE id = ?1"#,
            id
        )
        .fetch_optional(&mut *read)
        .await?
        else {
            return Ok(None);
        };
        let locations = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", connection_id AS "connection!: Uuid", root, reachable AS "reachable!: bool"
               FROM locations WHERE library_id = ?1 ORDER BY position"#,
            id
        )
        .fetch_all(&mut *read)
        .await?
        .into_iter()
        .map(|row| Location { id: row.id, connection: row.connection, root: row.root, reachable: row.reachable })
        .collect();
        Ok(Some(LibraryDetail {
            library: Library { id: row.id, name: row.name, kind: row.kind },
            language: row.language,
            country: row.country,
            follows: Follows { language: row.language_follows, country: row.country_follows },
            locations,
        }))
    }

    /// Adds a library, last in the shared order, with the language and
    /// country it's given set for it.
    pub async fn add_library(&self, new: NewLibrary) -> Result<LibraryDetail, CatalogError> {
        self.add_library_following(new, Follows::default()).await
    }

    /// Adds a library, last in the shared order. What `follows` names is
    /// the server's, and follows it; the rest is as `new` gives it.
    pub async fn add_library_following(
        &self,
        mut new: NewLibrary,
        follows: Follows,
    ) -> Result<LibraryDetail, CatalogError> {
        new.check()?;
        let name = new.name.trim().to_owned();
        let id = self.context.new_id();
        let created = self.context.now_ms();
        let mut tx = self.db.write().await?;
        // The server's, as it is in this transaction.
        let defaults =
            sqlx::query!("SELECT language, country FROM catalog_defaults WHERE id = 1").fetch_one(&mut *tx).await?;
        if follows.language {
            new.language = defaults.language;
        }
        if follows.country {
            new.country = defaults.country;
        }
        let seq = next_seq(&mut tx).await?;
        let position = sqlx::query_scalar!(r#"SELECT COALESCE(MAX(position), 0) + 1 AS "p!: i64" FROM libraries"#)
            .fetch_one(&mut *tx)
            .await?;
        sqlx::query!(
            "INSERT INTO libraries (id, name, kind, position, language, country, language_follows, country_follows,
                                    created, seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            id,
            name,
            new.kind,
            position,
            new.language,
            new.country,
            follows.language,
            follows.country,
            created,
            seq
        )
        .execute(&mut *tx)
        .await?;
        let mut locations = Vec::new();
        for (n, location) in new.locations.into_iter().enumerate() {
            let location_id = self.context.new_id();
            let position = i64::try_from(n).unwrap_or(i64::MAX);
            sqlx::query!(
                "INSERT INTO locations (id, library_id, connection_id, root, position) VALUES (?1, ?2, ?3, ?4, ?5)",
                location_id,
                id,
                location.connection,
                location.root,
                position
            )
            .execute(&mut *tx)
            .await?;
            locations.push(Location {
                id: location_id,
                connection: location.connection,
                root: location.root,
                reachable: true,
            });
        }
        // Its built-in collections, made with it.
        self.make_built_ins(&mut tx, id, &new.kind).await?;
        tx.commit().await?;
        Ok(LibraryDetail {
            library: Library { id, name, kind: new.kind },
            language: new.language,
            country: new.country,
            follows,
            locations,
        })
    }

    /// Removes a library and its locations, and their files with them.
    /// Works no other library has go when the scanner next tidies
    /// (catalog.md#when-works-go); those that stay let go of what its
    /// files' NFOs gave them. Whether it was there.
    pub async fn remove_library(&self, id: Uuid, name_of: NameOf<'_>) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        let files = sqlx::query_scalar!(
            r#"SELECT f.id AS "id!: Uuid" FROM locations l JOIN files f ON f.location_id = l.id
               WHERE l.library_id = ?1"#,
            id
        )
        .fetch_all(&mut *tx)
        .await?;
        scanned::remove_files(&mut tx, &self.context, &files, name_of, self.context.now_ms()).await?;
        let removed = sqlx::query!("DELETE FROM libraries WHERE id = ?1", id).execute(&mut *tx).await?.rows_affected();
        if removed > 0 {
            next_seq(&mut tx).await?;
        }
        tx.commit().await?;
        Ok(removed > 0)
    }
}

/// Moves the catalog's change counter on (catalog.md#changes).
async fn next_seq(tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar!(r#"UPDATE catalog_seq SET value = value + 1 WHERE id = 1 RETURNING value AS "value!: i64""#)
        .fetch_one(&mut **tx)
        .await
}

/// An ISO 3166 country: two capital letters.
pub fn is_country(code: &str) -> bool {
    code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase())
}

/// A BCP 47 tag of the kinds people use: a two- or three-letter language,
/// then a script (`Hans`), a region (`BR`, `419`) and variants, each
/// optional and in that order; no extensions.
pub fn is_language(tag: &str) -> bool {
    if tag.len() > 35 {
        return false;
    }
    let mut parts = tag.split('-').peekable();
    if !parts.next().is_some_and(|l| (2..=3).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_lowercase())) {
        return false;
    }
    let letters = |p: &str, n: usize| p.len() == n && p.bytes().all(|b| b.is_ascii_alphabetic());
    if parts.peek().is_some_and(|p| letters(p, 4)) {
        parts.next();
    }
    if parts.peek().is_some_and(|p| {
        (p.len() == 2 && p.bytes().all(|b| b.is_ascii_uppercase()))
            || (p.len() == 3 && p.bytes().all(|b| b.is_ascii_digit()))
    }) {
        parts.next();
    }
    parts.all(|p| {
        p.bytes().all(|b| b.is_ascii_alphanumeric())
            && ((5..=8).contains(&p.len()) || (p.len() == 4 && p.as_bytes()[0].is_ascii_digit()))
    })
}

/// Ids as a JSON array of hex, for one query for all of them: read in SQL
/// as `id IN (SELECT unhex(value) FROM json_each(?))`, which can use the
/// id's index.
pub fn ids_json<'a>(ids: impl IntoIterator<Item = &'a Uuid>) -> String {
    serde_json::Value::Array(ids.into_iter().map(|id| serde_json::Value::String(id.simple().to_string())).collect())
        .to_string()
}

#[cfg(test)]
mod language_tests {
    use super::is_language;

    #[test]
    fn language_tags_people_use_are_taken_and_others_not() {
        for tag in ["en", "fr", "pt-BR", "zh-Hans", "zh-Hant-TW", "es-419", "de-CH-1901", "sl-rozaj"] {
            assert!(is_language(tag), "{tag}");
        }
        for tag in ["", "EN", "e", "en-", "en-12", "en-a", "en-br", "en-x-private", "english", "en_GB"] {
            assert!(!is_language(tag), "{tag}");
        }
    }
}
