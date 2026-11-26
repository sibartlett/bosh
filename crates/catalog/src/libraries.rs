//! Changing libraries once they're made (catalog.md#libraries): their name,
//! language and country, their locations and their shared order; and the
//! server's language and country, which a library follows when it's added
//! without its own, or is set to follow again.

use uuid::Uuid;

use crate::{
    Catalog, CatalogError, LOCATIONS_AT_MOST, LibraryDetail, Location, NAME_AT_MOST, NewLocation, ROOT_AT_MOST,
    invalid, is_country, is_language, local, next_seq, now_ms, scanned,
};

/// What changes in a library; a field not sent stays. A language or
/// country that's `Some(None)` follows the server's again, and takes it at
/// once; one that's set no longer follows, even set to the server's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryChange {
    pub name: Option<String>,
    pub language: Option<Option<String>>,
    pub country: Option<Option<String>>,
}

/// Which of a library's language and country follow the server's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Follows {
    pub language: bool,
    pub country: bool,
}

/// The server's language and country.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Defaults {
    /// BCP 47.
    pub language: String,
    /// ISO 3166, two capital letters.
    pub country: String,
}

/// What changing the server's language and country changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DefaultsChanged {
    pub defaults: Option<Defaults>,
    /// The libraries that followed the language, and now have the new one.
    pub language_followed: Vec<Uuid>,
    /// The libraries that followed the country, and now have the new one.
    pub country_followed: Vec<Uuid>,
}

impl Catalog {
    /// The server's language and country.
    pub async fn defaults(&self) -> Result<Defaults, CatalogError> {
        let row = sqlx::query!("SELECT language, country FROM catalog_defaults WHERE id = 1")
            .fetch_one(self.db.read())
            .await?;
        Ok(Defaults { language: row.language, country: row.country })
    }

    /// Changes the server's language or country. Each library that follows
    /// it takes the new one; the others keep theirs.
    pub async fn set_defaults(
        &self,
        language: Option<&str>,
        country: Option<&str>,
    ) -> Result<DefaultsChanged, CatalogError> {
        let mut tx = self.db.write().await?;
        let changed = Self::set_defaults_in(&mut tx, language, country).await?;
        tx.commit().await?;
        Ok(changed)
    }

    /// [`Catalog::set_defaults`] within a transaction another part's change
    /// is in, so both are saved or neither; the caller commits it.
    pub async fn set_defaults_in(
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        language: Option<&str>,
        country: Option<&str>,
    ) -> Result<DefaultsChanged, CatalogError> {
        if language.is_some_and(|l| !is_language(l)) {
            return Err(invalid("language", "catalog.invalid.notALanguage"));
        }
        if country.is_some_and(|c| !is_country(c)) {
            return Err(invalid("country", "catalog.invalid.notACountry"));
        }
        let old =
            sqlx::query!("SELECT language, country FROM catalog_defaults WHERE id = 1").fetch_one(&mut **tx).await?;
        let mut changed = DefaultsChanged::default();
        if let Some(language) = language.filter(|l| *l != old.language) {
            changed.language_followed = sqlx::query_scalar!(
                r#"UPDATE libraries SET language = ?1 WHERE language_follows = 1 AND language != ?1
                   RETURNING id AS "id!: Uuid""#,
                language
            )
            .fetch_all(&mut **tx)
            .await?;
            sqlx::query!("UPDATE catalog_defaults SET language = ?1 WHERE id = 1", language).execute(&mut **tx).await?;
        }
        if let Some(country) = country.filter(|c| *c != old.country) {
            changed.country_followed = sqlx::query_scalar!(
                r#"UPDATE libraries SET country = ?1 WHERE country_follows = 1 AND country != ?1
                   RETURNING id AS "id!: Uuid""#,
                country
            )
            .fetch_all(&mut **tx)
            .await?;
            sqlx::query!("UPDATE catalog_defaults SET country = ?1 WHERE id = 1", country).execute(&mut **tx).await?;
            // Ratings given without a country read the server's.
            crate::labels::rate_countryless(tx).await?;
        }
        changed.language_followed.sort_unstable();
        changed.country_followed.sort_unstable();
        let followed = !changed.language_followed.is_empty() || !changed.country_followed.is_empty();
        if followed {
            let seq = next_seq(tx).await?;
            let mut ids: Vec<Uuid> =
                changed.language_followed.iter().chain(&changed.country_followed).copied().collect();
            ids.sort_unstable();
            ids.dedup();
            for id in ids {
                sqlx::query!("UPDATE libraries SET seq = ?2 WHERE id = ?1", id, seq).execute(&mut **tx).await?;
                forget_tries(tx, id).await?;
            }
        }
        let row =
            sqlx::query!("SELECT language, country FROM catalog_defaults WHERE id = 1").fetch_one(&mut **tx).await?;
        changed.defaults = Some(Defaults { language: row.language, country: row.country });
        Ok(changed)
    }

