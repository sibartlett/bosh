//! Collections (catalog.md#collections-and-playlists): a library's works
//! grouped by administrators (manual), by a rule (smart), or by a provider
//! (box sets from TMDB, kept by [`crate::box_sets`]); their categories; and
//! the rows they make on Home and on their library's home
//! (catalog.md#pinned-rows).
//!
//! A collection is its library's: a profile sees it where it sees that
//! library, holding only the works its limits let through. Each library of
//! movies or shows starts with four built-in smart collections in the
//! Highlights category (catalog.md#built-in-collections), made once, so
//! one an administrator deletes stays deleted until New collection makes
//! it again.

use std::collections::HashMap;

use serde_json::json;
use uuid::Uuid;

use crate::rules::{RuleFound, RuleScope, SmartRule};
use crate::{Access, Catalog, CatalogError, invalid, next_seq, now_ms};

/// A collection's or a category's title, in characters.
pub const TITLE_AT_MOST: usize = 200;
/// A collection's summary, in characters.
pub const SUMMARY_AT_MOST: usize = 4000;
/// Collections in one library.
pub const COLLECTIONS_AT_MOST: usize = 2000;
/// Categories in one library.
pub const CATEGORIES_AT_MOST: usize = 100;
/// Works in one manual collection.
pub const COLLECTION_WORKS_AT_MOST: usize = 10_000;
/// Works added or removed at once.
pub const CHANGED_AT_MOST: usize = 1000;
/// Rows on Home, or on a library's home.
pub const ROWS_AT_MOST: usize = 50;
/// The built-in collections, in the order they're made.
pub const BUILT_IN: &[&str] = &["recently_added", "recently_released", "top_rated", "top_unwatched"];
/// The orders a manual collection or a box set can have.
pub const COLLECTION_SORTS: &[&str] = &["custom", "release", "title", "added"];

/// A collection's category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub id: Uuid,
    pub library: Uuid,
    /// `highlights` or `box_sets` for the built-in ones, named in each
    /// profile's language; `None` for an administrator's.
    pub builtin: Option<String>,
    /// An administrator's category's title.
    pub title: Option<String>,
}

/// How a collection is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionKind {
    /// Works an administrator chose.
    Manual,
    /// Works a rule finds.
    Smart,
    /// A provider's box set: its works are the provider's.
    Provider,
}

impl CollectionKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Smart => "smart",
            Self::Provider => "provider",
        }
    }

    fn read(name: &str) -> Self {
        match name {
            "smart" => Self::Smart,
            "provider" => Self::Provider,
            _ => Self::Manual,
        }
    }
}

/// A collection, as it's kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Collection {
    pub id: Uuid,
    pub library: Uuid,
    pub category: Option<Uuid>,
    /// One of [`BUILT_IN`], for a built-in one.
    pub builtin: Option<String>,
    /// Its title: a built-in one's English one until it's renamed.
    pub title: String,
    /// Whether an administrator renamed it (a built-in one's title is
    /// translated until then).
    pub renamed: bool,
    pub summary: Option<String>,
    pub kind: CollectionKind,
    /// A smart one's rule.
    pub rule: Option<SmartRule>,
    /// A manual one's or a box set's order: one of [`COLLECTION_SORTS`].
    pub sort: String,
    /// Its own poster, as a blob reference, if one was chosen.
    pub poster: Option<String>,
    /// Its place among the rows on Home, and on its library's home.
    pub home_position: Option<i64>,
    pub library_position: Option<i64>,
    /// The tool's token that keeps it, and the token's name.
    pub kept_by: Option<Uuid>,
    pub kept_by_name: Option<String>,
    /// A box set's provider and its id there (`tmdb`, `10`).
    pub provider_id: Option<(String, String)>,
    pub created: i64,
    pub seq: i64,
}

impl Collection {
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
    pub category: Option<Uuid>,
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
    pub category: Option<Option<Uuid>>,
    /// A rule makes it smart; `Some(None)` makes a smart one manual,
    /// keeping what it found then.
    pub rule: Option<Option<SmartRule>>,
    pub sort: Option<String>,
    /// The tool that changed it, which keeps it from now on.
    pub kept_by: Option<(Uuid, String)>,
    /// The profile making the change: a smart one made manual keeps what
    /// its rule finds for it.
    pub by: Option<Uuid>,
}

