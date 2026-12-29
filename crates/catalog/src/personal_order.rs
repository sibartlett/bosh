//! Personal collection order never moves a shared entry or changes a collection's revision.

use uuid::Uuid;

use crate::{Catalog, CatalogError, Tx, ids_json};

impl Catalog {
    /// The caller must intersect these preferences with current visible membership.
    pub async fn personal_collection_order(&self, profile: Uuid, collection: Uuid) -> Result<Vec<Uuid>, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT work_id AS "id!: Uuid" FROM personal_collection_order
               WHERE profile_id = ?1 AND collection_id = ?2 ORDER BY position"#,
            profile,
            collection
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// Use the writer held while checking the session and membership. An empty
    /// order deletes the preference.
    pub async fn save_personal_collection_order(
        mut tx: Tx,
        profile: Uuid,
        collection: Uuid,
        works: &[Uuid],
    ) -> Result<(), CatalogError> {
        sqlx::query!(
            "DELETE FROM personal_collection_order WHERE profile_id = ?1 AND collection_id = ?2",
            profile,
            collection
        )
        .execute(&mut *tx)
        .await?;
        let ids = ids_json(works);
        sqlx::query!(
            "INSERT INTO personal_collection_order (profile_id, collection_id, work_id, position)
             SELECT ?1, ?2, unhex(value), key FROM json_each(?3)",
            profile,
            collection,
            ids
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