    /// Changes a library's name, language or country: the library as it is
    /// now, and whether its language or country moved. `None` when there's
    /// no such library.
    pub async fn change_library(
        &self,
        id: Uuid,
        change: LibraryChange,
    ) -> Result<Option<(LibraryDetail, bool)>, CatalogError> {
        let name = match change.name.as_deref().map(str::trim) {
            Some("") => return Err(invalid("name", "catalog.invalid.nameEmpty")),
            Some(name) if name.chars().count() > NAME_AT_MOST => {
                return Err(invalid("name", "catalog.invalid.nameTooLong"));
            }
            name => name,
        };
        if change.language.as_ref().and_then(Option::as_deref).is_some_and(|l| !is_language(l)) {
            return Err(invalid("language", "catalog.invalid.notALanguage"));
        }
        if change.country.as_ref().and_then(Option::as_deref).is_some_and(|c| !is_country(c)) {
            return Err(invalid("country", "catalog.invalid.notACountry"));
        }
        let mut tx = self.db.write().await?;
        let Some(before) = sqlx::query!(
            r#"SELECT language, country, language_follows AS "language_follows!: bool",
                      country_follows AS "country_follows!: bool"
               FROM libraries WHERE id = ?1"#,
            id
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(None);
        };
        let defaults =
            sqlx::query!("SELECT language, country FROM catalog_defaults WHERE id = 1").fetch_one(&mut *tx).await?;
        // Each as it is after: set, the server's, or as it was.
        let (language, language_follows) = match change.language {
            Some(Some(language)) => (language, false),
            Some(None) => (defaults.language, true),
            None => (before.language.clone(), before.language_follows),
        };
        let (country, country_follows) = match change.country {
            Some(Some(country)) => (country, false),
            Some(None) => (defaults.country, true),
            None => (before.country.clone(), before.country_follows),
        };
        let seq = next_seq(&mut tx).await?;
        let done = sqlx::query!(
            "UPDATE libraries SET name = COALESCE(?2, name), language = ?3, country = ?4, language_follows = ?5,
                    country_follows = ?6, seq = ?7
             WHERE id = ?1",
            id,
            name,
            language,
            country,
            language_follows,
            country_follows,
            seq
        )
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() == 0 {
            // Nothing changed: the counter's step is dropped with it.
            return Ok(None);
        }
        let moved = language != before.language || country != before.country;
        if moved {
            forget_tries(&mut tx, id).await?;
        }
        tx.commit().await?;
        Ok(self.library(id).await?.map(|detail| (detail, moved)))
    }

