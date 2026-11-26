//! Copies' edition keys written again as [`edition_key`] makes them now
//! (catalog.md#grouping-files-into-copies): at start, for keys written
//! before an edition was compared with its accents as one character, so an
//! edition a Mac names with "e" and an accent apart is one with the same
//! edition written "é". A place made in a copy whose key changed moves
//! with it; one whose copy has gone, and a chosen edition, move when no
//! copy has the old key any more and it became one key alone.

use std::collections::{BTreeMap, BTreeSet};

use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::watched::next_seq;
use crate::{Catalog, CatalogError, edition_key};

impl Catalog {
    /// Writes again every copy's edition key that [`edition_key`] makes
    /// otherwise now, and moves people's places and chosen editions with
    /// them. How many copies changed.
    pub async fn key_editions(&self) -> Result<u64, CatalogError> {
        let mut tx = self.db.write().await?;
        let copies = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", work_id AS "work!: Uuid", edition, edition_key FROM copies
               WHERE edition IS NOT NULL"#
        )
        .fetch_all(&mut *tx)
        .await?;
        let mut changed = 0;
        // Per work and old key, the keys it became.
        let mut became: BTreeMap<(Uuid, String), BTreeSet<String>> = BTreeMap::new();
        // Per work, the profiles whose data on it moved.
        let mut moved: BTreeMap<Uuid, BTreeSet<Uuid>> = BTreeMap::new();
        for copy in copies {
            let key = edition_key(copy.edition.as_deref());
            if key == copy.edition_key {
                continue;
            }
            sqlx::query!("UPDATE copies SET edition_key = ?2 WHERE id = ?1", copy.id, key).execute(&mut *tx).await?;
            changed += 1;
            let profiles = move_places(&mut tx, copy.work, &copy.edition_key, &key, Some(copy.id)).await?;
            moved.entry(copy.work).or_default().extend(profiles);
            became.entry((copy.work, copy.edition_key)).or_default().insert(key);
        }
        for ((work, old), keys) in became {
            // Another copy still has the old key ("Cafe" beside "Café"), or
            // it became two: what's left under it isn't known to be one's.
            let kept = sqlx::query_scalar!(
                r#"SELECT EXISTS (SELECT 1 FROM copies WHERE work_id = ?1 AND edition_key = ?2) AS "x!: bool""#,
                work,
                old
            )
            .fetch_one(&mut *tx)
            .await?;
            let mut keys = keys.into_iter();
            let (Some(new), None, false) = (keys.next(), keys.next(), kept) else {
                continue;
            };
            let mut profiles = move_places(&mut tx, work, &old, &new, None).await?;
            profiles.extend(
                sqlx::query_scalar!(
                    r#"UPDATE work_states SET edition_key = ?3 WHERE work_id = ?1 AND edition_key = ?2
                       RETURNING profile_id AS "p!: Uuid""#,
                    work,
                    old,
                    new
                )
                .fetch_all(&mut *tx)
                .await?,
            );
            moved.entry(work).or_default().extend(profiles);
        }
        // Each profile's data on the work changed: numbered, so a client
        // that syncs by number reads it again.
        for (work, profiles) in moved {
            for profile in profiles {
                let seq = next_seq(&mut tx, profile).await?;
                sqlx::query!("UPDATE progress SET seq = ?3 WHERE profile_id = ?1 AND work_id = ?2", profile, work, seq)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query!(
                    "UPDATE work_states SET seq = ?3 WHERE profile_id = ?1 AND work_id = ?2",
                    profile,
                    work,
                    seq
                )
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        Ok(changed)
    }
}

/// A scan found copy `copy` of `work` under another edition key than
/// `old`, as `new`: the places made in it move with it, numbered.
pub(crate) async fn rekey_copy(
    tx: &mut SqliteConnection,
    copy: Uuid,
    work: Uuid,
    old: &str,
    new: &str,
) -> Result<(), CatalogError> {
    if old == new {
        return Ok(());
    }
    for profile in move_places(tx, work, old, new, Some(copy)).await? {
        let seq = next_seq(tx, profile).await?;
        sqlx::query!(
            "UPDATE progress SET seq = ?4 WHERE profile_id = ?1 AND work_id = ?2 AND edition_key = ?3",
            profile,
            work,
            new,
            seq
        )
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// Moves `work`'s places under key `old` to `new` (those made in `copy`,
/// or all of them): a profile with a place under both keeps the later. The
/// profiles whose places moved.
async fn move_places(
    tx: &mut SqliteConnection,
    work: Uuid,
    old: &str,
    new: &str,
    copy: Option<Uuid>,
) -> Result<Vec<Uuid>, CatalogError> {
    let profiles = sqlx::query_scalar!(
        r#"SELECT profile_id AS "p!: Uuid" FROM progress
           WHERE work_id = ?1 AND edition_key = ?2 AND (?3 IS NULL OR copy_id = ?3)"#,
        work,
        old,
        copy
    )
    .fetch_all(&mut *tx)
    .await?;
    if profiles.is_empty() {
        return Ok(profiles);
    }
    sqlx::query!(
        "DELETE FROM progress WHERE work_id = ?1 AND edition_key = ?3 AND EXISTS (
             SELECT 1 FROM progress o WHERE o.profile_id = progress.profile_id AND o.work_id = ?1
                 AND o.edition_key = ?2 AND (?4 IS NULL OR o.copy_id = ?4) AND o.updated > progress.updated)",
        work,
        old,
        new,
        copy
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE OR IGNORE progress SET edition_key = ?3
         WHERE work_id = ?1 AND edition_key = ?2 AND (?4 IS NULL OR copy_id = ?4)",
        work,
        old,
        new,
        copy
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "DELETE FROM progress WHERE work_id = ?1 AND edition_key = ?2 AND (?3 IS NULL OR copy_id = ?3)",
        work,
        old,
        copy
    )
    .execute(&mut *tx)
    .await?;
    Ok(profiles)
}
