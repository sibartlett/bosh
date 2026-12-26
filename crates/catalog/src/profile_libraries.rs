//! A profile's own order of the libraries, and those hidden from its Home
//! and navigation ([catalog.md](../../../specs/catalog.md#peoples-data)).
//! Hiding changes what's shown, never access: a hidden library stays open
//! to search, links and Settings.

use std::collections::HashMap;

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError, Library, invalid};

/// Navigation needs only the presence of a resume card, never its title.
/// Keep one recent sample per profile, bounded even for a busy server.
#[derive(Default)]
pub(crate) struct ResumeHints(std::sync::Mutex<HashMap<Uuid, Sample>>);

struct Sample {
    access: Access,
    limit: u32,
    version: i64,
    until: i64,
    hints: HashMap<Uuid, bool>,
}

/// A library as a profile lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileLibrary {
    pub library: Library,
    /// Left out of the profile's Home and navigation.
    pub hidden: bool,
    /// The profile placed it in an order of its own; with none placed, it
    /// follows the shared order.
    pub placed: bool,
}

/// Every library in `profile`'s order ([`Catalog::profile_libraries`]).
async fn in_order(db: impl sqlx::SqliteExecutor<'_>, profile: Uuid) -> Result<Vec<ProfileLibrary>, CatalogError> {
    let rows = sqlx::query!(
        r#"SELECT b.id AS "id!: Uuid", b.name, b.kind, COALESCE(pl.hidden, 0) AS "hidden!: bool",
                  pl.position IS NOT NULL AS "placed!: bool"
           FROM libraries b LEFT JOIN profile_libraries pl ON pl.library_id = b.id AND pl.profile_id = ?1
           ORDER BY pl.position IS NULL, pl.position, b.position, b.name"#,
        profile
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| ProfileLibrary {
            library: Library { id: row.id, name: row.name, kind: row.kind },
            hidden: row.hidden,
            placed: row.placed,
        })
        .collect())
}

/// `listed` with those `named` in that order among the places they have;
/// `None` when that's the order they are in.
fn reordered(listed: &[ProfileLibrary], named: &[Uuid]) -> Option<Vec<Uuid>> {
    let listed: Vec<Uuid> = listed.iter().map(|l| l.library.id).collect();
    let mut moved: Vec<Uuid> = Vec::new();
    for id in named {
        if listed.contains(id) && !moved.contains(id) {
            moved.push(*id);
        }
    }
    let mut order = listed.clone();
    for (place, id) in order.iter_mut().filter(|id| moved.contains(id)).zip(&moved) {
        *place = *id;
    }
    (order != listed).then_some(order)
}

