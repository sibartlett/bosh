//! Copies' edition keys (catalog.md#grouping-files-into-copies): a copy a
//! scan finds under another key takes the places made in it along.

use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::CatalogError;
use crate::watched::next_seq;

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