    /// Adds a location to a library, last; its root is checked by the
    /// caller first. `None` when there's no such library.
    pub async fn add_location(&self, library: Uuid, location: NewLocation) -> Result<Option<Location>, CatalogError> {
        if location.root.is_empty() || location.root.len() > ROOT_AT_MOST || location.root.contains('\0') {
            return Err(invalid("root", "catalog.invalid.badRoot"));
        }
        let mut tx = self.db.write().await?;
        let there = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!: i64" FROM libraries WHERE id = ?1"#, library)
            .fetch_one(&mut *tx)
            .await?;
        if there == 0 {
            return Ok(None);
        }
        let rows = sqlx::query!(
            r#"SELECT connection_id AS "connection!: Uuid", root, position FROM locations WHERE library_id = ?1"#,
            library
        )
        .fetch_all(&mut *tx)
        .await?;
        if rows.len() >= LOCATIONS_AT_MOST {
            return Err(invalid("root", "catalog.invalid.tooManyFolders"));
        }
        if rows.iter().any(|r| r.connection == location.connection && r.root == location.root) {
            return Err(invalid("root", "catalog.invalid.folderAlready"));
        }
        let position = rows.iter().map(|r| r.position).max().map_or(0, |p| p.saturating_add(1));
        let id = self.context.new_id();
        sqlx::query!(
            "INSERT INTO locations (id, library_id, connection_id, root, position) VALUES (?1, ?2, ?3, ?4, ?5)",
            id,
            library,
            location.connection,
            location.root,
            position
        )
        .execute(&mut *tx)
        .await?;
        let seq = next_seq(&mut tx).await?;
        sqlx::query!("UPDATE libraries SET seq = ?2 WHERE id = ?1", library, seq).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(Some(Location { id, connection: location.connection, root: location.root, reachable: true }))
    }

    /// Removes a location from a library, and its files with it: copies
    /// left with no file go, and works no other library has go when the
    /// scanner next tidies (catalog.md#when-works-go). A library keeps at
    /// least one. Whether it was there.
    pub async fn remove_location(&self, library: Uuid, location: Uuid) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        let count =
            sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!: i64" FROM locations WHERE library_id = ?1"#, library)
                .fetch_one(&mut *tx)
                .await?;
        let mine = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM locations WHERE id = ?1 AND library_id = ?2"#,
            location,
            library
        )
        .fetch_one(&mut *tx)
        .await?;
        if mine == 0 {
            return Ok(false);
        }
        if count <= 1 {
            return Err(invalid("location", "catalog.invalid.keepsOneFolder"));
        }
        let works = sqlx::query_scalar!(
            r#"SELECT DISTINCT c.work_id AS "work!: Uuid" FROM files f
               JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id
               WHERE f.location_id = ?1"#,
            location
        )
        .fetch_all(&mut *tx)
        .await?;
        sqlx::query!("DELETE FROM locations WHERE id = ?1", location).execute(&mut *tx).await?;
        let now = now_ms(&self.context);
        for work in works {
            scanned::remove_empty_copies(&mut tx, work).await?;
            scanned::availability(&mut tx, work, now).await?;
            local::local_artwork(&mut tx, &self.context, work).await?;
        }
        let seq = next_seq(&mut tx).await?;
        sqlx::query!("UPDATE libraries SET seq = ?2 WHERE id = ?1", library, seq).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Puts the libraries in the shared order `ids` gives, which names each
    /// library once.
    pub async fn order_libraries(&self, ids: &[Uuid]) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        let mut known = sqlx::query_scalar!(r#"SELECT id AS "id!: Uuid" FROM libraries"#).fetch_all(&mut *tx).await?;
        let mut sent = ids.to_vec();
        known.sort_unstable();
        sent.sort_unstable();
        if known != sent {
            return Err(invalid("libraries", "catalog.invalid.notEveryLibrary"));
        }
        let seq = next_seq(&mut tx).await?;
        for (position, id) in ids.iter().enumerate() {
            let position = i64::try_from(position).unwrap_or(i64::MAX).saturating_add(1);
            sqlx::query!("UPDATE libraries SET position = ?2, seq = ?3 WHERE id = ?1", id, position, seq)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

/// Forgets when a library's waiting works were last looked up, so the next
/// match looks them up again now, in its new language or country, rather
/// than when the wait between tries ends. The candidates found so far stay,
/// for administrators to choose from until new ones come.
async fn forget_tries(tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>, library: Uuid) -> Result<(), CatalogError> {
    sqlx::query!(
        "UPDATE match_attempts SET tried = 0 WHERE work_id IN
           (SELECT w.id FROM library_works lw JOIN works w ON w.id = lw.work_id
            WHERE lw.library_id = ?1 AND w.origin = 'unidentified')",
        library
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}
