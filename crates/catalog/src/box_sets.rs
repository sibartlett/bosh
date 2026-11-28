//! Box sets from providers (catalog.md#collections-and-playlists): TMDB
//! says which collection a movie belongs to, kept with its metadata in
//! `work_box_sets`; each movie library has a collection for each box set
//! its movies are in, holding them in release order, unless its "Make
//! collections from TMDB" is off. They're kept up to date as metadata is
//! written, as a library is matched, and as the setting changes; one an
//! administrator deletes is made again, unless the setting is off.

use std::collections::{BTreeMap, HashMap, HashSet};

use uuid::Uuid;

use crate::collections::{built_in_category, search_name};
use crate::{Catalog, CatalogError, next_seq, now_ms};

type Tx = sqlx::Transaction<'static, sqlx::Sqlite>;

/// The box set a work belongs to, as its provider says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxSet {
    /// `tmdb`.
    pub provider: String,
    pub id: String,
    pub title: String,
}

/// A box set's title, in characters.
const BOX_SET_TITLE_AT_MOST: usize = 200;

impl Catalog {
    /// Whether `library` makes box sets from TMDB: on unless turned off.
    pub async fn makes_box_sets(&self, library: Uuid) -> Result<Option<bool>, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT coalesce(json_extract(settings, '$.collections.tmdb'), 1) != 0 AS "on!: bool"
               FROM libraries WHERE id = ?1"#,
            library
        )
        .fetch_optional(self.db.read())
        .await?)
    }

    /// Turns `library`'s box sets from TMDB on or off: on makes them from
    /// what its movies' metadata says; off removes those made. Whether
    /// the library is there.
    pub async fn set_box_sets(&self, library: Uuid, on: bool) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        let changed = sqlx::query!(
            "UPDATE libraries SET settings = json_set(settings, '$.collections.tmdb', json(?2)) WHERE id = ?1",
            library,
            if on { "1" } else { "0" }
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed == 0 {
            return Ok(false);
        }
        keep_box_sets(&mut tx, &self.context, library, None).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Brings `library`'s box sets up to date with its movies' metadata.
    pub async fn sync_box_sets(&self, library: Uuid) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        keep_box_sets(&mut tx, &self.context, library, None).await?;
        tx.commit().await?;
        Ok(())
    }
}

