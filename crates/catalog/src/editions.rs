//! Copies' edition keys written again as [`edition_key`] makes them now
//! (catalog.md#grouping-files-into-copies): at start, for keys written
//! before an edition was compared with its accents as one character, so an
//! edition a Mac names with "e" and an accent apart is one with the same
//! edition written "é". The places and chosen editions kept under a key
//! that no copy has any more move to the key it has become.

use std::collections::BTreeSet;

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
        // Per work, each key that became another.
        let mut moved = BTreeSet::new();
        for copy in copies {
            let key = edition_key(copy.edition.as_deref());
            if key == copy.edition_key {
                continue;
            }
            sqlx::query!("UPDATE copies SET edition_key = ?2 WHERE id = ?1", copy.id, key).execute(&mut *tx).await?;
            changed += 1;
            moved.insert((copy.work, copy.edition_key, key));
        }
        for (work, old, new) in moved {
            // Another copy still has the old key ("Cafe" beside "Café"):
            // what's kept under it is that copy's.
            let kept = sqlx::query_scalar!(
                r#"SELECT EXISTS (SELECT 1 FROM copies WHERE work_id = ?1 AND edition_key = ?2) AS "x!: bool""#,
                work,
                old
            )
            .fetch_one(&mut *tx)
            .await?;
            if kept {
                continue;
            }
            let profiles = sqlx::query_scalar!(
                r#"SELECT profile_id AS "p!: Uuid" FROM progress WHERE work_id = ?1 AND edition_key = ?2
                   UNION SELECT profile_id FROM work_states WHERE work_id = ?1 AND edition_key = ?2"#,
                work,
                old
            )
            .fetch_all(&mut *tx)
            .await?;
            // A profile with a place under both keys keeps the later one.
            sqlx::query!(
                "DELETE FROM progress WHERE work_id = ?1 AND edition_key = ?3 AND EXISTS (
                     SELECT 1 FROM progress o WHERE o.profile_id = progress.profile_id AND o.work_id = ?1
                         AND o.edition_key = ?2 AND o.updated > progress.updated)",
                work,
                old,
                new
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query!(
                "UPDATE OR IGNORE progress SET edition_key = ?3 WHERE work_id = ?1 AND edition_key = ?2",
                work,
                old,
                new
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query!("DELETE FROM progress WHERE work_id = ?1 AND edition_key = ?2", work, old)
                .execute(&mut *tx)
                .await?;
            sqlx::query!(
                "UPDATE work_states SET edition_key = ?3 WHERE work_id = ?1 AND edition_key = ?2",
                work,
                old,
                new
            )
            .execute(&mut *tx)
            .await?;
            // Each profile's data on the work changed: numbered, so a
            // client that syncs by number reads it again.
            for profile in profiles {
                let seq = next_seq(&mut tx, profile).await?;
                sqlx::query!(
                    "UPDATE progress SET seq = ?4 WHERE profile_id = ?1 AND work_id = ?2 AND edition_key = ?3",
                    profile,
                    work,
                    new,
                    seq
                )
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
