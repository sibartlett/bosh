//! The smart collections and playlists whose rules name a collection
//! (catalog.md#smart-rules): a rule can name only a list, so one in use
//! stays a list, and deleting it says what uses it.

use i18n::Text;
use uuid::Uuid;

use crate::collections::Tx;
use crate::rules::{RuleProblem, SmartRule};
use crate::{Access, Catalog, CatalogError};

/// How many places the words refusing to make a list smart have for the
/// collections and the profile's own playlists that use it: with more, the
/// last of them counts the rest. Other people's are counted after.
const USERS_NAMED: usize = 5;

/// Refuses a rule naming a collection that isn't a list as it's saved, or
/// the one it's to be the rule of (`own`): it would find nothing. Checked
/// again here, with the write held, as one [`Catalog::check_rule`] found a
/// list may have been made smart since.
pub(crate) async fn names_lists(tx: &mut Tx, rule: &SmartRule, own: Option<Uuid>) -> Result<(), CatalogError> {
    for (at, condition) in rule.conditions() {
        let named = condition.collections();
        if named.is_empty() {
            continue;
        }
        let ids = crate::ids_json(&named);
        let lists = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM collections
               WHERE id IN (SELECT unhex(value) FROM json_each(?1)) AND kind = 'manual' AND id IS NOT ?2"#,
            ids,
            own
        )
        .fetch_all(&mut **tx)
        .await?;
        if named.iter().any(|id| !lists.contains(id)) {
            return Err(CatalogError::Rule(Box::new(RuleProblem::at(
                &at,
                "values",
                Text::new("catalog.rules.noSuchCollection"),
            ))));
        }
    }
    Ok(())
}

/// What uses a collection in its rule, as one profile is told of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectionUses {
    /// The smart collections in libraries it sees, by title.
    pub collections: Vec<String>,
    /// Its own playlists, by title.
    pub playlists: Vec<String>,
    /// How many of other profiles' playlists, which nobody else sees.
    pub others: usize,
}

impl CollectionUses {
    /// `naming`, as `profile`, with `access`, is told of them.
    fn told(naming: Vec<Naming>, access: &Access, profile: Uuid) -> Self {
        let mut uses = Self::default();
        for user in naming {
            match (user.library, user.profile) {
                (Some(library), _) if access.sees_library(library) => uses.collections.push(user.title),
                (Some(_), _) => {}
                (None, Some(whose)) if whose == profile => uses.playlists.push(user.title),
                (None, _) => uses.others += 1,
            }
        }
        uses
    }
}

impl Catalog {
    /// The smart collections and playlists whose rules name collection
    /// `id`, as `profile` is told of them.
    pub async fn collection_uses(
        &self,
        access: &Access,
        profile: Uuid,
        id: Uuid,
    ) -> Result<CollectionUses, CatalogError> {
        let naming = naming(&mut *self.db.read().acquire().await?, id).await?;
        Ok(CollectionUses::told(naming, access, profile))
    }
}

/// A smart collection or playlist whose rule names a collection.
pub(crate) struct Naming {
    title: String,
    /// The collection's library, for one.
    library: Option<Uuid>,
    /// The playlist's profile, for one.
    profile: Option<Uuid>,
}

/// The smart collections, then playlists, whose rules name collection `id`,
/// those this version can't read too.
pub(crate) async fn naming(tx: &mut sqlx::SqliteConnection, id: Uuid) -> Result<Vec<Naming>, CatalogError> {
    let named = format!("%{}%", id.simple());
    Ok(sqlx::query_as!(
        Naming,
        r#"SELECT title AS "title!: String", library AS "library: Uuid", profile AS "profile: Uuid" FROM (
               SELECT title, library_id AS library, NULL AS profile FROM collections WHERE replace(rule, '-', '') LIKE ?1
               UNION ALL
               SELECT title, NULL, profile_id FROM playlists WHERE replace(rule, '-', '') LIKE ?1
           ) ORDER BY profile IS NOT NULL, title COLLATE NOCASE"#,
        named
    )
    .fetch_all(tx)
    .await?)
}

/// Whether a smart collection or playlist names collection `id`.
pub(crate) async fn is_named(tx: &mut Tx, id: Uuid) -> Result<bool, CatalogError> {
    Ok(!naming(tx, id).await?.is_empty())
}

/// The refusal to make a list that `naming` use smart, as profile `by`, with
/// `access`, is told of them ([`CollectionUses`]): in general words when it's
/// told of none. Nothing for a list that none use.
pub(crate) fn in_use(naming: Vec<Naming>, access: &Access, by: Uuid) -> Option<CatalogError> {
    if naming.is_empty() {
        return None;
    }
    let CollectionUses { collections, playlists, others } = CollectionUses::told(naming, access, by);
    let collections = collections.into_iter().map(|n| Text::new("catalog.collections.usedBy").with("name", n));
    let playlists = playlists.into_iter().map(|n| Text::new("catalog.collections.usedByPlaylist").with("name", n));
    let mut users: Vec<Text> = collections.chain(playlists).collect();
    if users.len() > USERS_NAMED {
        let more = users.split_off(USERS_NAMED - 1).len();
        users.push(Text::new("catalog.collections.usedByMore").count(more as u64));
    }
    if others > 0 {
        users.push(Text::new("catalog.collections.usedByOthers").count(others as u64));
    }
    let why = match listed(users) {
        Some(users) => Text::new("catalog.collections.inUse").with_words("users", users),
        None => Text::new("catalog.collections.inUseSomewhere"),
    };
    Some(CatalogError::Rule(Box::new(RuleProblem::at(&[], "rule", why))))
}

/// `items` as a list: "a", "a and b", "a, b, and c". Nothing for none.
fn listed(mut items: Vec<Text>) -> Option<Text> {
    let last = items.pop()?;
    let Some(before) = items.pop() else { return Some(last) };
    if items.is_empty() {
        return Some(Text::new("catalog.list.two").with_words("first", before).with_words("rest", last));
    }
    // Built from its end, the part languages word their own way.
    let end = Text::new("catalog.list.end").with_words("first", before).with_words("rest", last);
    let before = items.into_iter().rev();
    Some(
        before
            .fold(end, |rest, item| Text::new("catalog.list.more").with_words("first", item).with_words("rest", rest)),
    )
}
