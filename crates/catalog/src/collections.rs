//! Collections (catalog.md#collections-and-playlists): a library's works
//! grouped by administrators (manual) or by a rule (smart), and
//! the rows they make on Home and on their library's home
//! (catalog.md#pinned-rows).
//!
//! A collection is its library's: a profile sees it where it sees that
//! library, holding only the works its limits let through. Each library of
//! movies or shows starts with four built-in smart collections
//! (catalog.md#built-in-collections), made once, so
//! one an administrator deletes stays deleted until New collection makes
//! it again.

pub(crate) mod pages;

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use futures_util::{StreamExt as _, TryStreamExt as _};
use i18n::Text;
use serde_json::json;
use tokio::sync::OnceCell;
use uuid::Uuid;

use crate::naming::{in_use, names_lists, naming};
use crate::rules::{RuleFound, RulePlace, RuleProblem, RuleScope, SmartRule};
use crate::{Access, Catalog, CatalogError, Queried, SortKey, WorksAfter, WorksSort, invalid, next_seq};

/// How many of a page's collections are read at once: more gained little,
/// and would leave other requests fewer of the database's readers.
const READ_AT_ONCE: usize = 2;

/// How many changes to rows are kept for a listener that's behind.
pub(crate) const ROWS_KEPT: usize = 256;

/// How many times a smart list made manual finds its titles again, as some
/// go each time: a scan could take titles away for minutes.
pub(crate) const FOUND_AGAIN_AT_MOST: usize = 5;

/// The library of the collection `id`, when it's a row: on Home or its
/// library's home.
pub(crate) async fn row_of(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    id: Uuid,
) -> Result<Option<Uuid>, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT library_id AS "library!: Uuid" FROM collections
           WHERE id = ?1 AND (home_position IS NOT NULL OR library_position IS NOT NULL)"#,
        id
    )
    .fetch_optional(&mut **tx)
    .await?)
}

/// A collection's title, in characters.
pub const TITLE_AT_MOST: usize = 200;
/// A collection's summary, in characters.
pub const SUMMARY_AT_MOST: usize = 4000;
/// Collections in one library.
pub const COLLECTIONS_AT_MOST: usize = 2000;
/// Works in one manual collection.
pub const COLLECTION_WORKS_AT_MOST: usize = 10_000;
/// Works added or removed at once.
pub const CHANGED_AT_MOST: usize = 1000;
/// Rows on Home, or on a library's home.
pub const ROWS_AT_MOST: usize = 50;
/// The built-in collections, in the order they're made.
pub const BUILT_IN: &[&str] = &["recently_added", "recently_released", "top_rated", "top_unwatched"];
/// The orders a manual collection can have.
pub const COLLECTION_SORTS: &[&str] = &["custom", "release", "title", "added"];

/// Where a page of a collection's works ends (api.md#listings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollectionPlace {
    /// A smart one's: after a work in the rule's order (or the one asked).
    Rule(RulePlace),
    /// A manual one's: after this work, where it still is; else after the
    /// place its sort keys had.
    Fixed { keys: Vec<SortKey>, position: u64, id: Uuid },
}

/// A page of a collection's works, how many it holds for the profile, and
/// where the next page starts, if there's one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectionWorks {
    pub items: Vec<Uuid>,
    pub total: i64,
    pub next: Option<CollectionPlace>,
}

/// A manual collection's work as its order has it.
#[derive(Debug, Clone)]
pub(crate) struct FixedWork {
    pub(crate) id: Uuid,
    /// What the order asked sorts by first and second, both ascending.
    keys: [SortKey; 2],
    position: f64,
    /// Its sort title in lower case, the last tie-breaker before its id.
    title: String,
}

impl FixedWork {
    fn place(&self) -> CollectionPlace {
        let mut keys = self.keys.to_vec();
        keys.push(SortKey::Text(self.title.clone()));
        CollectionPlace::Fixed { keys, position: self.position.to_bits(), id: self.id }
    }

    /// Where a page ended with a work, which may be gone since.
    fn at(keys: &[SortKey], position: u64, id: Uuid) -> Option<Self> {
        let [a, b, SortKey::Text(title)] = keys else { return None };
        Some(Self { id, keys: [a.clone(), b.clone()], position: f64::from_bits(position), title: title.clone() })
    }

    /// Where it is beside `other`, as SQLite sorts them.
    fn compare(&self, other: &Self) -> Ordering {
        self.keys[0]
            .sql_cmp(&other.keys[0])
            .then_with(|| self.keys[1].sql_cmp(&other.keys[1]))
            .then_with(|| self.position.total_cmp(&other.position))
            .then_with(|| self.title.cmp(&other.title))
            .then_with(|| self.id.cmp(&other.id))
    }

    /// Puts it where `added` does by when works came, the latest first and
    /// those without a date last, as [`Catalog::fixed_works`] keys them.
    fn arrived(&mut self, added: Option<i64>) {
        self.keys = [SortKey::Int(i64::from(added.is_none())), SortKey::Int(-added.unwrap_or(0))];
    }
}

/// Where a page of a library's collections ends (api.md#listings): after
/// this one, by its keys in the order asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionsAfter {
    /// When it was made, or last changed, for those orders.
    pub at: i64,
    pub sort_title: String,
    pub id: Uuid,
}

impl CollectionsAfter {
    /// Where a page ending with `collection`, in `order`, ends.
    pub fn of(collection: &Collection, order: CollectionOrder) -> Self {
        let at = match order {
            CollectionOrder::Title => 0,
            CollectionOrder::Added => collection.created,
            CollectionOrder::Updated => collection.updated,
        };
        Self { at, sort_title: collection.sort_title.clone(), id: collection.id }
    }
}

/// Where a move puts a work in a collection, or an entry in a playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveTo {
    /// At this place, from 0; past the end is last.
    Index(usize),
    /// Right after this work, or entry: a list shown in part moves as it's
    /// seen, what isn't shown staying where it is.
    After(Uuid),
}

impl MoveTo {
    /// Where in `order` (the moved one taken out) it goes, `at` where it
    /// was, and `moved` what's moved; `None` if `After` names one not
    /// there.
    pub(crate) fn place(self, order: &[Uuid], at: usize, moved: Uuid) -> Option<usize> {
        match self {
            Self::Index(index) => Some(index.min(order.len())),
            Self::After(other) if other == moved => Some(at),
            Self::After(other) => order.iter().position(|e| *e == other).map(|n| n + 1),
        }
    }
}

/// The orders a library's collections list in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CollectionOrder {
    /// A to Z, by sort title.
    #[default]
    Title,
    /// Newest first.
    Added,
    /// Last changed first.
    Updated,
}

/// How a collection is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionKind {
    /// Works an administrator chose.
    Manual,
    /// Works a rule finds.
    Smart,
}

impl CollectionKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Smart => "smart",
        }
    }

    fn read(name: &str) -> Self {
        match name {
            "smart" => Self::Smart,
            _ => Self::Manual,
        }
    }
}

/// A collection, as it's kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Collection {
    pub id: Uuid,
    pub library: Uuid,
    /// One of [`BUILT_IN`], for a built-in one.
    pub builtin: Option<String>,
    /// Its title: a built-in one's English one until it's renamed.
    pub title: String,
    /// What it's sorted by among its library's: its title, lower case,
    /// without a leading "The".
    pub sort_title: String,
    /// Whether an administrator renamed it (a built-in one's title is
    /// translated until then).
    pub renamed: bool,
    pub summary: Option<String>,
    pub kind: CollectionKind,
    /// A smart one's rule; none if this version can't read it.
    pub rule: Option<SmartRule>,
    /// A manual one's order: one of [`COLLECTION_SORTS`].
    pub sort: String,
    /// Its own poster, as a blob reference, if one was chosen.
    pub poster: Option<String>,
    /// Its place among the rows on Home, and on its library's home.
    pub home_position: Option<i64>,
    pub library_position: Option<i64>,
    /// The tool's token that keeps it, and the token's name.
    pub kept_by: Option<Uuid>,
    pub kept_by_name: Option<String>,
    pub created: i64,
    /// When its title, summary, rule, order or works last changed.
    pub updated: i64,
    pub seq: i64,
}

impl Collection {
    /// Whether it's a smart one whose rule this version can't read, so it
    /// holds nothing.
    pub fn unreadable(&self) -> bool {
        self.kind == CollectionKind::Smart && self.rule.is_none()
    }

    /// The order a smart collection lists in, which another one could
    /// share on Home: its saved sort, else its rule's. `None` for a manual
    /// one, whose order is its own, or a shuffled one
    /// (catalog.md#pinned-rows).
    pub fn shared_order(&self) -> Option<(String, bool)> {
        let rule = self.rule.as_ref()?;
        let (sort, descending) = match sort_order(&self.sort) {
            Some((sort, descending)) => (sort.to_owned(), descending),
            None => (rule.sort.clone(), rule.descending),
        };
        (crate::rules::works_sort_named(&sort) != WorksSort::Random).then_some((sort, descending))
    }

