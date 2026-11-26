//! A profile's own order of the libraries, and those hidden from its Home
//! and navigation ([catalog.md](../../../specs/catalog.md#peoples-data)).
//! Hiding changes what's shown, never access: a hidden library stays open
//! to search, links and Settings.

use uuid::Uuid;

use crate::{Catalog, CatalogError, Library, invalid};

/// A library as a profile lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileLibrary {
    pub library: Library,
    /// Left out of the profile's Home and navigation.
    pub hidden: bool,
}

impl Catalog {
    /// Every library in `profile`'s order: those it placed first, as it
    /// placed them, then the rest (added since, or all of them, with no
    /// order of its own) in the shared order.
    pub async fn profile_libraries(&self, profile: Uuid) -> Result<Vec<ProfileLibrary>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT b.id AS "id!: Uuid", b.name, b.kind, COALESCE(pl.hidden, 0) AS "hidden!: bool"
               FROM libraries b LEFT JOIN profile_libraries pl ON pl.library_id = b.id AND pl.profile_id = ?1
               ORDER BY pl.position IS NULL, pl.position, b.position, b.name"#,
            profile
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| ProfileLibrary {
                library: Library { id: row.id, name: row.name, kind: row.kind },
                hidden: row.hidden,
            })
            .collect())
    }

    /// Sets `profile`'s own order of the libraries (`None` follows the
    /// shared order again) and those it hides. Each id must be a library;
    /// libraries left out of `order` go after it, in the shared order.
    pub async fn set_profile_libraries(
        &self,
        profile: Uuid,
        order: Option<&[Uuid]>,
        hidden: &[Uuid],
    ) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        let known = sqlx::query_scalar!(r#"SELECT id AS "id!: Uuid" FROM libraries"#).fetch_all(&mut *tx).await?;
        let order = order.unwrap_or_default();
        if order.iter().chain(hidden).any(|id| !known.contains(id)) {
            return Err(invalid("libraries", "catalog.invalid.notALibrary"));
        }
        let mut seen = order.to_vec();
        seen.sort_unstable();
        if seen.windows(2).any(|w| w[0] == w[1]) {
            return Err(invalid("libraries", "catalog.invalid.libraryTwice"));
        }
        sqlx::query!("DELETE FROM profile_libraries WHERE profile_id = ?1", profile).execute(&mut *tx).await?;
        for id in &known {
            let position = order.iter().position(|o| o == id).map(|p| i64::try_from(p).unwrap_or(i64::MAX) + 1);
            let hide = hidden.contains(id);
            if position.is_none() && !hide {
                continue;
            }
            sqlx::query!(
                "INSERT INTO profile_libraries (profile_id, library_id, position, hidden) VALUES (?1, ?2, ?3, ?4)",
                profile,
                id,
                position,
                hide
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}