impl Catalog {
    /// Which visible libraries contain one of Home's resume cards. When the
    /// row is full, absence from this sample says nothing about a library.
    /// A change to the catalog alone doesn't make a sample old: one comes
    /// with every title a scan or a match writes, and each would read again.
    pub async fn resume_libraries(
        &self,
        profile: Uuid,
        access: &Access,
        limit: u32,
    ) -> Result<HashMap<Uuid, bool>, CatalogError> {
        let version = sqlx::query_scalar!(
            r#"SELECT COALESCE((SELECT value FROM profile_seq WHERE profile_id = ?1), 0) AS "version!: i64""#,
            profile
        )
        .fetch_one(self.db.read())
        .await?;
        let now = self.context.now_ms();
        let samples = || self.resume_hints.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(sample) = samples().get(&profile)
            && sample.access == *access
            && sample.limit == limit
            && sample.version == version
            && now < sample.until
        {
            return Ok(sample.hints.clone());
        }
        let cards = self.continue_watching(access, access, profile, limit).await?;
        let ids = crate::ids_json(&cards.iter().map(|c| c.work).collect::<Vec<_>>());
        let rows = sqlx::query!(
            r#"SELECT l.id AS "id!: Uuid", EXISTS (
                SELECT 1 FROM library_works lw WHERE lw.library_id = l.id
                AND lw.work_id IN (SELECT unhex(value) FROM json_each(?1))
            ) AS "present!: bool" FROM libraries l"#,
            ids
        )
        .fetch_all(self.db.read())
        .await?;
        let hints: HashMap<_, _> = rows
            .into_iter()
            .filter(|r| access.sees_library(r.id) && (r.present || cards.len() < limit as usize))
            .map(|r| (r.id, r.present))
            .collect();
        let mut cache = samples();
        if cache.len() >= 128 {
            cache.clear();
        }
        cache.insert(
            profile,
            Sample { access: access.clone(), limit, version, until: now.saturating_add(30_000), hints: hints.clone() },
        );
        Ok(hints)
    }

    /// Every library in `profile`'s order: those it placed first, as it
    /// placed them, then the rest (added since, or all of them, with no
    /// order of its own) in the shared order.
    pub async fn profile_libraries(&self, profile: Uuid) -> Result<Vec<ProfileLibrary>, CatalogError> {
        in_order(self.db.read(), profile).await
    }

    /// How many works each of `libraries` has that `access` sees, counted
    /// as a library's listing counts them: those at its top (movies,
    /// shows, artists…), whether or not a copy is reachable now. A library
    /// `access` doesn't see has none.
    pub async fn library_work_counts(
        &self,
        access: &Access,
        libraries: &[Uuid],
    ) -> Result<HashMap<Uuid, i64>, CatalogError> {
        let seen: Vec<Uuid> = libraries.iter().copied().filter(|l| access.sees_library(*l)).collect();
        let (seen, rules) = (crate::ids_json(&seen), access.rules_json());
        // Each library's top, as an index range.
        let rows = sqlx::query!(
            r#"SELECT lw.library_id AS "library!: Uuid", COUNT(*) AS "works!: i64"
               FROM library_works lw JOIN works w ON w.id = lw.work_id
               WHERE lw.library_id IN (SELECT unhex(value) FROM json_each(?1)) AND lw.parent_id IS NULL
                 AND (?2 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?2, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?2, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               GROUP BY lw.library_id"#,
            seen,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        let mut counts: HashMap<Uuid, i64> = libraries.iter().map(|l| (*l, 0)).collect();
        counts.extend(rows.into_iter().map(|row| (row.library, row.works)));
        Ok(counts)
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

    /// Puts the libraries `named` in that order for `profile`, among the
    /// places they have in its list now ([`Catalog::profile_libraries`]):
    /// every other library keeps its place, and what's hidden stays so. For
    /// a client that lists only some of them. Nothing is written when they
    /// are in that order already, so a profile that follows the shared
    /// order still does. An id that's no library `access` sees, or named
    /// again, is passed over.
    pub async fn reorder_profile_libraries(
        &self,
        profile: Uuid,
        access: &Access,
        named: &[Uuid],
    ) -> Result<(), CatalogError> {
        let named: Vec<Uuid> = named.iter().copied().filter(|id| access.sees_library(*id)).collect();
        // Mostly nothing moves, which needs no turn at writing.
        if reordered(&self.profile_libraries(profile).await?, &named).is_none() {
            return Ok(());
        }
        let mut tx = self.db.write().await?;
        let Some(order) = reordered(&in_order(&mut *tx, profile).await?, &named) else { return Ok(()) };
        for (position, id) in (1_i64..).zip(order) {
            sqlx::query!(
                "INSERT INTO profile_libraries (profile_id, library_id, position, hidden) VALUES (?1, ?2, ?3, 0)
                 ON CONFLICT (profile_id, library_id) DO UPDATE SET position = ?3",
                profile,
                id,
                position
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Sets which of the libraries `profile` sees it hides, keeping its
    /// order: its own, or the shared one when it has none. Libraries it
    /// doesn't see now keep whether they're hidden. Each id must be a
    /// library it sees.
    pub async fn set_hidden_libraries(
        &self,
        profile: Uuid,
        access: &Access,
        hidden: &[Uuid],
    ) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        let known = sqlx::query_scalar!(r#"SELECT id AS "id!: Uuid" FROM libraries"#).fetch_all(&mut *tx).await?;
        let seen: Vec<Uuid> = known.into_iter().filter(|id| access.sees_library(*id)).collect();
        if hidden.iter().any(|id| !seen.contains(id)) {
            return Err(invalid("libraries", "catalog.invalid.notALibrary"));
        }
        for id in &seen {
            let hide = hidden.contains(id);
            sqlx::query!(
                "INSERT INTO profile_libraries (profile_id, library_id, position, hidden) VALUES (?1, ?2, NULL, ?3)
                 ON CONFLICT (profile_id, library_id) DO UPDATE SET hidden = ?3",
                profile,
                id,
                hide
            )
            .execute(&mut *tx)
            .await?;
        }
        // A row neither placed nor hidden says nothing.
        sqlx::query!(
            "DELETE FROM profile_libraries WHERE profile_id = ?1 AND position IS NULL AND NOT hidden",
            profile
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