/// Writes the box set `work`'s provider says it's in (none removes it),
/// and brings the box sets of each library it's in up to date.
pub(crate) async fn write_box_set(
    tx: &mut Tx,
    context: &context::Context,
    work: Uuid,
    provider: &str,
    box_set: Option<&BoxSet>,
) -> Result<(), CatalogError> {
    let before =
        sqlx::query!(r#"SELECT value, title FROM work_box_sets WHERE work_id = ?1 AND provider = ?2"#, work, provider)
            .fetch_optional(&mut **tx)
            .await?
            .map(|r| (r.value, r.title));
    let now = box_set.map(|b| (b.id.clone(), b.title.chars().take(BOX_SET_TITLE_AT_MOST).collect::<String>()));
    if before == now {
        return Ok(());
    }
    match &now {
        Some((value, title)) => {
            sqlx::query!(
                "INSERT INTO work_box_sets (work_id, provider, value, title) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (work_id, provider) DO UPDATE SET value = excluded.value, title = excluded.title",
                work,
                provider,
                value,
                title
            )
            .execute(&mut **tx)
            .await?;
        }
        None => {
            sqlx::query!("DELETE FROM work_box_sets WHERE work_id = ?1 AND provider = ?2", work, provider)
                .execute(&mut **tx)
                .await?;
        }
    }
    let libraries =
        sqlx::query_scalar!(r#"SELECT library_id AS "l!: Uuid" FROM library_works WHERE work_id = ?1"#, work)
            .fetch_all(&mut **tx)
            .await?;
    // Only the box sets it left and joined: the rest are as they were.
    let touched: Vec<(String, String)> =
        before.map(|(v, _)| v).into_iter().chain(now.map(|(v, _)| v)).map(|v| (provider.to_owned(), v)).collect();
    for library in libraries {
        keep_box_sets(tx, context, library, Some(&touched)).await?;
    }
    Ok(())
}

/// Brings `library`'s box sets up to date: one for each box set its
/// movies are in, holding them, where the library makes them; none
/// otherwise. With `only`, just those box sets.
pub(crate) async fn keep_box_sets(
    tx: &mut Tx,
    context: &context::Context,
    library: Uuid,
    only: Option<&[(String, String)]>,
) -> Result<(), CatalogError> {
    let looked_at = |key: &(String, String)| only.is_none_or(|only| only.contains(key));
    let Some(on) = sqlx::query_scalar!(
        r#"SELECT kind = 'movies' AND coalesce(json_extract(settings, '$.collections.tmdb'), 1) != 0 AS "on!: bool"
           FROM libraries WHERE id = ?1"#,
        library
    )
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(());
    };
    // What should be: each box set's title and its works here.
    let mut wanted: BTreeMap<(String, String), (String, Vec<Uuid>)> = BTreeMap::new();
    if on {
        let rows = sqlx::query!(
            r#"SELECT b.provider, b.value, b.title, b.work_id AS "work!: Uuid"
               FROM work_box_sets b JOIN library_works v ON v.work_id = b.work_id
               WHERE v.library_id = ?1 AND v.parent_id IS NULL
               ORDER BY b.provider, b.value, b.work_id"#,
            library
        )
        .fetch_all(&mut **tx)
        .await?;
        for row in rows {
            let key = (row.provider, row.value);
            if looked_at(&key) {
                wanted.entry(key).or_insert_with(|| (row.title, Vec::new())).1.push(row.work);
            }
        }
    }
    // What is.
    let existing = sqlx::query!(
        r#"SELECT c.id AS "id!: Uuid", i.provider AS "provider?", i.value AS "value?"
           FROM collections c LEFT JOIN collection_ids i ON i.collection_id = c.id
           WHERE c.library_id = ?1 AND c.kind = 'provider'"#,
        library
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut by_id: HashMap<(String, String), Uuid> = HashMap::new();
    let mut gone: Vec<Uuid> = Vec::new();
    for row in existing {
        match row.provider.zip(row.value) {
            Some(key) if wanted.contains_key(&key) => {
                by_id.insert(key, row.id);
            }
            Some(key) if !looked_at(&key) => {}
            None if only.is_some() => {}
            _ => gone.push(row.id),
        }
    }
    let mut changed = !gone.is_empty();
    let seq_now = now_ms(context);
    for id in &gone {
        sqlx::query!("DELETE FROM collections WHERE id = ?1", id).execute(&mut **tx).await?;
        sqlx::query!("DELETE FROM search_names WHERE kind = 'collection' AND id = ?1", id).execute(&mut **tx).await?;
    }
    for ((provider, value), (title, works)) in &wanted {
        let id = match by_id.get(&(provider.clone(), value.clone())) {
            Some(id) => *id,
            None => {
                let category = built_in_category(tx, context, library, "box_sets").await?;
                let id = context.new_id();
                let sort_title = crate::sort_title(title);
                let seq = next_seq(tx).await?;
                sqlx::query!(
                    "INSERT INTO collections (id, library_id, category_id, title, sort_title, kind, sort, renamed,
                                              created, seq)
                     VALUES (?1, ?2, ?3, ?4, ?5, 'provider', 'release', 1, ?6, ?7)",
                    id,
                    library,
                    category,
                    title,
                    sort_title,
                    seq_now,
                    seq
                )
                .execute(&mut **tx)
                .await?;
                sqlx::query!(
                    "INSERT INTO collection_ids (provider, value, library_id, collection_id) VALUES (?1, ?2, ?3, ?4)",
                    provider,
                    value,
                    library,
                    id
                )
                .execute(&mut **tx)
                .await?;
                search_name(tx, id, title).await?;
                changed = true;
                id
            }
        };
        let held: HashSet<Uuid> =
            sqlx::query_scalar!(r#"SELECT work_id AS "w!: Uuid" FROM collection_works WHERE collection_id = ?1"#, id)
                .fetch_all(&mut **tx)
                .await?
                .into_iter()
                .collect();
        let wanted_works: HashSet<Uuid> = works.iter().copied().collect();
        for work in held.difference(&wanted_works) {
            sqlx::query!("DELETE FROM collection_works WHERE collection_id = ?1 AND work_id = ?2", id, work)
                .execute(&mut **tx)
                .await?;
            changed = true;
        }
        for work in wanted_works.difference(&held) {
            sqlx::query!(
                "INSERT INTO collection_works (collection_id, work_id, position, source) VALUES (?1, ?2, 0, 'provider')",
                id,
                work
            )
            .execute(&mut **tx)
            .await?;
            changed = true;
        }
    }
    if changed {
        next_seq(tx).await?;
    }
    Ok(())
}