    /// A built-in Recently Added as it was made: a row of its own on Home
    /// for each library, "Recently Added in <library>"
    /// (catalog.md#pinned-rows).
    pub fn untouched_recently_added(&self, library_kind: &str) -> bool {
        self.builtin.as_deref() == Some("recently_added")
            && !self.renamed
            && self.rule.as_ref() == top_kind(library_kind).map(|k| built_in_rule("recently_added", k)).as_ref()
    }
}

/// A new collection.
#[derive(Debug, Clone, PartialEq)]
pub struct NewCollection {
    pub library: Uuid,
    pub title: String,
    pub summary: Option<String>,
    /// A smart one's rule, checked; `None` for a manual one.
    pub rule: Option<SmartRule>,
    /// A manual one's works, in order.
    pub works: Vec<Uuid>,
    /// One of the built-in ones, made again (its rule and its name).
    pub builtin: Option<String>,
    /// The tool that made it: its token's id and name.
    pub kept_by: Option<(Uuid, String)>,
}

/// A change to a collection: each field that's `Some` changes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CollectionChange {
    pub title: Option<String>,
    pub summary: Option<Option<String>>,
    /// A rule makes it smart; `Some(None)` makes a smart one manual,
    /// keeping what it found then.
    pub rule: Option<Option<SmartRule>>,
    pub sort: Option<String>,
    /// The tool that changed it, which keeps it from now on.
    pub kept_by: Option<(Uuid, String)>,
    /// The profile making the change: a smart one made manual keeps what
    /// its rule finds for it.
    pub by: Option<(Uuid, Access)>,
    /// Put last on Home's rows, or taken off them; one there already stays
    /// where it is.
    pub on_home: Option<bool>,
    /// The same for its library's home.
    pub on_library_home: Option<bool>,
}

/// Where a row of collections is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowPlace {
    Home,
    Library(Uuid),
}

/// A work of a row, as its collection lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowWork {
    pub id: Uuid,
    /// Where it is in a smart collection's order; `None` in a manual one's,
    /// which no other shares. Nothing to go by in a shuffled one, which
    /// shares none either ([`Collection::shared_order`]).
    pub place: Option<WorksAfter>,
}

/// The library kinds whose collections list these kinds of works first.
pub(crate) fn top_kind(library_kind: &str) -> Option<&'static str> {
    match library_kind {
        "movies" => Some("movie"),
        "shows" => Some("show"),
        _ => None,
    }
}

/// The fewest votes a work needs to be among the highest rated: Top Rated's.
pub(crate) const TOP_RATED_VOTES: i64 = 100;

/// A built-in collection's rule, for a library listing `kind`.
pub fn built_in_rule(builtin: &str, kind: &str) -> SmartRule {
    let rule = match builtin {
        "recently_released" => json!({ "version": 1, "kind": kind,
            "match": { "all": [ { "field": "released", "op": "in_last", "values": [1], "unit": "years" } ] },
            "sort": { "by": "released", "descending": true } }),
        "top_rated" => json!({ "version": 1, "kind": kind,
            "match": { "all": [ { "field": "audience_votes", "op": "at_least", "values": [TOP_RATED_VOTES] } ] },
            "sort": { "by": "audience_rating", "descending": true } }),
        "top_unwatched" => json!({ "version": 1, "kind": kind,
            "match": { "all": [ { "field": "audience_votes", "op": "at_least", "values": [TOP_RATED_VOTES] },
                                { "field": "watch_state", "op": "is", "values": ["unwatched"] } ] },
            "sort": { "by": "audience_rating", "descending": true } }),
        _ => json!({ "version": 1, "kind": kind, "match": { "all": [] },
            "sort": { "by": "added", "descending": true } }),
    };
    // Written here, so read without fail.
    SmartRule::parse(&rule).unwrap_or(SmartRule {
        kind: kind.to_owned(),
        matching: crate::rules::Group { any: false, clauses: Vec::new() },
        sort: "added".to_owned(),
        descending: true,
        limit: None,
    })
}

/// A built-in collection's English title, kept until it's renamed.
pub fn built_in_title(builtin: &str) -> &'static str {
    match builtin {
        "recently_released" => "Recently Released",
        "top_rated" => "Top Rated",
        "top_unwatched" => "Top Unwatched",
        _ => "Recently Added",
    }
}

fn clean_title(title: &str, field: &'static str) -> Result<String, CatalogError> {
    let title = title.trim();
    if title.is_empty() || title.chars().any(char::is_control) {
        return Err(invalid(field, "catalog.collections.titleEmpty"));
    }
    if title.chars().count() > TITLE_AT_MOST {
        return Err(invalid(field, "catalog.collections.titleTooLong"));
    }
    Ok(title.to_owned())
}

fn clean_summary(summary: Option<&str>) -> Result<Option<String>, CatalogError> {
    let Some(summary) = summary.map(str::trim).filter(|s| !s.is_empty()) else { return Ok(None) };
    if summary.chars().count() > SUMMARY_AT_MOST {
        return Err(invalid("summary", "catalog.collections.summaryTooLong"));
    }
    Ok(Some(summary.to_owned()))
}

/// One write to the database, committed or nothing.
pub type Tx = sqlx::Transaction<'static, sqlx::Sqlite>;

struct CollectionRow {
    id: Uuid,
    library_id: Uuid,
    builtin: Option<String>,
    title: String,
    sort_title: String,
    renamed: bool,
    summary: Option<String>,
    kind: String,
    rule: Option<String>,
    sort: String,
    poster: Option<String>,
    home_position: Option<i64>,
    library_position: Option<i64>,
    kept_by: Option<Uuid>,
    kept_by_name: Option<String>,
    created: i64,
    updated: i64,
    seq: i64,
}

impl From<CollectionRow> for Collection {
    fn from(row: CollectionRow) -> Self {
        let kind = CollectionKind::read(&row.kind);
        let rule = match kind {
            CollectionKind::Smart => SmartRule::read_kept(row.rule.as_deref()),
            CollectionKind::Manual => None,
        };
        Self {
            id: row.id,
            library: row.library_id,
            builtin: row.builtin,
            title: row.title,
            sort_title: row.sort_title,
            renamed: row.renamed,
            summary: row.summary,
            kind,
            rule,
            sort: row.sort,
            poster: row.poster,
            home_position: row.home_position,
            library_position: row.library_position,
            kept_by: row.kept_by,
            kept_by_name: row.kept_by_name,
            created: row.created,
            updated: row.updated,
            seq: row.seq,
        }
    }
}