/// Where a row of collections is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowPlace {
    Home,
    Library(Uuid),
}

/// The library kinds whose collections list these kinds of works first.
pub(crate) fn top_kind(library_kind: &str) -> Option<&'static str> {
    match library_kind {
        "movies" => Some("movie"),
        "shows" => Some("show"),
        _ => None,
    }
}

/// A built-in collection's rule, for a library listing `kind`.
pub fn built_in_rule(builtin: &str, kind: &str) -> SmartRule {
    let rule = match builtin {
        "recently_released" => json!({ "version": 1, "kind": kind,
            "match": { "all": [ { "field": "released", "op": "in_last", "values": [1], "unit": "years" } ] },
            "sort": { "by": "released", "descending": true } }),
        "top_rated" => json!({ "version": 1, "kind": kind,
            "match": { "all": [ { "field": "audience_votes", "op": "at_least", "values": [100] } ] },
            "sort": { "by": "audience_rating", "descending": true } }),
        "top_unwatched" => json!({ "version": 1, "kind": kind,
            "match": { "all": [ { "field": "audience_votes", "op": "at_least", "values": [100] },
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

type Tx = sqlx::Transaction<'static, sqlx::Sqlite>;

struct CollectionRow {
    id: Uuid,
    library_id: Uuid,
    category_id: Option<Uuid>,
    builtin: Option<String>,
    title: String,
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
    provider: Option<String>,
    value: Option<String>,
    created: i64,
    seq: i64,
}

impl From<CollectionRow> for Collection {
    fn from(row: CollectionRow) -> Self {
        let rule =
            row.rule.as_deref().and_then(|r| serde_json::from_str(r).ok()).and_then(|r| SmartRule::parse(&r).ok());
        Self {
            id: row.id,
            library: row.library_id,
            category: row.category_id,
            builtin: row.builtin,
            title: row.title,
            renamed: row.renamed,
            summary: row.summary,
            kind: CollectionKind::read(&row.kind),
            rule,
            sort: row.sort,
            poster: row.poster,
            home_position: row.home_position,
            library_position: row.library_position,
            kept_by: row.kept_by,
            kept_by_name: row.kept_by_name,
            provider_id: row.provider.zip(row.value),
            created: row.created,
            seq: row.seq,
        }
    }
}

impl Catalog {
    /// Makes each library's built-in categories and collections that
    /// weren't made yet: Highlights, with Recently Added (on Home and the
    /// library's home), Recently Released and Top Rated (on the library's
    /// home) and Top Unwatched, for libraries of movies and shows. Once per
    /// library. Whether any were made.
    pub async fn make_built_in_collections(&self) -> Result<bool, CatalogError> {
        let waiting = sqlx::query!(r#"SELECT id AS "id!: Uuid", kind FROM libraries WHERE collections_made = 0"#)
            .fetch_all(self.db.read())
            .await?;
        if waiting.is_empty() {
            return Ok(false);
        }
        let now = now_ms(&self.context);
        let mut tx = self.db.write().await?;
        let mut made = false;
        for library in waiting {
            let done = sqlx::query!(
                "UPDATE libraries SET collections_made = 1 WHERE id = ?1 AND collections_made = 0",
                library.id
            )
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if done == 0 {
                continue;
            }
            let Some(kind) = top_kind(&library.kind) else { continue };
            let seq = next_seq(&mut tx).await?;
            let category = built_in_category(&mut tx, &self.context, library.id, "highlights").await?;
            for builtin in BUILT_IN {
                let (home, here) = match *builtin {
                    "recently_added" => (true, true),
                    "top_unwatched" => (false, false),
                    _ => (false, true),
                };
                let id = self.context.new_id();
                let rule = built_in_rule(builtin, kind).to_json().to_string();
                let title = built_in_title(builtin);
                let sort_title = crate::sort_title(title);
                sqlx::query!(
                    "INSERT INTO collections (id, library_id, category_id, builtin, title, sort_title, kind, rule, sort,
                                              home_position, library_position, created, seq)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'smart', ?7, 'custom',
                             CASE WHEN ?8 THEN (SELECT IFNULL(MAX(home_position), 0) + 1 FROM collections) END,
                             CASE WHEN ?9 THEN (SELECT IFNULL(MAX(library_position), 0) + 1 FROM collections
                                                WHERE library_id = ?2) END, ?10, ?11)",
                    id,
                    library.id,
                    category,
                    builtin,
                    title,
                    sort_title,
                    rule,
                    home,
                    here,
                    now,
                    seq
                )
                .execute(&mut *tx)
                .await?;
                search_name(&mut tx, id, title).await?;
            }
            made = true;
        }
        tx.commit().await?;
        Ok(made)
    }

    /// One collection, as it's kept, whoever asks.
    pub async fn collection(&self, id: Uuid) -> Result<Option<Collection>, CatalogError> {
        let row = sqlx::query_as!(
            CollectionRow,
            r#"SELECT c.id AS "id!: Uuid", c.library_id AS "library_id!: Uuid", c.category_id AS "category_id?: Uuid",
                      c.builtin, c.title, c.renamed AS "renamed!: bool", c.summary, c.kind, c.rule, c.sort, c.poster,
                      c.home_position, c.library_position, c.kept_by AS "kept_by?: Uuid", c.kept_by_name,
                      i.provider AS "provider?", i.value AS "value?", c.created, c.seq
               FROM collections c LEFT JOIN collection_ids i ON i.collection_id = c.id
               WHERE c.id = ?1"#,
            id
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(Collection::from))
    }

    /// Every collection of `library`, by title.
    pub async fn library_collections(&self, library: Uuid) -> Result<Vec<Collection>, CatalogError> {
        let rows = sqlx::query_as!(
            CollectionRow,
            r#"SELECT c.id AS "id!: Uuid", c.library_id AS "library_id!: Uuid", c.category_id AS "category_id?: Uuid",
                      c.builtin, c.title, c.renamed AS "renamed!: bool", c.summary, c.kind, c.rule, c.sort, c.poster,
                      c.home_position, c.library_position, c.kept_by AS "kept_by?: Uuid", c.kept_by_name,
                      i.provider AS "provider?", i.value AS "value?", c.created, c.seq
               FROM collections c LEFT JOIN collection_ids i ON i.collection_id = c.id
               WHERE c.library_id = ?1 ORDER BY c.sort_title, c.id"#,
            library
        )
        .fetch_all(self.db.read())
        .await?;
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
            r#"SELECT c.id AS "id!: Uuid", c.library_id AS "library_id!: Uuid", c.category_id AS "category_id?: Uuid",
                      c.builtin, c.title, c.renamed AS "renamed!: bool", c.summary, c.kind, c.rule, c.sort, c.poster,
                      c.home_position, c.library_position, c.kept_by AS "kept_by?: Uuid", c.kept_by_name,
                      i.provider AS "provider?", i.value AS "value?", c.created, c.seq
               FROM collections c LEFT JOIN collection_ids i ON i.collection_id = c.id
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
        let mut seen = std::collections::HashSet::new();
        if !collections.iter().all(|c| seen.insert(*c)) {
            return Err(invalid("collections", "catalog.collections.rowTwice"));
        }
        let mut tx = self.db.write().await?;
        let ids = crate::played::as_json(collections);
        let library = match place {
            RowPlace::Home => None,
            RowPlace::Library(id) => Some(id),
        };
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
        let seq = next_seq(&mut tx).await?;
        match place {
            RowPlace::Home => {
                sqlx::query!(
                    "UPDATE collections SET home_position = NULL, seq = ?1 WHERE home_position IS NOT NULL",
                    seq
                )
                .execute(&mut *tx)
                .await?;
            }
            RowPlace::Library(library) => {
                sqlx::query!(
                    "UPDATE collections SET library_position = NULL, seq = ?2
                     WHERE library_id = ?1 AND library_position IS NOT NULL",
                    library,
                    seq
                )
                .execute(&mut *tx)
                .await?;
            }
        }
        for (n, id) in collections.iter().enumerate() {
            let position = i64::try_from(n).unwrap_or(i64::MAX) + 1;
            if library.is_none() {
                sqlx::query!("UPDATE collections SET home_position = ?2, seq = ?3 WHERE id = ?1", id, position, seq)
                    .execute(&mut *tx)
                    .await?;
            } else {
                sqlx::query!("UPDATE collections SET library_position = ?2, seq = ?3 WHERE id = ?1", id, position, seq)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        Ok(true)
    }

    /// Makes a collection, last in no row. Its title, summary, category
    /// and works are checked; a smart one's rule must be checked first
    /// ([`Catalog::check_rule`]).
    pub async fn add_collection(&self, new: NewCollection) -> Result<Collection, CatalogError> {
        let title = clean_title(&new.title, "title")?;
        let summary = clean_summary(new.summary.as_deref())?;
        if new.works.len() > CHANGED_AT_MOST {
            return Err(invalid("works", "catalog.collections.tooManyWorks"));
        }
        if new.builtin.as_deref().is_some_and(|b| !BUILT_IN.contains(&b)) {
            return Err(invalid("builtin", "catalog.collections.noSuchBuiltIn"));
        }
        let now = now_ms(&self.context);
        let mut tx = self.db.write().await?;
        let Some(library_kind) = sqlx::query_scalar!("SELECT kind FROM libraries WHERE id = ?1", new.library)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Err(invalid("library", "catalog.collections.noSuchLibrary"));
        };
        let count =
            sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!: i64" FROM collections WHERE library_id = ?1"#, new.library)
                .fetch_one(&mut *tx)
                .await?;
        if usize::try_from(count).unwrap_or(usize::MAX) >= COLLECTIONS_AT_MOST {
            return Err(invalid("library", "catalog.collections.tooManyCollections"));
        }
        if let Some(category) = new.category {
            category_of(&mut tx, category, new.library).await?;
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
            .fetch_one(&mut *tx)
            .await?;
            if taken {
                return Err(invalid("builtin", "catalog.collections.builtInThere"));
            }
            rule = Some(built_in_rule(builtin, kind));
            renamed = title != built_in_title(builtin);
        }
        if let Some(rule) = &rule
            && top_kind(&library_kind).is_some_and(|k| k != rule.kind && !(k == "show" && rule.kind == "episode"))
        {
            return Err(CatalogError::Rule(Box::new(crate::rules::RuleProblem {
                condition: Vec::new(),
                part: "kind",
                why: i18n::Text::new("catalog.rules.kindNotHere"),
                suggestion: None,
            })));
        }
        let category = match (new.category, new.builtin.is_some()) {
            (Some(category), _) => Some(category),
            (None, true) => Some(built_in_category(&mut tx, &self.context, new.library, "highlights").await?),
            (None, false) => None,
        };
        let id = self.context.new_id();
        let seq = next_seq(&mut tx).await?;
        let kind = if rule.is_some() { "smart" } else { "manual" };
        let rule_json = rule.as_ref().map(|r| r.to_json().to_string());
        let sort_title = crate::sort_title(&title);
        let (kept_by, kept_by_name) = new.kept_by.clone().map_or((None, None), |(id, name)| (Some(id), Some(name)));
        sqlx::query!(
            "INSERT INTO collections (id, library_id, category_id, builtin, title, sort_title, summary, kind, rule, sort,
                                      renamed, kept_by, kept_by_name, created, seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'custom', ?10, ?11, ?12, ?13, ?14)",
            id,
            new.library,
            category,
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
        .execute(&mut *tx)
        .await?;
        search_name(&mut tx, id, &title).await?;
        if rule.is_none() {
            add_works(&mut tx, id, new.library, &new.works).await?;
        }
        tx.commit().await?;
        self.collection(id).await?.ok_or(CatalogError::Db(sqlx::Error::RowNotFound))
    }

    /// Changes a collection: `None` if there's no such collection. A box
    /// set takes a new title, summary, category and order, never a rule.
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
        let Some(before) = self.collection(id).await? else { return Ok(None) };
        if before.kind == CollectionKind::Provider && change.rule.is_some() {
            return Err(invalid("rule", "catalog.collections.boxSetRule"));
        }
        // What a smart one found, for one made manual: as the profile
        // making it so sees it (its own data, for a rule about the person
        // looking), and refused if it's more than a collection holds.
        let kept = match (&before.rule, &change.rule) {
            (Some(rule), Some(None)) => {
                let at_most = u32::try_from(CHANGED_AT_MOST).unwrap_or(u32::MAX);
                let scope = RuleScope::Library(before.library);
                // Kept in the order it was shown in.
                let order = sort_order(&before.sort);
                let by = change.by.unwrap_or_default();
                let found = self.evaluate_rule_in(&Access::everything(), by, rule, scope, order, 0, at_most).await?;
                if found.total > i64::from(at_most) {
                    return Err(invalid("rule", "catalog.collections.tooManyToKeep"));
                }
                found.items.into_iter().map(|w| w.id).collect()
            }
            _ => Vec::new(),
        };
        let mut tx = self.db.write().await?;
        if let Some(Some(category)) = change.category {
            category_of(&mut tx, category, before.library).await?;
        }
        if let Some(Some(rule)) = &change.rule {
            let library_kind = sqlx::query_scalar!("SELECT kind FROM libraries WHERE id = ?1", before.library)
                .fetch_one(&mut *tx)
                .await?;
            if top_kind(&library_kind).is_some_and(|k| k != rule.kind && !(k == "show" && rule.kind == "episode")) {
                return Err(CatalogError::Rule(Box::new(crate::rules::RuleProblem {
                    condition: Vec::new(),
                    part: "kind",
                    why: i18n::Text::new("catalog.rules.kindNotHere"),
                    suggestion: None,
                })));
            }
        }
        let seq = next_seq(&mut tx).await?;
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
        if let Some(category) = change.category {
            sqlx::query!("UPDATE collections SET category_id = ?2 WHERE id = ?1", id, category)
                .execute(&mut *tx)
                .await?;
        }
        if let Some(sort) = &change.sort {
            sqlx::query!("UPDATE collections SET sort = ?2 WHERE id = ?1", id, sort).execute(&mut *tx).await?;
        }
        match &change.rule {
            Some(Some(rule)) => {
                let rule = rule.to_json().to_string();
                sqlx::query!("UPDATE collections SET kind = 'smart', rule = ?2 WHERE id = ?1", id, rule)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query!("DELETE FROM collection_works WHERE collection_id = ?1", id).execute(&mut *tx).await?;
            }
            Some(None) if before.kind == CollectionKind::Smart => {
                sqlx::query!("UPDATE collections SET kind = 'manual', rule = NULL, sort = 'custom' WHERE id = ?1", id)
                    .execute(&mut *tx)
                    .await?;
                add_works(&mut tx, id, before.library, &kept).await?;
            }
            _ => {}
        }
        if let Some((token, name)) = &change.kept_by {
            sqlx::query!("UPDATE collections SET kept_by = ?2, kept_by_name = ?3 WHERE id = ?1", id, token, name)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query!("UPDATE collections SET seq = ?2 WHERE id = ?1", id, seq).execute(&mut *tx).await?;
        tx.commit().await?;
        self.collection(id).await
    }

    /// Deletes a collection; its works stay. Whether it was there.
    pub async fn remove_collection(&self, id: Uuid) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        let removed =
            sqlx::query!("DELETE FROM collections WHERE id = ?1", id).execute(&mut *tx).await?.rows_affected();
        if removed > 0 {
            sqlx::query!("DELETE FROM search_names WHERE kind = 'collection' AND id = ?1", id)
                .execute(&mut *tx)
                .await?;
            next_seq(&mut tx).await?;
        }
        tx.commit().await?;
        Ok(removed > 0)
    }

    /// Adds `works` to a manual collection, at its end, in order: those in
    /// it already stay where they are. Each must be a movie, show or
    /// episode in the collection's library. `None` if there's no such
    /// collection; refused for a smart one or a box set. How many were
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
        let added = add_works(&mut tx, id, row.library, works).await?;
        let seq = next_seq(&mut tx).await?;
        sqlx::query!("UPDATE collections SET seq = ?2 WHERE id = ?1", id, seq).execute(&mut *tx).await?;
        if let Some((token, name)) = kept_by {
            sqlx::query!("UPDATE collections SET kept_by = ?2, kept_by_name = ?3 WHERE id = ?1", id, token, name)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(Some(added))
    }

    /// Takes `works` out of a manual collection. `None` if there's no such
    /// collection; refused for a smart one or a box set. How many were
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
        let ids = crate::played::as_json(works);
        let removed = sqlx::query!(
            "DELETE FROM collection_works WHERE collection_id = ?1 AND work_id IN (SELECT unhex(value) FROM json_each(?2))",
            id,
            ids
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let seq = next_seq(&mut tx).await?;
        sqlx::query!("UPDATE collections SET seq = ?2 WHERE id = ?1", id, seq).execute(&mut *tx).await?;
        if let Some((token, name)) = kept_by {
            sqlx::query!("UPDATE collections SET kept_by = ?2, kept_by_name = ?3 WHERE id = ?1", id, token, name)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(Some(usize::try_from(removed).unwrap_or(usize::MAX)))
    }

    /// Moves `work` to `index` (from 0) in a manual collection's own order,
    /// which becomes the order it's listed in. `None` if there's no such
    /// collection, or the work isn't in it.
    pub async fn move_in_collection(&self, id: Uuid, work: Uuid, index: usize) -> Result<Option<()>, CatalogError> {
        let mut tx = self.db.write().await?;
        let Some(kind) =
            sqlx::query_scalar!("SELECT kind FROM collections WHERE id = ?1", id).fetch_optional(&mut *tx).await?
        else {
            return Ok(None);
        };
        if kind != "manual" {
            return Err(invalid("works", "catalog.collections.notManual"));
        }
        let mut order = sqlx::query_scalar!(
            r#"SELECT work_id AS "w!: Uuid" FROM collection_works WHERE collection_id = ?1 ORDER BY position, work_id"#,
            id
        )
        .fetch_all(&mut *tx)
        .await?;
        let Some(at) = order.iter().position(|w| *w == work) else { return Ok(None) };
        order.remove(at);
        order.insert(index.min(order.len()), work);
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
        sqlx::query!("UPDATE collections SET sort = 'custom', seq = ?2 WHERE id = ?1", id, seq)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Some(()))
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
        if let Some(rule) = &collection.rule {
            // The order asked, else the collection's own, else the rule's.
            let order = sort_order(sort.unwrap_or(&collection.sort));
            let scope = RuleScope::Library(collection.library);
            let RuleFound { items, total } =
                self.evaluate_rule_in(access, profile, rule, scope, order, offset, limit).await?;
            return Ok((items.into_iter().map(|w| w.id).collect(), total));
        }
        let works =
            self.fixed_works(access, collection.id, collection.library, sort.unwrap_or(&collection.sort)).await?;
        let total = i64::try_from(works.len()).unwrap_or(i64::MAX);
        let page = works
            .into_iter()
            .skip(usize::try_from(offset).unwrap_or(usize::MAX))
            .take(usize::try_from(limit).unwrap_or(usize::MAX))
            .collect();
        Ok((page, total))
    }

    /// A manual collection's or a box set's works that `access` sees in
    /// its library, in `sort`'s order.
    pub(crate) async fn fixed_works(
        &self,
        access: &Access,
        collection: Uuid,
        library: Uuid,
        sort: &str,
    ) -> Result<Vec<Uuid>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        Ok(sqlx::query_scalar!(
            r#"SELECT w.id AS "id!: Uuid" FROM collection_works cw JOIN works w ON w.id = cw.work_id
               WHERE cw.collection_id = ?1
                 AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND v.library_id = ?5
                             AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                 AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
               ORDER BY CASE ?4 WHEN 'title' THEN lower(w.sort_title) END,
                        CASE ?4 WHEN 'release' THEN COALESCE(w.date, CAST(w.year AS TEXT)) IS NULL END,
                        CASE ?4 WHEN 'release' THEN COALESCE(w.date, CAST(w.year AS TEXT)) END,
                        CASE ?4 WHEN 'added' THEN (SELECT MAX(v.added) FROM library_works v WHERE v.work_id = w.id
                                                   AND v.library_id = ?5) END DESC,
                        cw.position, lower(w.sort_title), w.id"#,
            collection,
            libraries,
            rules,
            sort,
            library
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// The collections named that are manual ones or box sets, in
    /// `library` when it's given, of libraries `access` sees.
    pub(crate) async fn fixed_collections(
        &self,
        access: &Access,
        ids: &[Uuid],
        library: Option<Uuid>,
    ) -> Result<Vec<Uuid>, CatalogError> {
        let wanted = crate::played::as_json(ids);
        let libraries = access.libraries_json();
        Ok(sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM collections
               WHERE id IN (SELECT unhex(value) FROM json_each(?1)) AND kind IN ('manual', 'provider')
                 AND (?2 IS NULL OR library_id = ?2)
                 AND (?3 IS NULL OR library_id IN (SELECT unhex(value) FROM json_each(?3)))"#,
            wanted,
            library,
            libraries
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// The collections that hold `work` (manual ones and box sets) in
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

    /// A library's categories: Highlights, then Box sets, then the rest by
    /// title.
    pub async fn categories(&self, library: Uuid) -> Result<Vec<Category>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", library_id AS "library!: Uuid", builtin, title FROM collection_categories
               WHERE library_id = ?1
               ORDER BY CASE builtin WHEN 'highlights' THEN 0 WHEN 'box_sets' THEN 1 ELSE 2 END, lower(title), id"#,
            library
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| Category { id: r.id, library: r.library, builtin: r.builtin, title: r.title })
            .collect())
    }

    /// Adds a category to a library. Refused for a title another of the
    /// library's has.
    pub async fn add_category(&self, library: Uuid, title: &str) -> Result<Option<Category>, CatalogError> {
        let title = clean_title(title, "title")?;
        let mut tx = self.db.write().await?;
        let there =
            sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM libraries WHERE id = ?1) AS "t!: bool""#, library)
                .fetch_one(&mut *tx)
                .await?;
        if !there {
            return Ok(None);
        }
        let row = sqlx::query!(
            r#"SELECT COUNT(*) AS "n!: i64", IFNULL(SUM(title = ?2 COLLATE NOCASE), 0) AS "same!: i64"
               FROM collection_categories WHERE library_id = ?1"#,
            library,
            title
        )
        .fetch_one(&mut *tx)
        .await?;
        if usize::try_from(row.n).unwrap_or(usize::MAX) >= CATEGORIES_AT_MOST {
            return Err(invalid("title", "catalog.collections.tooManyCategories"));
        }
        if row.same > 0 {
            return Err(invalid("title", "catalog.collections.categoryThere"));
        }
        let id = self.context.new_id();
        sqlx::query!(
            "INSERT INTO collection_categories (id, library_id, title, position)
             VALUES (?1, ?2, ?3, (SELECT IFNULL(MAX(position), 0) + 1 FROM collection_categories WHERE library_id = ?2))",
            id,
            library,
            title
        )
        .execute(&mut *tx)
        .await?;
        next_seq(&mut tx).await?;
        tx.commit().await?;
        Ok(Some(Category { id, library, builtin: None, title: Some(title) }))
    }

    /// Renames a category: the built-in ones too, which are then named so
    /// for everyone and stay built-in. `None` if there's no such category.
    pub async fn rename_category(&self, id: Uuid, title: &str) -> Result<Option<Category>, CatalogError> {
        let title = clean_title(title, "title")?;
        let mut tx = self.db.write().await?;
        let Some(library) =
            sqlx::query_scalar!(r#"SELECT library_id AS "l!: Uuid" FROM collection_categories WHERE id = ?1"#, id)
                .fetch_optional(&mut *tx)
                .await?
        else {
            return Ok(None);
        };
        let same = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM collection_categories WHERE library_id = ?1 AND id != ?2
                              AND title = ?3 COLLATE NOCASE) AS "s!: bool""#,
            library,
            id,
            title
        )
        .fetch_one(&mut *tx)
        .await?;
        if same {
            return Err(invalid("title", "catalog.collections.categoryThere"));
        }
        // A built-in one stays so (Bosh puts its own collections there, and
        // keeps its place in the order), its title now the one given.
        let builtin = sqlx::query_scalar!("SELECT builtin FROM collection_categories WHERE id = ?1", id)
            .fetch_one(&mut *tx)
            .await?;
        sqlx::query!("UPDATE collection_categories SET title = ?2 WHERE id = ?1", id, title).execute(&mut *tx).await?;
        next_seq(&mut tx).await?;
        tx.commit().await?;
        Ok(Some(Category { id, library, builtin, title: Some(title) }))
    }

    /// Removes a category; its collections stay, in none. Whether it was
    /// there.
    pub async fn remove_category(&self, id: Uuid) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        let removed = sqlx::query!("DELETE FROM collection_categories WHERE id = ?1", id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if removed > 0 {
            next_seq(&mut tx).await?;
        }
        tx.commit().await?;
        Ok(removed > 0)
    }

    /// The category `id`, if it's there.
    pub async fn category(&self, id: Uuid) -> Result<Option<Category>, CatalogError> {
        let row = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", library_id AS "library!: Uuid", builtin, title FROM collection_categories
               WHERE id = ?1"#,
            id
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|r| Category { id: r.id, library: r.library, builtin: r.builtin, title: r.title }))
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
        let mut counts = HashMap::with_capacity(collections.len());
        for collection in collections {
            let (works, total) = self.collection_works(access, profile, collection, None, 0, first).await?;
            counts.insert(collection.id, (total, works));
        }
        Ok(counts)
    }
}

/// Adds `works` to collection `id` at its end, in order, each once: those
/// of `library` that are movies, shows or episodes. How many were added.
async fn add_works(tx: &mut Tx, id: Uuid, library: Uuid, works: &[Uuid]) -> Result<usize, CatalogError> {
    if works.is_empty() {
        return Ok(0);
    }
    let held =
        sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!: i64" FROM collection_works WHERE collection_id = ?1"#, id)
            .fetch_one(&mut **tx)
            .await?;
    if usize::try_from(held).unwrap_or(usize::MAX).saturating_add(works.len()) > COLLECTION_WORKS_AT_MOST {
        return Err(invalid("works", "catalog.collections.tooManyWorks"));
    }
    let ids = crate::played::as_json(works);
    let fit: Vec<Uuid> = sqlx::query_scalar!(
        r#"SELECT w.id AS "id!: Uuid" FROM works w
           WHERE w.id IN (SELECT unhex(value) FROM json_each(?1)) AND w.kind IN ('movie', 'show', 'episode')
             AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND v.library_id = ?2)"#,
        ids,
        library
    )
    .fetch_all(&mut **tx)
    .await?;
    if fit.len() < works.iter().collect::<std::collections::HashSet<_>>().len() {
        return Err(invalid("works", "catalog.collections.notInLibrary"));
    }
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

/// Checks `category` is `library`'s.
async fn category_of(tx: &mut Tx, category: Uuid, library: Uuid) -> Result<(), CatalogError> {
    let found = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM collection_categories WHERE id = ?1 AND library_id = ?2) AS "f!: bool""#,
        category,
        library
    )
    .fetch_one(&mut **tx)
    .await?;
    if found { Ok(()) } else { Err(invalid("category", "catalog.collections.noSuchCategory")) }
}

/// `library`'s built-in category `builtin`, made if it isn't there.
pub(crate) async fn built_in_category(
    tx: &mut Tx,
    context: &context::Context,
    library: Uuid,
    builtin: &str,
) -> Result<Uuid, CatalogError> {
    if let Some(id) = sqlx::query_scalar!(
        r#"SELECT id AS "id!: Uuid" FROM collection_categories WHERE library_id = ?1 AND builtin = ?2"#,
        library,
        builtin
    )
    .fetch_optional(&mut **tx)
    .await?
    {
        return Ok(id);
    }
    let id = context.new_id();
    let position: i64 = if builtin == "highlights" { 0 } else { 1 };
    sqlx::query!(
        "INSERT INTO collection_categories (id, library_id, builtin, position) VALUES (?1, ?2, ?3, ?4)",
        id,
        library,
        builtin,
        position
    )
    .execute(&mut **tx)
    .await?;
    Ok(id)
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
