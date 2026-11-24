//! The catalog ([catalog.md](../../../specs/catalog.md)): works, copies,
//! libraries and people's data. So far, only reading the libraries, for
//! the web client's first screen; the rest comes with scanning in phase 1a.

use db::Db;
use uuid::Uuid;

/// A library, as a list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Library {
    pub id: Uuid,
    pub name: String,
    /// `movies`, `shows`, `music`, `audiobooks`, `podcasts` or `videos`.
    pub kind: String,
}

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// The catalog's interface. Cheap to clone.
#[derive(Clone)]
pub struct Catalog {
    db: Db,
}

impl Catalog {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    /// Every library, in the shared order. Which ones a profile may see,
    /// and its own order, come with profiles' limits (phase 1b).
    pub async fn libraries(&self) -> Result<Vec<Library>, CatalogError> {
        let rows = sqlx::query!(r#"SELECT id AS "id!: Uuid", name, kind FROM libraries ORDER BY position, name"#)
            .fetch_all(self.db.read())
            .await?;
        Ok(rows.into_iter().map(|row| Library { id: row.id, name: row.name, kind: row.kind }).collect())
    }
}