impl Catalog {
    /// Makes new `library`'s built-in collections in `tx`: Recently Added
    /// (on Home and the library's home), Recently Released and Top Rated
    /// (on the library's home) and Top Unwatched (on Home, after Recently
    /// Added), for libraries of movies and shows; on Home only while it
    /// has room ([`ROWS_AT_MOST`]).
    pub(crate) async fn make_built_ins(&self, tx: &mut Tx, library: Uuid, kind: &str) -> Result<(), CatalogError> {
        let Some(kind) = top_kind(kind) else { return Ok(()) };
        let now = self.context.now_ms();
        let seq = next_seq(tx).await?;
        let rows_at_most = i64::try_from(ROWS_AT_MOST).unwrap_or(i64::MAX);
        for builtin in BUILT_IN {
            let (home, here) = match *builtin {
                "recently_added" => (true, true),
                "top_unwatched" => (true, false),
                _ => (false, true),
            };
            let id = self.context.new_id();
            let rule = built_in_rule(builtin, kind).to_json().to_string();
            let title = built_in_title(builtin);
            let sort_title = crate::sort_title(title);
            sqlx::query!(
                "INSERT INTO collections (id, library_id, builtin, title, sort_title, kind, rule, sort,
                                          home_position, library_position, created, updated, seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'smart', ?6, 'custom',
                         CASE WHEN ?7 AND (SELECT COUNT(*) FROM collections WHERE home_position IS NOT NULL) < ?11
                              THEN (SELECT IFNULL(MAX(home_position), 0) + 1 FROM collections) END,
                         CASE WHEN ?8 THEN (SELECT IFNULL(MAX(library_position), 0) + 1 FROM collections
                                            WHERE library_id = ?2) END, ?9, ?9, ?10)",
                id,
                library,
                builtin,
                title,
                sort_title,
                rule,
                home,
                here,
                now,
                seq,
                rows_at_most
            )
            .execute(&mut **tx)
            .await?;
            search_name(tx, id, title).await?;
        }
        Ok(())
    }

    /// One collection, as it's kept, whoever asks.
    pub async fn collection(&self, id: Uuid) -> Result<Option<Collection>, CatalogError> {
        let row = sqlx::query_as!(
            CollectionRow,
            r#"SELECT c.id AS "id!: Uuid", c.library_id AS "library_id!: Uuid", c.builtin, c.title, c.sort_title, c.renamed AS "renamed!: bool", c.summary, c.kind, c.rule, c.sort, c.poster,
                      c.home_position, c.library_position, c.kept_by AS "kept_by?: Uuid", c.kept_by_name,
                      c.created, c.updated, c.seq
               FROM collections c
               WHERE c.id = ?1"#,
            id
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(Collection::from))
    }

    /// Every collection of `library`, by title.
    pub async fn library_collections(&self, library: Uuid) -> Result<Vec<Collection>, CatalogError> {
        self.library_collections_in(library, CollectionOrder::Title).await
    }

    /// Every collection of `library`, in `order`.
    pub async fn library_collections_in(
        &self,
        library: Uuid,
        order: CollectionOrder,
    ) -> Result<Vec<Collection>, CatalogError> {
        let order = match order {
            CollectionOrder::Title => 0,
            CollectionOrder::Added => 1,
            CollectionOrder::Updated => 2,
        };
        let rows = sqlx::query_as!(
            CollectionRow,
            r#"SELECT c.id AS "id!: Uuid", c.library_id AS "library_id!: Uuid", c.builtin, c.title, c.sort_title, c.renamed AS "renamed!: bool", c.summary, c.kind, c.rule, c.sort, c.poster,
                      c.home_position, c.library_position, c.kept_by AS "kept_by?: Uuid", c.kept_by_name,
                      c.created, c.updated, c.seq
               FROM collections c
               WHERE c.library_id = ?1
               ORDER BY CASE ?2 WHEN 1 THEN -c.created WHEN 2 THEN -c.updated ELSE 0 END, c.sort_title, c.id"#,
            library,
            order
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(Collection::from).collect())
    }

    /// The collections of `library` after `after`, in `order` (each walked
    /// by its own index), for a page of them: those after it, as many as
    /// there are, as the caller leaves out what the profile doesn't see.
    pub async fn library_collections_after(
        &self,
        library: Uuid,
        order: CollectionOrder,
        after: Option<&CollectionsAfter>,
    ) -> Result<Vec<Collection>, CatalogError> {
        let (at, title, id) = (after.map(|a| a.at), after.map(|a| a.sort_title.clone()), after.map(|a| a.id));
        let rows = match order {
            CollectionOrder::Title => {
                sqlx::query_as!(
                    CollectionRow,
                    r#"SELECT c.id AS "id!: Uuid", c.library_id AS "library_id!: Uuid", c.builtin, c.title, c.sort_title, c.renamed AS "renamed!: bool", c.summary, c.kind, c.rule, c.sort, c.poster,
                              c.home_position, c.library_position, c.kept_by AS "kept_by?: Uuid", c.kept_by_name,
                              c.created, c.updated, c.seq
                       FROM collections c
                       WHERE c.library_id = ?1 AND (?3 IS NULL OR (c.sort_title, c.id) > (?2, ?3))
                       ORDER BY c.sort_title, c.id"#,
                    library,
                    title,
                    id
                )
                .fetch_all(self.db.read())
                .await?
            }
            CollectionOrder::Added => {
                sqlx::query_as!(
                    CollectionRow,
                    r#"SELECT c.id AS "id!: Uuid", c.library_id AS "library_id!: Uuid", c.builtin, c.title, c.sort_title, c.renamed AS "renamed!: bool", c.summary, c.kind, c.rule, c.sort, c.poster,
                              c.home_position, c.library_position, c.kept_by AS "kept_by?: Uuid", c.kept_by_name,
                              c.created, c.updated, c.seq
                       FROM collections c
                       WHERE c.library_id = ?1
                         AND (?4 IS NULL OR c.created < ?2 OR (c.created = ?2 AND (c.sort_title, c.id) > (?3, ?4)))
                       ORDER BY c.created DESC, c.sort_title, c.id"#,
                    library,
                    at,
                    title,
                    id
                )
                .fetch_all(self.db.read())
                .await?
            }
            CollectionOrder::Updated => {
                sqlx::query_as!(
                    CollectionRow,
                    r#"SELECT c.id AS "id!: Uuid", c.library_id AS "library_id!: Uuid", c.builtin, c.title, c.sort_title, c.renamed AS "renamed!: bool", c.summary, c.kind, c.rule, c.sort, c.poster,
                              c.home_position, c.library_position, c.kept_by AS "kept_by?: Uuid", c.kept_by_name,
                              c.created, c.updated, c.seq
                       FROM collections c
                       WHERE c.library_id = ?1
                         AND (?4 IS NULL OR c.updated < ?2 OR (c.updated = ?2 AND (c.sort_title, c.id) > (?3, ?4)))
                       ORDER BY c.updated DESC, c.sort_title, c.id"#,
                    library,
                    at,
                    title,
                    id
                )
                .fetch_all(self.db.read())
                .await?
            }
        };
        Ok(rows.into_iter().map(Collection::from).collect())
    }

    /// The collections on Home, or on a library's home, in their order.
    pub async fn row_collections(&self, place: RowPlace) -> Result<Vec<Collection>, CatalogError> {
        let (home, library) = match place {
            RowPlace::Home => (true, None),
            RowPlace::Library(id) => (false, Some(id)),
        };
        let rows = sqlx::query_as!(
            CollectionRow,
            r#"SELECT c.id AS "id!: Uuid", c.library_id AS "library_id!: Uuid", c.builtin, c.title, c.sort_title, c.renamed AS "renamed!: bool", c.summary, c.kind, c.rule, c.sort, c.poster,
                      c.home_position, c.library_position, c.kept_by AS "kept_by?: Uuid", c.kept_by_name,
                      c.created, c.updated, c.seq
               FROM collections c
               WHERE CASE WHEN ?1 THEN c.home_position IS NOT NULL
                          ELSE c.library_id = ?2 AND c.library_position IS NOT NULL END
               ORDER BY CASE WHEN ?1 THEN c.home_position ELSE c.library_position END, c.id"#,
            home,
            library
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(Collection::from).collect())
    }

    /// Puts `collections` on Home, or on a library's home, in this order,
    /// taking off any others there. Each must be there (and, for a
    /// library's home, of that library). Whether every one was there.
    pub async fn set_rows(&self, place: RowPlace, collections: &[Uuid]) -> Result<bool, CatalogError> {
        if collections.len() > ROWS_AT_MOST {
            return Err(invalid("collections", "catalog.collections.tooManyRows"));
        }
        let mut seen = HashSet::new();
        if !collections.iter().all(|c| seen.insert(*c)) {
            return Err(invalid("collections", "catalog.collections.rowTwice"));
        }
        let mut tx = self.db.write().await?;
        let ids = crate::ids_json(collections);
        let library = match place {
            RowPlace::Home => None,
            RowPlace::Library(id) => Some(id),
        };
        // As they were, so arranging them as they are tells no one.
        let before = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM collections
               WHERE CASE WHEN ?1 IS NULL THEN home_position ELSE library_position END IS NOT NULL
                 AND (?1 IS NULL OR library_id = ?1)
               ORDER BY CASE WHEN ?1 IS NULL THEN home_position ELSE library_position END"#,
            library
        )
        .fetch_all(&mut *tx)
        .await?;
        let found = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM collections
               WHERE id IN (SELECT unhex(value) FROM json_each(?1)) AND (?2 IS NULL OR library_id = ?2)"#,
            ids,
            library
        )
        .fetch_one(&mut *tx)
        .await?;
        if usize::try_from(found).unwrap_or(0) != collections.len() {
            return Ok(false);
        }
        // Where a collection's row is changes nothing apps list, so its
        // change number stays (a Jellyfin app would read its library again).
        match place {
            RowPlace::Home => {
                sqlx::query!("UPDATE collections SET home_position = NULL WHERE home_position IS NOT NULL")
                    .execute(&mut *tx)
                    .await?;
            }
            RowPlace::Library(library) => {
                sqlx::query!(
                    "UPDATE collections SET library_position = NULL WHERE library_id = ?1 AND library_position IS NOT NULL",
                    library
                )
                .execute(&mut *tx)
                .await?;
            }
        }
        for (n, id) in collections.iter().enumerate() {
            let position = i64::try_from(n).unwrap_or(i64::MAX) + 1;
            if library.is_none() {
                sqlx::query!("UPDATE collections SET home_position = ?2 WHERE id = ?1", id, position)
                    .execute(&mut *tx)
                    .await?;
            } else {
                sqlx::query!("UPDATE collections SET library_position = ?2 WHERE id = ?1", id, position)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        self.rows_changed((before != collections).then_some(library));
        Ok(true)
    }

    /// Makes a collection, in no row. Its title, summary and works
    /// are checked; a smart one's rule must be checked first
    /// ([`Catalog::check_rule`]).
    pub async fn add_collection(&self, new: NewCollection) -> Result<Collection, CatalogError> {
        self.add_collection_to_rows(new, false, false).await
    }

    /// [`Self::add_collection`], put last on Home's rows, its library's
    /// home's or both: made only if there's room on each it's to go on.
    pub async fn add_collection_to_rows(
        &self,
        new: NewCollection,
        on_home: bool,
        on_library_home: bool,
    ) -> Result<Collection, CatalogError> {
        if new.works.len() > CHANGED_AT_MOST {
            return Err(invalid("works", "catalog.collections.tooManyWorks"));
        }
        let mut tx = self.db.write().await?;
        let id = self.insert_collection(&mut tx, &new).await?;
        if new.rule.is_none() && new.builtin.is_none() {
            add_works(&mut tx, id, new.library, &new.works, false).await?;
        }
        place_row(&mut tx, RowPlace::Home, id, on_home.then_some(true)).await?;
        place_row(&mut tx, RowPlace::Library(new.library), id, on_library_home.then_some(true)).await?;
        tx.commit().await?;
        self.rows_changed(on_home.then_some(None));
        self.rows_changed(on_library_home.then_some(Some(new.library)));
        self.collection(id).await?.ok_or(CatalogError::Db(sqlx::Error::RowNotFound))
    }

    /// Puts a new collection in, in no row and with none of its works. Its
    /// title and summary are checked.
    pub(crate) async fn insert_collection(&self, tx: &mut Tx, new: &NewCollection) -> Result<Uuid, CatalogError> {
        let title = clean_title(&new.title, "title")?;
        let summary = clean_summary(new.summary.as_deref())?;
        if new.builtin.as_deref().is_some_and(|b| !BUILT_IN.contains(&b)) {
            return Err(invalid("builtin", "catalog.collections.noSuchBuiltIn"));
        }
        let now = self.context.now_ms();
        let Some(library_kind) = sqlx::query_scalar!("SELECT kind FROM libraries WHERE id = ?1", new.library)
            .fetch_optional(&mut **tx)
            .await?
        else {
            return Err(invalid("library", "catalog.collections.noSuchLibrary"));
        };
        let count =
            sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!: i64" FROM collections WHERE library_id = ?1"#, new.library)
                .fetch_one(&mut **tx)
                .await?;
        if usize::try_from(count).unwrap_or(usize::MAX) >= COLLECTIONS_AT_MOST {
            return Err(invalid("library", "catalog.collections.tooManyCollections"));
        }
        let mut rule = new.rule.clone();
        let mut renamed = true;
        if let Some(builtin) = new.builtin.as_deref() {
            let Some(kind) = top_kind(&library_kind) else {
                return Err(invalid("builtin", "catalog.collections.noSuchBuiltIn"));
            };
            let taken = sqlx::query_scalar!(
                r#"SELECT EXISTS (SELECT 1 FROM collections WHERE library_id = ?1 AND builtin = ?2) AS "t!: bool""#,
                new.library,
                builtin
            )
            .fetch_one(&mut **tx)
            .await?;
            if taken {
                return Err(invalid("builtin", "catalog.collections.builtInThere"));
            }
            rule = Some(built_in_rule(builtin, kind));
            renamed = title != built_in_title(builtin);
        }
        if let Some(rule) = &rule {
            kind_fits(&library_kind, rule)?;
            names_lists(tx, rule, None).await?;
        }
        let id = self.context.new_id();
        let seq = next_seq(tx).await?;
        let kind = if rule.is_some() { "smart" } else { "manual" };
        let rule_json = rule.as_ref().map(|r| r.to_json().to_string());
        let sort_title = crate::sort_title(&title);
        let (kept_by, kept_by_name) = new.kept_by.clone().map_or((None, None), |(id, name)| (Some(id), Some(name)));
        sqlx::query!(
            "INSERT INTO collections (id, library_id, builtin, title, sort_title, summary, kind, rule, sort,
                                      renamed, kept_by, kept_by_name, created, updated, seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'custom', ?9, ?10, ?11, ?12, ?12, ?13)",
            id,
            new.library,
            new.builtin,
            title,
            sort_title,
            summary,
            kind,
            rule_json,
            renamed,
            kept_by,
            kept_by_name,
            now,
            seq
        )
        .execute(&mut **tx)
        .await?;
        search_name(tx, id, &title).await?;
        Ok(id)
    }

    /// Changes a collection, all of it or, when any of it is refused, none:
    /// `None` if there's no such collection.
    pub async fn change_collection(
        &self,
        id: Uuid,
        change: CollectionChange,
    ) -> Result<Option<Collection>, CatalogError> {
        let title = change.title.as_deref().map(|t| clean_title(t, "title")).transpose()?;
        let summary = change.summary.as_ref().map(|s| clean_summary(s.as_deref())).transpose()?;
        if change.sort.as_deref().is_some_and(|s| !COLLECTION_SORTS.contains(&s)) {
            return Err(invalid("sort", "catalog.collections.noSuchSort"));
        }
        let (by, access) = change.by.unwrap_or_default();
        let made_manual = matches!(change.rule, Some(None));
        let Some(mut before) = self.collection(id).await? else { return Ok(None) };
        let mut found_again = 0;
        let (mut tx, kept) = loop {
            // Made manual, it would hold nothing, and its rule be lost.
            if made_manual && before.unreadable() {
                return Err(CatalogError::RuleUnreadable);
            }
            // What a smart one found, for one made manual: as the profile
            // making it so sees it (its own data, for a rule about the
            // person looking), and refused if it's more than a collection
            // holds.
            let mut kept: Vec<Uuid> = match &before.rule {
                Some(rule) if made_manual => {
                    let at_most = u32::try_from(CHANGED_AT_MOST).unwrap_or(u32::MAX);
                    let scope = RuleScope::Library(before.library);
                    // Kept in the order it was shown in.
                    let order = sort_order(&before.sort);
                    let found = self.evaluate_rule_in(&access, by, rule, scope, order, 0, at_most).await?;
                    if found.total > i64::from(at_most) {
                        return Err(invalid("rule", "catalog.collections.tooManyToKeep"));
                    }
                    found.items.into_iter().map(|w| w.id).collect()
                }
                _ => Vec::new(),
            };
            let mut tx = self.db.write().await?;
            // As it is now, with the write held: what's compared is what's
            // written over. What it found is found again should its rule or
            // order have changed meanwhile.
            let Some(now) = self.collection(id).await? else { return Ok(None) };
            let same = (now.kind, &now.rule, &now.sort) == (before.kind, &before.rule, &before.sort);
            before = now;
            if !made_manual {
                break (tx, kept);
            }
            if same {
                let found = kept.len();
                let there = in_library(&mut tx, before.library, &kept).await?;
                kept.retain(|w| there.contains(w));
                // One gone may be here as another by now (merged into its
                // duplicate): found again, and left out only when titles go
                // each time.
                if found_again == FOUND_AGAIN_AT_MOST || kept.len() == found {
                    break (tx, kept);
                }
                found_again += 1;
            }
        };
        let now = self.context.now_ms();
        // What a row shows changes: its title, its works or their order.
        let shown = title.as_ref().is_some_and(|t| *t != before.title)
            || change.sort.as_ref().is_some_and(|s| *s != before.sort)
            || match &change.rule {
                Some(Some(rule)) => before.rule.as_ref() != Some(rule),
                Some(None) => before.kind == CollectionKind::Smart,
                None => false,
            };
        // Only what changes counts for "Recently updated", and takes a
        // change number (apps are told of it): not a pin, or a save with
        // nothing new. The tool that keeps it takes a number, as when a
        // tool's works take it over.
        let changed = shown || summary.as_ref().is_some_and(|s| *s != before.summary);
        let kept_by_changed = change.kept_by.as_ref().is_some_and(|(token, _)| before.kept_by != Some(*token));
        let seq = if changed || kept_by_changed { Some(next_seq(&mut tx).await?) } else { None };
        if let Some(title) = &title {
            let sort_title = crate::sort_title(title);
            sqlx::query!(
                "UPDATE collections SET title = ?2, sort_title = ?3,
                                        renamed = renamed OR builtin IS NULL OR title != ?2 OR renamed
                 WHERE id = ?1",
                id,
                title,
                sort_title
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query!("DELETE FROM search_names WHERE kind = 'collection' AND id = ?1", id)
                .execute(&mut *tx)
                .await?;
            search_name(&mut tx, id, title).await?;
        }
        if let Some(summary) = summary {
            sqlx::query!("UPDATE collections SET summary = ?2 WHERE id = ?1", id, summary).execute(&mut *tx).await?;
        }
        if let Some(sort) = &change.sort {
            sqlx::query!("UPDATE collections SET sort = ?2 WHERE id = ?1", id, sort).execute(&mut *tx).await?;
        }
        match &change.rule {
            Some(Some(rule)) => {
                if before.kind == CollectionKind::Manual
                    && let Some(refused) = in_use(naming(&mut tx, id).await?, &access, by)
                {
                    return Err(refused);
                }
                set_rule(&mut tx, id, before.library, rule).await?;
            }
            Some(None) if before.kind == CollectionKind::Smart => {
                // In the order they were found, unless another is asked for.
                let sort = change.sort.as_deref().unwrap_or("custom");
                sqlx::query!("UPDATE collections SET kind = 'manual', rule = NULL, sort = ?2 WHERE id = ?1", id, sort)
                    .execute(&mut *tx)
                    .await?;
                insert_works(&mut tx, id, &kept).await?;
            }
            _ => {}
        }
        if let Some((token, name)) = &change.kept_by {
            sqlx::query!("UPDATE collections SET kept_by = ?2, kept_by_name = ?3 WHERE id = ?1", id, token, name)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query!(
            "UPDATE collections SET seq = IFNULL(?2, seq), updated = CASE WHEN ?4 THEN ?3 ELSE updated END WHERE id = ?1",
            id,
            seq,
            now,
            changed
        )
        .execute(&mut *tx)
        .await?;
        let home_changed = place_row(&mut tx, RowPlace::Home, id, change.on_home).await?;
        let library_changed = place_row(&mut tx, RowPlace::Library(before.library), id, change.on_library_home).await?;
        let row_shown = shown && row_of(&mut tx, id).await?.is_some();
        tx.commit().await?;
        self.rows_changed(home_changed.then_some(None));
        self.rows_changed((library_changed || row_shown).then_some(Some(before.library)));
        self.collection(id).await
    }

    /// Deletes a collection; its works stay. Whether it was there.
    pub async fn remove_collection(&self, id: Uuid) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        let row = row_of(&mut tx, id).await?;
        let removed = delete_collection(&mut tx, id).await?;
        tx.commit().await?;
        self.rows_changed(row.map(Some));
        Ok(removed)
    }

    /// Adds `works` to a manual collection, at its end, in order: those in
    /// it already stay where they are. Each must be a movie, show or
    /// episode in the collection's library. `None` if there's no such
    /// collection; refused for a smart one. How many were
    /// added.
    pub async fn add_to_collection(
        &self,
        id: Uuid,
        works: &[Uuid],
        kept_by: Option<(Uuid, String)>,
    ) -> Result<Option<usize>, CatalogError> {
        if works.len() > CHANGED_AT_MOST {
            return Err(invalid("works", "catalog.collections.tooManyWorks"));
        }
        let mut tx = self.db.write().await?;
        let Some(row) =
            sqlx::query!(r#"SELECT library_id AS "library!: Uuid", kind FROM collections WHERE id = ?1"#, id)
                .fetch_optional(&mut *tx)
                .await?
        else {
            return Ok(None);
        };
        if row.kind != "manual" {
            return Err(invalid("works", "catalog.collections.notManual"));
        }
        let added = add_works(&mut tx, id, row.library, works, false).await?.added;
        // A tool taking it over is a change (its seq moves), but only a
        // change to its works counts for "Recently updated".
        let mut taken_over = false;
        if let Some((token, name)) = kept_by {
            taken_over = sqlx::query!(
                "UPDATE collections SET kept_by = ?2, kept_by_name = ?3
                 WHERE id = ?1 AND (kept_by IS NOT ?2 OR kept_by_name IS NOT ?3)",
                id,
                token,
                name
            )
            .execute(&mut *tx)
            .await?
            .rows_affected()
                > 0;
        }
        if added > 0 || taken_over {
            let seq = next_seq(&mut tx).await?;
            let now = self.context.now_ms();
            let changed = added > 0;
            sqlx::query!(
                "UPDATE collections SET seq = ?2, updated = CASE WHEN ?4 THEN ?3 ELSE updated END WHERE id = ?1",
                id,
                seq,
                now,
                changed
            )
            .execute(&mut *tx)
            .await?;
        }
        let row = if added > 0 { row_of(&mut tx, id).await? } else { None };
        tx.commit().await?;
        self.rows_changed(row.map(Some));
        Ok(Some(added))
    }

    /// Takes `works` out of a manual collection. `None` if there's no such
    /// collection; refused for a smart one. How many were
    /// taken out.
    pub async fn remove_from_collection(
        &self,
        id: Uuid,
        works: &[Uuid],
        kept_by: Option<(Uuid, String)>,
    ) -> Result<Option<usize>, CatalogError> {
        if works.len() > CHANGED_AT_MOST {
            return Err(invalid("works", "catalog.collections.tooManyWorks"));
        }
        let mut tx = self.db.write().await?;
        let Some(kind) =
            sqlx::query_scalar!("SELECT kind FROM collections WHERE id = ?1", id).fetch_optional(&mut *tx).await?
        else {
            return Ok(None);
        };
        if kind != "manual" {
            return Err(invalid("works", "catalog.collections.notManual"));
        }
        let ids = crate::ids_json(works);
        let removed = sqlx::query!(
            "DELETE FROM collection_works WHERE collection_id = ?1 AND work_id IN (SELECT unhex(value) FROM json_each(?2))",
            id,
            ids
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        // A tool taking it over is a change (its seq moves), but only a
        // change to its works counts for "Recently updated".
        let mut taken_over = false;
        if let Some((token, name)) = kept_by {
            taken_over = sqlx::query!(
                "UPDATE collections SET kept_by = ?2, kept_by_name = ?3
                 WHERE id = ?1 AND (kept_by IS NOT ?2 OR kept_by_name IS NOT ?3)",
                id,
                token,
                name
            )
            .execute(&mut *tx)
            .await?
            .rows_affected()
                > 0;
        }
        if removed > 0 || taken_over {
            let seq = next_seq(&mut tx).await?;
            let now = self.context.now_ms();
            let changed = removed > 0;
            sqlx::query!(
                "UPDATE collections SET seq = ?2, updated = CASE WHEN ?4 THEN ?3 ELSE updated END WHERE id = ?1",
                id,
                seq,
                now,
                changed
            )
            .execute(&mut *tx)
            .await?;
        }
        let row = if removed > 0 { row_of(&mut tx, id).await? } else { None };
        tx.commit().await?;
        self.rows_changed(row.map(Some));
        Ok(Some(usize::try_from(removed).unwrap_or(usize::MAX)))
    }

    /// Moves `work` to `index` (from 0) in a manual collection's own order,
    /// which becomes the order it's listed in. `None` if there's no such
    /// collection, or the work isn't in it. One listed in another order (by
    /// title, say) takes the order it's listed in as its own first, so the
    /// move is from what was shown; until a move, its order is left as is.
    /// Whether its order changed (a work dropped where it was, in its own
    /// order already, changes nothing, and takes no change number).
    pub async fn move_in_collection(&self, id: Uuid, work: Uuid, to: MoveTo) -> Result<Option<bool>, CatalogError> {
        let mut tx = self.db.write().await?;
        let Some(found) =
            sqlx::query!("SELECT kind, sort FROM collections WHERE id = ?1", id).fetch_optional(&mut *tx).await?
        else {
            return Ok(None);
        };
        if found.kind != "manual" {
            return Err(invalid("works", "catalog.collections.notManual"));
        }
        // As `fixed_works` orders them, for every work in it.
        let mut order = sqlx::query_scalar!(
            r#"WITH held AS (
                 SELECT w.id, cw.position, lower(w.sort_title) AS title,
                        COALESCE(w.date, CAST(w.year AS TEXT)) AS released,
                        (SELECT MAX(v.added) FROM library_works v JOIN collections c ON c.id = cw.collection_id
                         WHERE v.work_id = w.id AND v.library_id = c.library_id) AS added
                 FROM collection_works cw JOIN works w ON w.id = cw.work_id
                 WHERE cw.collection_id = ?1
               )
               SELECT id AS "w!: Uuid" FROM held
               ORDER BY CASE ?2 WHEN 'title' THEN title WHEN 'release' THEN released IS NULL
                                WHEN 'added' THEN added IS NULL ELSE 0 END,
                        CASE ?2 WHEN 'release' THEN IFNULL(released, '') WHEN 'added' THEN -IFNULL(added, 0)
                                ELSE 0 END,
                        position, title, id"#,
            id,
            found.sort
        )
        .fetch_all(&mut *tx)
        .await?;
        let Some(at) = order.iter().position(|w| *w == work) else { return Ok(None) };
        order.remove(at);
        let Some(to) = to.place(&order, at, work) else { return Ok(None) };
        // Its order changes if the work moved, or if it listed in another.
        let changed = to != at;
        if !changed && found.sort == "custom" {
            return Ok(Some(false));
        }
        order.insert(to, work);
        for (n, w) in order.iter().enumerate() {
            let position = n as f64 + 1.0;
            sqlx::query!(
                "UPDATE collection_works SET position = ?3 WHERE collection_id = ?1 AND work_id = ?2",
                id,
                w,
                position
            )
            .execute(&mut *tx)
            .await?;
        }
        let seq = next_seq(&mut tx).await?;
        let now = self.context.now_ms();
        sqlx::query!(
            "UPDATE collections SET sort = 'custom', seq = ?2,
                                    updated = CASE WHEN ?4 OR sort != 'custom' THEN ?3 ELSE updated END
             WHERE id = ?1",
            id,
            seq,
            now,
            changed
        )
        .execute(&mut *tx)
        .await?;
        let row = row_of(&mut tx, id).await?;
        tx.commit().await?;
        self.rows_changed(row.map(Some));
        Ok(Some(true))
    }

    /// Each change to rows from now on, however it was made
    /// (catalog.md#rows-and-changes): `Some(library)` when a collection on
    /// Home or that library's home changed (its works, their order, its
    /// title or rule; or it went), or that library's rows were arranged;
    /// `None` when Home's were.
    pub fn rows_changes(&self) -> tokio::sync::broadcast::Receiver<Option<Uuid>> {
        self.rows.subscribe()
    }

    /// Tells of rows changed, when `rows` names some: [`Catalog::rows_changes`].
    pub(crate) fn rows_changed(&self, rows: Option<Option<Uuid>>) {
        if let Some(rows) = rows {
            // No one listening (a tool, a test) is nothing to tell.
            let _ = self.rows.send(rows);
        }
    }

    /// The works of a collection that `access` sees, in its order, for
    /// `profile`: a page of them, `offset` on, at most `limit`, and how
    /// many in all. `sort` lists it in another order than its own
    /// (`release`, `title`, `added`).
    pub async fn collection_works(
        &self,
        access: &Access,
        profile: Uuid,
        collection: &Collection,
        sort: Option<&str>,
        offset: u32,
        limit: u32,
    ) -> Result<(Vec<Uuid>, i64), CatalogError> {
        let (works, total) = self.placed_works(access, profile, collection, sort, offset, limit).await?;
        Ok((ids_of(works), total))
    }

    /// [`Self::collection_works`], each with its place in that order.
    async fn placed_works(
        &self,
        access: &Access,
        profile: Uuid,
        collection: &Collection,
        sort: Option<&str>,
        offset: u32,
        limit: u32,
    ) -> Result<(Vec<RowWork>, i64), CatalogError> {
        if let Some(rule) = &collection.rule {
            // The order asked, else the collection's own, else the rule's.
            let order = sort_order(sort.unwrap_or(&collection.sort));
            let scope = RuleScope::Library(collection.library);
            let RuleFound { items, total } =
                self.evaluate_rule_in(access, profile, rule, scope, order, offset, limit).await?;
            let works = items
                .into_iter()
                .map(|Queried { id, key, sort_title, .. }| RowWork {
                    id,
                    place: Some(WorksAfter { key, sort_title, id }),
                })
                .collect();
            return Ok((works, total));
        }
        let works =
            self.fixed_works(access, collection.id, collection.library, sort.unwrap_or(&collection.sort)).await?;
        let total = i64::try_from(works.len()).unwrap_or(i64::MAX);
        let page = works
            .into_iter()
            .skip(usize::try_from(offset).unwrap_or(usize::MAX))
            .take(usize::try_from(limit).unwrap_or(usize::MAX))
            .map(|w| RowWork { id: w.id, place: None })
            .collect();
        Ok((page, total))
    }

    /// The works of a collection that `access` sees, for `profile`, a page
    /// at a time by keyset (api.md#listings): at most `limit` after
    /// `after`, in its order or `sort`'s. `None` when `after` is a place
    /// in another kind of collection (a smart one's in a manual one).
    pub async fn collection_works_after(
        &self,
        access: &Access,
        profile: Uuid,
        collection: &Collection,
        sort: Option<&str>,
        after: Option<&CollectionPlace>,
        limit: u32,
    ) -> Result<Option<CollectionWorks>, CatalogError> {
        let wanted = usize::try_from(limit).unwrap_or(usize::MAX);
        if sort.is_none()
            && let Some(page) = self.kept_page(access, profile, collection, after, wanted).await
        {
            return Ok(Some(page));
        }
        if let Some(rule) = &collection.rule {
            let after = match after {
                None => None,
                Some(CollectionPlace::Rule(place)) => Some(place),
                Some(CollectionPlace::Fixed { .. }) => return Ok(None),
            };
            let order = sort_order(sort.unwrap_or(&collection.sort));
            let scope = RuleScope::Library(collection.library);
            let page = self.evaluate_rule_after(access, profile, rule, scope, order, after, limit, u32::MAX).await?;
            return Ok(Some(CollectionWorks {
                items: page.items.into_iter().map(|w| w.id).collect(),
                total: page.total,
                next: page.next.map(CollectionPlace::Rule),
            }));
        }
        let works =
            self.fixed_works(access, collection.id, collection.library, sort.unwrap_or(&collection.sort)).await?;
        let total = i64::try_from(works.len()).unwrap_or(i64::MAX);
        let start = match after {
            None => 0,
            Some(CollectionPlace::Rule(_)) => return Ok(None),
            // After the work shown last, where it is now; one taken out
            // meanwhile, after where it was.
            Some(CollectionPlace::Fixed { keys, position, id }) => match works.iter().position(|w| w.id == *id) {
                Some(at) => at + 1,
                None => FixedWork::at(keys, *position, *id)
                    .map_or(0, |place| works.iter().position(|w| w.compare(&place).is_gt()).unwrap_or(works.len())),
            },
        };
        let page: Vec<&FixedWork> = works.iter().skip(start).take(wanted.saturating_add(1)).collect();
        let next = (page.len() > wanted).then(|| page.get(wanted.saturating_sub(1)).map(|w| w.place())).flatten();
        Ok(Some(CollectionWorks { items: page.into_iter().take(wanted).map(|w| w.id).collect(), total, next }))
    }

    /// A manual collection's works that `access` sees in its library, in
    /// `sort`'s order, each with what it's sorted by.
    pub(crate) async fn fixed_works(
        &self,
        access: &Access,
        collection: Uuid,
        library: Uuid,
        sort: &str,
    ) -> Result<Vec<FixedWork>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query!(
            r#"WITH held AS (
                 SELECT w.id, cw.position, lower(w.sort_title) AS title, COALESCE(w.date, CAST(w.year AS TEXT)) AS released,
                        (SELECT MAX(v.added) FROM library_works v WHERE v.work_id = w.id AND v.library_id = ?5) AS added
                 FROM collection_works cw JOIN works w ON w.id = cw.work_id
                 WHERE cw.collection_id = ?1
                   AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND v.library_id = ?5
                               AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                   AND (?3 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?3, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?3, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               ), keyed AS (
                 -- Each order as two keys, both ascending, never NULL: by title; by release, those
                 -- without a date last; by when it was added, the latest first.
                 SELECT id, position, title,
                        CASE ?4 WHEN 'title' THEN title WHEN 'release' THEN released IS NULL
                                WHEN 'added' THEN added IS NULL ELSE 0 END AS a,
                        CASE ?4 WHEN 'release' THEN IFNULL(released, '') WHEN 'added' THEN -IFNULL(added, 0)
                                ELSE 0 END AS b
                 FROM held
               )
               SELECT id AS "id!: Uuid", a AS "a!: SortKey", b AS "b!: SortKey", position AS "position!: f64",
                      title AS "title!: String"
               FROM keyed ORDER BY a, b, position, title, id"#,
            collection,
            libraries,
            rules,
            sort,
            library
        )
        .fetch_all(self.db.read())
        .await?;
        let mut works: Vec<FixedWork> = rows
            .into_iter()
            .map(|r| FixedWork { id: r.id, keys: [r.a, r.b], position: r.position, title: r.title })
            .collect();
        if sort == "added" {
            let ids: Vec<Uuid> = works.iter().map(|w| w.id).collect();
            let seen = self.shows_arrived(access, &ids, Some(&[library])).await?;
            for work in &mut works {
                if let Some(added) = seen.get(&work.id) {
                    work.arrived(*added);
                }
            }
            works.sort_unstable_by(FixedWork::compare);
        }
        Ok(works)
    }

    /// The collections named that are manual ones, in
    /// `library` when it's given, of libraries `access` sees.
    pub(crate) async fn fixed_collections(
        &self,
        access: &Access,
        ids: &[Uuid],
        library: Option<Uuid>,
    ) -> Result<Vec<Uuid>, CatalogError> {
        let wanted = crate::ids_json(ids);
        let libraries = access.libraries_json();
        Ok(sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM collections
               WHERE id IN (SELECT unhex(value) FROM json_each(?1)) AND kind = 'manual'
                 AND (?2 IS NULL OR library_id = ?2)
                 AND (?3 IS NULL OR library_id IN (SELECT unhex(value) FROM json_each(?3)))"#,
            wanted,
            library,
            libraries
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// The manual collections that hold `work` in
    /// libraries `access` sees, by title.
    pub async fn collections_of_work(&self, access: &Access, work: Uuid) -> Result<Vec<Uuid>, CatalogError> {
        let libraries = access.libraries_json();
        Ok(sqlx::query_scalar!(
            r#"SELECT c.id AS "id!: Uuid" FROM collection_works cw JOIN collections c ON c.id = cw.collection_id
               WHERE cw.work_id = ?1 AND (?2 IS NULL OR c.library_id IN (SELECT unhex(value) FROM json_each(?2)))
                 AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = ?1 AND v.library_id = c.library_id)
               ORDER BY c.sort_title, c.id"#,
            work,
            libraries
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// Whether `collection`, holding `count` works for `profile` through
    /// `access`, is shown to it (catalog.md#collections-and-playlists):
    /// always to an `admin`, who manages them, in Bosh's own API and the
    /// Jellyfin-compatible one alike; to anyone else when it holds
    /// something, or when only its conditions about the person looking
    /// empty it ([`Self::listed_when_empty`]).
    pub async fn collection_shown(
        &self,
        access: &Access,
        profile: Uuid,
        collection: &Collection,
        count: i64,
        admin: bool,
    ) -> Result<bool, CatalogError> {
        Ok(admin || count > 0 || self.listed_when_empty(access, profile, collection).await?)
    }

    /// Whether `collection` is shown to `profile`, not an administrator's,
    /// through `access`: in a library it sees, and [`Self::collection_shown`]
    /// for what it holds there.
    pub async fn collection_shown_to(
        &self,
        access: &Access,
        profile: Uuid,
        collection: &Collection,
    ) -> Result<bool, CatalogError> {
        if !access.sees_library(collection.library) {
            return Ok(false);
        }
        let (_, count) = self.collection_works(access, profile, collection, None, 0, 1).await?;
        self.collection_shown(access, profile, collection, count, false).await
    }

    /// Whether a collection that holds nothing for `profile` is still
    /// listed for it (catalog.md#collections-and-playlists): a smart one
    /// whose conditions about the person looking leave it empty, when its
    /// rule would find something through `access` were they all met. One
    /// that `profile`'s limits leave empty isn't.
    pub async fn listed_when_empty(
        &self,
        access: &Access,
        profile: Uuid,
        collection: &Collection,
    ) -> Result<bool, CatalogError> {
        let Some(rule) = collection.rule.as_ref().filter(|r| r.for_the_viewer()) else { return Ok(false) };
        self.finds_for_anyone(access, profile, rule, collection.library).await
    }

    /// How many works each of `collections` holds for `profile`, as
    /// `access` sees them, and its first `first` works in its order.
    pub async fn collection_counts(
        &self,
        access: &Access,
        profile: Uuid,
        collections: &[Collection],
        first: u32,
    ) -> Result<HashMap<Uuid, (i64, Vec<Uuid>)>, CatalogError> {
        let found = self.first_works(access, profile, collections, first).await?;
        Ok(found.into_iter().map(|(id, (works, total))| (id, (total, ids_of(works)))).collect())
    }

    /// [`Self::collection_counts`] of those of `collections` shown to
    /// `profile`, not an administrator's, as [`Self::collection_shown`]
    /// says of each, worked out together.
    pub(crate) async fn shown_counts(
        &self,
        access: &Access,
        profile: Uuid,
        collections: &[Collection],
        first: u32,
    ) -> Result<HashMap<Uuid, (i64, Vec<Uuid>)>, CatalogError> {
        let seen = seen_by(collections);
        let each: Vec<_> = collections.iter().map(|c| self.shown_count(access, profile, c, first, &seen)).collect();
        let found: Vec<Option<_>> =
            futures_util::stream::iter(each).buffer_unordered(READ_AT_ONCE).try_collect().await?;
        Ok(found.into_iter().flatten().collect())
    }

    /// Whether any of `collections`, all in libraries `access` sees, is
    /// shown to `profile`, not an administrator's, as
    /// [`Self::collection_shown`] says of each: stopping at one that is.
    pub async fn any_collection_shown(
        &self,
        access: &Access,
        profile: Uuid,
        collections: &[Collection],
    ) -> Result<bool, CatalogError> {
        let seen = seen_by(collections);
        let mut each = collections.iter().map(|c| self.shown_count(access, profile, c, 1, &seen));
        // Most often the first is. Past it, several are read at once.
        let Some(first) = each.next() else { return Ok(false) };
        if first.await?.is_some() {
            return Ok(true);
        }
        let rest: Vec<_> = each.collect();
        let mut rest = futures_util::stream::iter(rest).buffer_unordered(READ_AT_ONCE);
        while let Some(count) = rest.try_next().await? {
            if count.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// One of [`Self::shown_counts`], by its collection's id; `None` for
    /// one that isn't shown.
    async fn shown_count(
        &self,
        access: &Access,
        profile: Uuid,
        collection: &Collection,
        first: u32,
        seen: &SeenWorks<'_>,
    ) -> Result<Option<(Uuid, (i64, Vec<Uuid>))>, CatalogError> {
        let viewer = collection.rule.as_ref().filter(|rule| rule.for_the_viewer());
        let seen = viewer.and_then(|rule| seen.get(&(collection.library, rule.kind.as_str())));
        let (works, total, shown) = if let (Some(rule), Some(seen)) = (viewer, seen) {
            let order = sort_order(&collection.sort);
            let (found, shown) =
                self.evaluate_to_list(access, profile, rule, collection.library, order, first, seen).await?;
            (found.items.into_iter().map(|w| w.id).collect(), found.total, shown)
        } else {
            let (works, total) = self.collection_works(access, profile, collection, None, 0, first).await?;
            (works, total, total > 0)
        };
        Ok(shown.then_some((collection.id, (total, works))))
    }

    /// Each of `collections`' first `first` works for a row, in its order,
    /// as `access` sees them for `profile`: by collection.
    pub async fn row_works(
        &self,
        access: &Access,
        profile: Uuid,
        collections: &[Collection],
        first: u32,
    ) -> Result<HashMap<Uuid, Vec<RowWork>>, CatalogError> {
        let top = built_in_rule("top_unwatched", "movie");
        let rules = &std::sync::LazyLock::new(|| access.rules_json());
        let each: Vec<_> = collections
            .iter()
            .map(|collection| {
                let unwatched = collection.rule.as_ref() == Some(&top) && sort_order(&collection.sort).is_none();
                async move {
                    let works = if unwatched {
                        self.top_unwatched_movies(access, rules.as_deref(), profile, collection.library, first).await?
                    } else {
                        self.placed_works(access, profile, collection, None, 0, first).await?.0
                    };
                    Ok((collection.id, works))
                }
            })
            .collect();
        futures_util::stream::iter(each).buffer_unordered(READ_AT_ONCE).try_collect().await
    }

    /// The movie rule for Top Unwatched, in its own order. The general
    /// evaluator reads votes and watch states across the catalog for each
    /// library. Start with just this library's movies and keep the same
    /// sort keys for merging rows. Shows need their episodes' watch states.
    async fn top_unwatched_movies(
        &self,
        access: &Access,
        rules: Option<&str>,
        profile: Uuid,
        library: Uuid,
        first: u32,
    ) -> Result<Vec<RowWork>, CatalogError> {
        if !access.sees_library(library) {
            return Ok(Vec::new());
        }
        let limit = i64::from(first.min(crate::QUERIED_AT_MOST));
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.sort_title, w.audience_rating AS "rating!: SortKey"
               FROM library_works v CROSS JOIN works w ON w.id = v.work_id
               WHERE v.library_id = ?1 AND w.kind = 'movie' AND w.audience_votes >= ?2
                 AND NOT EXISTS (SELECT 1 FROM work_states st WHERE st.profile_id = ?3 AND st.work_id = w.id AND st.watched = 1)
                 AND NOT EXISTS (SELECT 1 FROM progress p WHERE p.profile_id = ?3 AND p.work_id = w.id)
                 AND (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?4, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?4, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               ORDER BY w.audience_rating DESC, w.sort_title, w.id LIMIT ?5"#,
            library,
            TOP_RATED_VOTES,
            profile,
            rules,
            limit
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let place = WorksAfter { key: row.rating, sort_title: row.sort_title, id: row.id };
                RowWork { id: row.id, place: Some(place) }
            })
            .collect())
    }

    async fn first_works(
        &self,
        access: &Access,
        profile: Uuid,
        collections: &[Collection],
        first: u32,
    ) -> Result<HashMap<Uuid, (Vec<RowWork>, i64)>, CatalogError> {
        let each: Vec<_> = collections
            .iter()
            .map(|collection| async move {
                Ok((collection.id, self.placed_works(access, profile, collection, None, 0, first).await?))
            })
            .collect();
        futures_util::stream::iter(each).buffer_unordered(READ_AT_ONCE).try_collect().await
    }
}

/// Each library's works of a kind that an access sees, read when a
/// collection there first needs them.
type SeenWorks<'a> = HashMap<(Uuid, &'a str), OnceCell<HashSet<Uuid>>>;

fn seen_by(collections: &[Collection]) -> SeenWorks<'_> {
    let ruled = collections.iter().filter_map(|c| c.rule.as_ref().map(|rule| (c.library, rule.kind.as_str())));
    ruled.map(|of| (of, OnceCell::new())).collect()
}

fn ids_of(works: Vec<RowWork>) -> Vec<Uuid> {
    works.into_iter().map(|work| work.id).collect()
}

/// Several collections' `lists` of works, each in the order they share
/// ([`Collection::shared_order`]), merged into one, each work once: as a
/// listing sorts them (its key, none first ascending and last descending,
/// then its sort title and id), each by its place in its own collection,
/// and each list keeping its own order (a work without a place comes where
/// its list has it).
pub fn merge_in_order(lists: &[Vec<RowWork>], descending: bool) -> Vec<Uuid> {
    let before = |a: &WorksAfter, b: &WorksAfter| {
        let by_key = if descending { b.key.sql_cmp(&a.key) } else { a.key.sql_cmp(&b.key) };
        by_key.then_with(|| a.sort_title.cmp(&b.sort_title)).then_with(|| a.id.cmp(&b.id)).is_lt()
    };
    let mut at = vec![0; lists.len()];
    let mut seen = HashSet::new();
    let mut merged = Vec::new();
    loop {
        // The list whose next work comes first: one without a place at
        // once, else the first in order, the earlier list on a tie.
        let mut next: Option<(usize, &RowWork)> = None;
        for (n, list) in lists.iter().enumerate() {
            let Some(work) = list.get(at[n]) else { continue };
            let Some(place) = &work.place else {
                next = Some((n, work));
                break;
            };
            if next.and_then(|(_, best)| best.place.as_ref()).is_none_or(|best| before(place, best)) {
                next = Some((n, work));
            }
        }
        let Some((n, work)) = next else { break };
        at[n] += 1;
        if seen.insert(work.id) {
            merged.push(work.id);
        }
    }
    merged
}

/// Puts collection `id` last on `place`'s rows (`on`), or takes it off, in
/// the caller's transaction, so changes at once can't put more than
/// [`ROWS_AT_MOST`] there. Refused when the rows are full, on the field a
/// change names them by. Whether anything changed: one there already, or
/// not there, stays as it is, as each does with `on` none.
pub(crate) async fn place_row(tx: &mut Tx, place: RowPlace, id: Uuid, on: Option<bool>) -> Result<bool, CatalogError> {
    let Some(on) = on else { return Ok(false) };
    let library = match place {
        RowPlace::Home => None,
        RowPlace::Library(library) => Some(library),
    };
    let there = sqlx::query_scalar!(
        r#"SELECT CASE WHEN ?2 IS NULL THEN home_position ELSE library_position END IS NOT NULL AS "there!: bool"
           FROM collections WHERE id = ?1"#,
        id,
        library
    )
    .fetch_one(&mut **tx)
    .await?;
    if there == on {
        return Ok(false);
    }
    let (held, last) = match library {
        None => {
            let r = sqlx::query!(
                r#"SELECT COUNT(*) AS "n!: i64", IFNULL(MAX(home_position), 0) AS "last!: i64"
                   FROM collections WHERE home_position IS NOT NULL"#
            )
            .fetch_one(&mut **tx)
            .await?;
            (r.n, r.last)
        }
        Some(library) => {
            let r = sqlx::query!(
                r#"SELECT COUNT(*) AS "n!: i64", IFNULL(MAX(library_position), 0) AS "last!: i64"
                   FROM collections WHERE library_id = ?1 AND library_position IS NOT NULL"#,
                library
            )
            .fetch_one(&mut **tx)
            .await?;
            (r.n, r.last)
        }
    };
    if on && usize::try_from(held).unwrap_or(usize::MAX) >= ROWS_AT_MOST {
        let field = if library.is_none() { "on_home" } else { "on_library_home" };
        return Err(invalid(field, "catalog.collections.tooManyRows"));
    }
    let position = on.then_some(last + 1);
    if library.is_none() {
        sqlx::query!("UPDATE collections SET home_position = ?2 WHERE id = ?1", id, position)
            .execute(&mut **tx)
            .await?;
    } else {
        sqlx::query!("UPDATE collections SET library_position = ?2 WHERE id = ?1", id, position)
            .execute(&mut **tx)
            .await?;
    }
    Ok(true)
}

/// Those of `works` a collection of `library`'s may hold: the movies, shows
/// and episodes in it.
async fn in_library(tx: &mut Tx, library: Uuid, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
    let ids = crate::ids_json(works);
    let there = sqlx::query_scalar!(
        r#"SELECT w.id AS "id!: Uuid" FROM works w
           WHERE w.id IN (SELECT unhex(value) FROM json_each(?1)) AND w.kind IN ('movie', 'show', 'episode')
             AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND v.library_id = ?2)"#,
        ids,
        library
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(there.into_iter().collect())
}

/// Marks collection `id` changed now, for apps and "Recently updated".
pub(crate) async fn touch(tx: &mut Tx, id: Uuid, now: i64) -> Result<(), CatalogError> {
    let seq = next_seq(tx).await?;
    sqlx::query!("UPDATE collections SET seq = ?2, updated = ?3 WHERE id = ?1", id, seq, now)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Deletes collection `id`. Whether it was there.
pub(crate) async fn delete_collection(tx: &mut Tx, id: Uuid) -> Result<bool, CatalogError> {
    let removed = sqlx::query!("DELETE FROM collections WHERE id = ?1", id).execute(&mut **tx).await?.rows_affected();
    if removed > 0 {
        sqlx::query!("DELETE FROM search_names WHERE kind = 'collection' AND id = ?1", id).execute(&mut **tx).await?;
        next_seq(tx).await?;
    }
    Ok(removed > 0)
}

/// Whether `library_kind` libraries have works of `kind`, as a rule names
/// it.
pub(crate) fn holds(library_kind: &str, kind: &str) -> bool {
    top_kind(library_kind).is_some_and(|k| k == kind || (k == "show" && kind == "episode"))
}

/// Refuses a rule finding a kind of works `library_kind` libraries don't
/// have, where rules know what they do.
fn kind_fits(library_kind: &str, rule: &SmartRule) -> Result<(), CatalogError> {
    if top_kind(library_kind).is_some() && !holds(library_kind, &rule.kind) {
        return Err(CatalogError::Rule(Box::new(RuleProblem::at(&[], "kind", Text::new("catalog.rules.kindNotHere")))));
    }
    Ok(())
}

/// Gives collection `id`, of `library`, a rule, in place of its works.
/// Refused when the rule finds what the library doesn't hold or names what
/// isn't a list. Whether anything names `id` is the caller's to check
/// ([`naming`]): smart, it would leave that empty.
pub(crate) async fn set_rule(tx: &mut Tx, id: Uuid, library: Uuid, rule: &SmartRule) -> Result<(), CatalogError> {
    let library_kind =
        sqlx::query_scalar!("SELECT kind FROM libraries WHERE id = ?1", library).fetch_one(&mut **tx).await?;
    kind_fits(&library_kind, rule)?;
    names_lists(tx, rule, Some(id)).await?;
    let rule = rule.to_json().to_string();
    sqlx::query!("UPDATE collections SET kind = 'smart', rule = ?2 WHERE id = ?1", id, rule).execute(&mut **tx).await?;
    sqlx::query!("DELETE FROM collection_works WHERE collection_id = ?1", id).execute(&mut **tx).await?;
    Ok(())
}

/// What [`add_works`] did with the works it was given, each counted once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Added {
    /// Those it hadn't held.
    pub(crate) added: usize,
    /// Left out: not in its library, or not a kind it holds.
    pub(crate) left_out: usize,
    /// Left out: it holds as many as it can.
    pub(crate) no_room: usize,
}

/// Adds `works` to collection `id` at its end, in order, each once: those
/// of `library` that are movies, shows or episodes, as many as it may hold.
/// Another, or one too many, refuses them all, unless they're to be left
/// out.
pub(crate) async fn add_works(
    tx: &mut Tx,
    id: Uuid,
    library: Uuid,
    works: &[Uuid],
    leave_out: bool,
) -> Result<Added, CatalogError> {
    if works.is_empty() {
        return Ok(Added::default());
    }
    // One named twice takes one place.
    let mut seen = HashSet::new();
    let works: Vec<Uuid> = works.iter().copied().filter(|w| seen.insert(*w)).collect();
    let there = in_library(tx, library, &works).await?;
    let fit: Vec<Uuid> = works.iter().copied().filter(|w| !leave_out || there.contains(w)).collect();
    // Those in it already take no more room.
    let held: HashSet<Uuid> =
        sqlx::query_scalar!(r#"SELECT work_id AS "w!: Uuid" FROM collection_works WHERE collection_id = ?1"#, id)
            .fetch_all(&mut **tx)
            .await?
            .into_iter()
            .collect();
    let mut lacking: Vec<Uuid> = fit.iter().copied().filter(|w| !held.contains(w)).collect();
    let room = COLLECTION_WORKS_AT_MOST.saturating_sub(held.len());
    let no_room = lacking.len().saturating_sub(room);
    if no_room > 0 && !leave_out {
        return Err(invalid("works", "catalog.collections.tooManyWorks"));
    }
    if fit.iter().any(|w| !there.contains(w)) {
        return Err(invalid("works", "catalog.collections.notInLibrary"));
    }
    lacking.truncate(room);
    Ok(Added { added: insert_works(tx, id, &lacking).await?, left_out: works.len() - fit.len(), no_room })
}

/// [`add_works`], for works already checked.
async fn insert_works(tx: &mut Tx, id: Uuid, works: &[Uuid]) -> Result<usize, CatalogError> {
    let mut last = sqlx::query_scalar!(
        r#"SELECT CAST(IFNULL(MAX(position), 0) AS REAL) AS "p!: f64" FROM collection_works WHERE collection_id = ?1"#,
        id
    )
    .fetch_one(&mut **tx)
    .await?;
    let mut added = 0;
    for work in works {
        last += 1.0;
        added += sqlx::query!(
            "INSERT INTO collection_works (collection_id, work_id, position, source) VALUES (?1, ?2, ?3, 'owner')
             ON CONFLICT DO NOTHING",
            id,
            work,
            last
        )
        .execute(&mut **tx)
        .await?
        .rows_affected();
    }
    Ok(usize::try_from(added).unwrap_or(usize::MAX))
}

/// Keeps a collection's title for search.
pub(crate) async fn search_name(tx: &mut Tx, id: Uuid, title: &str) -> Result<(), CatalogError> {
    sqlx::query!("INSERT INTO search_names (kind, id, name) VALUES ('collection', ?1, ?2)", id, title)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// A collection's saved sort as a rule order (field, descending); `None`
/// keeps the rule's own.
fn sort_order(sort: &str) -> Option<(&'static str, bool)> {
    match sort {
        "release" => Some(("released", false)),
        "title" => Some(("title", false)),
        "added" => Some(("added", true)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_rules_read_as_written() {
        for builtin in BUILT_IN {
            let rule = built_in_rule(builtin, "movie");
            assert_eq!(rule.kind, "movie");
            assert_eq!(SmartRule::parse(&rule.to_json()).unwrap(), rule, "{builtin}");
        }
        assert!(built_in_rule("top_unwatched", "show").for_the_viewer());
        assert!(!built_in_rule("top_rated", "show").for_the_viewer());
    }
}
