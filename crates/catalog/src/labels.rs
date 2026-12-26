//! Labels and ages, what profiles' limits read of works
//! ([accounts.md](../../../specs/accounts.md#limits)): the owner's labels on
//! works, which only administrators and accounts' main profiles see, and
//! the age each work's rating is for (`min_age`), worked out as its rating
//! is written ([`crate::ratings`]).

use std::collections::{BTreeSet, HashSet};

use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::access::{AGE_EXEMPT, WorkAccess};
use crate::double_files::Files;
use crate::matched::labels_too;
use crate::{Access, Catalog, CatalogError, Library, invalid, next_seq};

/// A label, in characters: long enough that one from Plex keeps hiding
/// what it hid there.
pub const LABEL_AT_MOST: usize = 255;
/// Labels on one work.
pub const LABELS_AT_MOST: usize = 50;

/// A work as "Check a title" reads it: what each rule reads, and the
/// libraries it's in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkChecked {
    pub id: Uuid,
    pub title: String,
    pub year: Option<i64>,
    pub content_rating: Option<String>,
    pub access: WorkAccess,
    /// The libraries it's in, in the shared order.
    pub libraries: Vec<Library>,
    /// For an episode in a file with others, each of its copies.
    pub files: Vec<FileChecked>,
}

/// A copy of an episode, as "Check a title" reads it: a file is seen whole
/// or not at all ([`crate::FILE_SQL`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChecked {
    /// None for a copy without files.
    pub library: Option<Uuid>,
    /// It isn't gone.
    pub here: bool,
    /// The other episodes in its file.
    pub others: Vec<WorkChecked>,
}

/// `labels`, each trimmed, kept once whatever its case (the first
/// spelling), in the order given; or why they can't be.
pub fn clean_labels(labels: &[String]) -> Result<Vec<String>, CatalogError> {
    let kept = clean_each(labels)?;
    if kept.len() > LABELS_AT_MOST {
        return Err(invalid("labels", "catalog.invalid.tooManyLabels"));
    }
    Ok(kept)
}

/// As [`clean_labels`], however many there are.
fn clean_each(labels: &[String]) -> Result<Vec<String>, CatalogError> {
    let mut kept: Vec<String> = Vec::new();
    for label in labels {
        let label = label.trim();
        if label.is_empty() || label.chars().count() > LABEL_AT_MOST || label.chars().any(char::is_control) {
            return Err(invalid("labels", "catalog.invalid.label"));
        }
        if !kept.iter().any(|k| k.eq_ignore_ascii_case(label)) {
            kept.push(label.to_owned());
        }
    }
    Ok(kept)
}

impl Catalog {
    /// Every label on a work, once each, by name.
    pub async fn labels(&self) -> Result<Vec<String>, CatalogError> {
        let labels = sqlx::query_scalar!(
            r#"SELECT value AS "value!" FROM work_tags WHERE kind = 'label' GROUP BY value ORDER BY value"#
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(labels)
    }

    /// `work`'s own labels, in the order they were given: a season's or an
    /// episode's are its own, not its show's.
    pub async fn work_labels(&self, work: Uuid) -> Result<Vec<String>, CatalogError> {
        Ok(sqlx::query_scalar!(
            "SELECT t.value FROM work_tags t WHERE t.work_id = ?1 AND t.kind = 'label' ORDER BY t.position, t.value",
            work
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// Sets `work`'s labels to `labels` (an administrator's,
    /// catalog.md#fields). `None` when there's no such work, or it's an
    /// extra or another work below the top but a season or an episode,
    /// which go by their top-level work's labels; the labels as kept
    /// otherwise. A season's or an episode's labels only hide it
    /// (catalog.md#access).
    ///
    /// A work has [`LABELS_AT_MOST`], but merging two can leave it more:
    /// they're all kept, since one dropped could show what it hid. Such a
    /// work's labels can still be taken off, so it isn't stuck; nothing is
    /// added until it's back within the cap.
    pub async fn set_work_labels(&self, work: Uuid, labels: &[String]) -> Result<Option<Vec<String>>, CatalogError> {
        let labels = clean_each(labels)?;
        let mut tx = self.db.write().await?;
        if sqlx::query_scalar!(
            "SELECT 1 AS one FROM works WHERE id = ?1 AND (root_id = id OR kind IN ('season', 'episode'))",
            work
        )
        .fetch_optional(&mut *tx)
        .await?
        .is_none()
        {
            return Ok(None);
        }
        let had = sqlx::query_scalar!(
            "SELECT value FROM work_tags WHERE work_id = ?1 AND kind = 'label' ORDER BY position, value",
            work
        )
        .fetch_all(&mut *tx)
        .await?;
        if labels.len() > LABELS_AT_MOST && !labels.iter().all(|l| had.iter().any(|h| h.eq_ignore_ascii_case(l))) {
            return Err(invalid("labels", "catalog.invalid.tooManyLabels"));
        }
        if had == labels {
            return Ok(Some(labels));
        }
        sqlx::query!("DELETE FROM work_tags WHERE work_id = ?1 AND kind = 'label'", work).execute(&mut *tx).await?;
        for (position, label) in labels.iter().enumerate() {
            let position = i64::try_from(position).unwrap_or(i64::MAX);
            sqlx::query!(
                "INSERT INTO work_tags (work_id, kind, value, position) VALUES (?1, 'label', ?2, ?3)",
                work,
                label,
                position
            )
            .execute(&mut *tx)
            .await?;
        }
        let seq = next_seq(&mut tx).await?;
        sqlx::query!("UPDATE works SET seq = ?2 WHERE id = ?1", work, seq).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(Some(labels))
    }

    /// The work `copy` is a copy of now, if it's there: a copy's work may
    /// have been merged into another since it was read.
    pub async fn work_of_copy(&self, copy: Uuid) -> Result<Option<Uuid>, CatalogError> {
        Ok(sqlx::query_scalar!(r#"SELECT work_id AS "work!: Uuid" FROM copies WHERE id = ?1"#, copy)
            .fetch_optional(self.db.read())
            .await?)
    }

    /// Whether `access` sees `work`: one of its libraries, and every rule.
    /// A work it doesn't see answers as if there were no such work.
    pub async fn sees(&self, access: &Access, work: Uuid) -> Result<bool, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        Ok(sqlx::query_scalar!(
            r#"SELECT 1 AS "one!: i64" FROM works w
               WHERE w.id = ?1
                 AND (?2 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                            AND v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                 AND (?3 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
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
          SELECT (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?3, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?3, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))"#,
            work,
            libraries,
            rules
        )
        .fetch_optional(self.db.read())
        .await?
        .is_some())
    }

    /// Those of `works` that `access` sees, by [`Catalog::sees`]'s rules,
    /// in one query.
    pub async fn sees_all(&self, access: &Access, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        self.seen_among(access.libraries_json(), access.rules_json(), works).await
    }

    /// Those of `works` in one of `libraries` that `rules` allow, both as
    /// an access binds them.
    async fn seen_among(
        &self,
        libraries: Option<String>,
        rules: Option<String>,
        works: &[Uuid],
    ) -> Result<HashSet<Uuid>, CatalogError> {
        if works.is_empty() {
            return Ok(HashSet::new());
        }
        let ids = crate::ids_json(works);
        let seen = sqlx::query_scalar!(
            r#"SELECT w.id AS "id!: Uuid" FROM works w
               WHERE w.id IN (SELECT unhex(value) FROM json_each(?1))
                 AND (?2 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                            AND v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                 AND (?3 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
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
          SELECT (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?3, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?3, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))"#,
            ids,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(seen.into_iter().collect())
    }

    /// Those of `works` that `access`'s rules allow, whatever libraries
    /// they're in: for what's still to come, which has no place in one.
    pub async fn allowed(&self, access: &Access, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        if access.rules().is_empty() {
            return Ok(works.iter().copied().collect());
        }
        self.seen_among(None, access.rules_json(), works).await
    }

    /// [`Catalog::sees_all`], counting a work whose copies in the libraries
    /// `access` sees are hidden as gone (catalog.md#when-works-go): for the
    /// day their record is kept, a download made of one stays.
    pub async fn keeps_all(&self, access: &Access, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        if works.is_empty() {
            return Ok(HashSet::new());
        }
        let ids = crate::ids_json(works);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let seen = sqlx::query_scalar!(
            r#"SELECT w.id AS "id!: Uuid" FROM works w
               WHERE w.id IN (SELECT unhex(value) FROM json_each(?1))
                 AND (?2 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                            AND v.library_id IN (SELECT unhex(value) FROM json_each(?2)))
                      OR EXISTS (SELECT 1 FROM copies hc JOIN copy_parts hp ON hp.copy_id = hc.id
                                 JOIN files hf ON hf.id = hp.file_id JOIN locations hl ON hl.id = hf.location_id
                                 WHERE hc.work_id = w.id AND hc.id IN (SELECT copy_id FROM hidden_copies)
                                   AND hl.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                 AND (?3 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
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
          SELECT (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?3, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?3, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))"#,
            ids,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(seen.into_iter().collect())
    }

    /// Which of `copies` `access` doesn't reach: each with a part in a
    /// library it doesn't see, or in a file with an episode its rules hide,
    /// so [`Catalog::work_to_play`] doesn't offer it; and with `gone_too`,
    /// each gone, whose library can't be told, unless it sees every one.
    /// An access that sees everything reaches them all. Their works
    /// are checked apart ([`Catalog::sees_all`]).
    pub async fn copies_out_of_reach(
        &self,
        access: &Access,
        copies: &[Uuid],
        gone_too: bool,
    ) -> Result<HashSet<Uuid>, CatalogError> {
        if copies.is_empty() || access.is_everything() {
            return Ok(HashSet::new());
        }
        let ids = crate::ids_json(copies);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let out_of_reach = sqlx::query_scalar!(
            r#"SELECT a.id AS "id!: Uuid" FROM (SELECT unhex(value) AS id FROM json_each(?1)) a
               LEFT JOIN copies c ON c.id = a.id
               WHERE (c.id IS NULL AND ?3 AND ?2 IS NOT NULL)
                  OR (?2 IS NOT NULL AND EXISTS (SELECT 1 FROM copy_parts q JOIN files g ON g.id = q.file_id
                             JOIN locations m ON m.id = g.location_id
                             WHERE q.copy_id = c.id
                               AND m.library_id NOT IN (SELECT unhex(value) FROM json_each(?2))))
                  OR (c.id IS NOT NULL AND NOT (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))))"#,
            ids,
            libraries,
            gone_too,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(out_of_reach.into_iter().collect())
    }

    /// How many top-level works (movies, shows…) `access` sees, and how
    /// many there are in every library.
    pub async fn seen_count(&self, access: &Access) -> Result<(i64, i64), CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let mut read = self.db.read().begin().await?;
        let seen = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM works w
               WHERE w.parent_id IS NULL
                 AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                             AND (?1 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?1))))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))"#,
            libraries,
            rules
        )
        .fetch_one(&mut *read)
        .await?;
        let all = sqlx::query_scalar!(
            r#"SELECT COUNT(DISTINCT work_id) AS "n!: i64" FROM library_works WHERE parent_id IS NULL"#
        )
        .fetch_one(&mut *read)
        .await?;
        Ok((seen, all))
    }

    /// Each of `works` that's there, as "Check a title" reads it, in the
    /// order given: the works search found for the person asking.
    pub async fn works_checked(&self, works: &[Uuid]) -> Result<Vec<WorkChecked>, CatalogError> {
        let mut read = self.db.read().begin().await?;
        let files = Files::read(&mut read, Some(works)).await?;
        let mut checked = Vec::with_capacity(works.len());
        for &work in works {
            let Some(mut found) = work_checked(&mut read, work).await? else { continue };
            for copy in files.copies(work) {
                let mut others = Vec::new();
                for other in files.others(work, copy) {
                    others.extend(work_checked(&mut read, other).await?);
                }
                found.files.push(FileChecked { library: copy.library, here: copy.here, others });
            }
            checked.push(found);
        }
        Ok(checked)
    }

    /// Works out every rated work's age again: at start, so ages follow a
    /// changed table (ratings/). Returns how many changed.
    pub async fn rate_all(&self) -> Result<u64, CatalogError> {
        let mut tx = self.db.write().await?;
        let changed = rate_where(&mut tx, None).await?;
        tx.commit().await?;
        Ok(changed)
    }

    /// Says which country `work`'s rating was given in (Plex's `gb/15` is
    /// Britain's), as an edit brought it, and works out its age again.
    /// Whether it changed anything: false for a work gone, or one whose
    /// rating was given in that country already.
    pub async fn set_rating_country(&self, work: Uuid, country: &str) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        let changed = set_rating_country(&mut tx, work, country).await?;
        if changed {
            tx.commit().await?;
        }
        Ok(changed)
    }
}

/// `work` as "Check a title" reads it, but for its files.
async fn work_checked(read: &mut sqlx::SqliteConnection, work: Uuid) -> Result<Option<WorkChecked>, CatalogError> {
    let Some(row) = sqlx::query!(
        r#"SELECT w.id AS "id!: Uuid", w.title, w.year, w.kind, w.content_rating, w.min_age
               FROM works w WHERE w.id = ?1"#,
        work
    )
    .fetch_optional(&mut *read)
    .await?
    else {
        return Ok(None);
    };
    // A season's, an episode's or an extra's are its top-level
    // work's, as the rules read them.
    let labels = sqlx::query_scalar!(
        "SELECT t.value FROM works w JOIN work_tags t ON t.work_id = w.root_id AND t.kind = 'label'
             WHERE w.id = ?1 ORDER BY t.position, t.value",
        row.id
    )
    .fetch_all(&mut *read)
    .await?;
    let own_labels = sqlx::query_scalar!(
        "SELECT t.value FROM works w JOIN work_tags t ON t.work_id IN (w.id, w.parent_id)
                 AND t.work_id <> w.root_id AND t.kind = 'label'
             WHERE w.id = ?1 ORDER BY t.position, t.value",
        row.id
    )
    .fetch_all(&mut *read)
    .await?;
    let in_libraries = sqlx::query!(
        r#"SELECT b.id AS "id!: Uuid", b.name, b.kind FROM library_works lw
               JOIN libraries b ON b.id = lw.library_id
               WHERE lw.work_id = ?1 ORDER BY b.position, b.name"#,
        row.id
    )
    .fetch_all(&mut *read)
    .await?
    .into_iter()
    .map(|b| Library { id: b.id, name: b.name, kind: b.kind })
    .collect();
    Ok(Some(WorkChecked {
        id: row.id,
        title: row.title,
        year: row.year,
        content_rating: row.content_rating,
        access: WorkAccess {
            kind: row.kind,
            min_age: row.min_age.and_then(|a| u8::try_from(a).ok()),
            labels,
            own_labels,
        },
        libraries: in_libraries,
        files: Vec::new(),
    }))
}

/// [`Catalog::set_rating_country`] in the caller's transaction.
pub(crate) async fn set_rating_country(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    work: Uuid,
    country: &str,
) -> Result<bool, CatalogError> {
    let country = country.to_ascii_uppercase();
    let seq = next_seq(tx).await?;
    let changed = sqlx::query!(
        "UPDATE works SET rating_country = ?2, revision = revision + 1, seq = ?3
             WHERE id = ?1 AND rating_country IS NOT ?2",
        work,
        country,
        seq
    )
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if changed == 0 {
        return Ok(false);
    }
    rate(tx, work).await?;
    Ok(true)
}

/// Works out `work`'s age from its rating, and its children's, which take
/// their show's.
pub(crate) async fn rate(tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>, work: Uuid) -> Result<(), CatalogError> {
    // A season or episode goes by its show, whatever it says itself.
    let root = sqlx::query_scalar!(r#"SELECT root_id AS "r!: Uuid" FROM works WHERE id = ?1"#, work)
        .fetch_optional(&mut **tx)
        .await?
        .unwrap_or(work);
    rate_where(tx, Some(root)).await?;
    Ok(())
}

/// Works out the ages of `work` (or of every rated work, and every one
/// with an age it no longer has a rating for); how many changed.
async fn rate_where(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    work: Option<Uuid>,
) -> Result<u64, CatalogError> {
    let country = sqlx::query_scalar!("SELECT country FROM catalog_defaults WHERE id = 1").fetch_one(&mut **tx).await?;
    let rows = sqlx::query!(
        r#"SELECT id AS "id!: Uuid", kind, content_rating, rating_country, min_age FROM works
           WHERE (?1 IS NULL AND parent_id IS NULL AND (content_rating IS NOT NULL OR min_age IS NOT NULL))
              OR id = ?1"#,
        work
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut changed = 0;
    let mut tops = BTreeSet::new();
    for row in rows {
        let age = row
            .content_rating
            .as_deref()
            .and_then(|rating| crate::ratings::age_of(rating, row.rating_country.as_deref(), &country, &row.kind))
            .filter(|_| !AGE_EXEMPT.contains(&row.kind.as_str()))
            .map(i64::from);
        if age != row.min_age {
            sqlx::query!("UPDATE works SET min_age = ?2 WHERE id = ?1", row.id, age).execute(&mut **tx).await?;
            changed += 1;
        }
        tops.insert((row.id, age));
    }
    // A show's seasons and episodes go by it.
    for (top, age) in tops {
        changed += sqlx::query!(
            "UPDATE works SET min_age = ?2 WHERE root_id = ?1 AND id != ?1 AND min_age IS NOT ?2",
            top,
            age
        )
        .execute(&mut **tx)
        .await?
        .rows_affected();
    }
    Ok(changed)
}

/// Works out again the ages of works rated without a country, which read
/// the server's: when its country changes. An age changed takes the
/// catalog's next change number, so what's built from works' ages (search's
/// index of slips) is built again.
pub(crate) async fn rate_countryless(tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>) -> Result<(), CatalogError> {
    let works = sqlx::query_scalar!(
        r#"SELECT id AS "id!: Uuid" FROM works
           WHERE parent_id IS NULL AND content_rating IS NOT NULL AND (rating_country IS NULL OR rating_country = '')"#
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut changed = 0;
    for work in works {
        changed += rate_where(tx, Some(work)).await?;
    }
    if changed > 0 {
        next_seq(tx).await?;
    }
    Ok(())
}

/// Files that go to other titles, or are new, and the labels that go with
/// them ([`labels_follow`]). A scan has one for all its files, which it
/// writes a few at a time ([`Catalog::regroup`]), so that what each title
/// keeps doesn't go by their order.
#[derive(Debug, Default)]
pub struct Moves {
    pub files: HashSet<Uuid>,
    /// The titles one of them is still in: its own, though another isn't.
    pub(crate) stay: HashSet<(Uuid, Uuid)>,
    /// Labels a title has from one of them: not from when it held a file
    /// that leaves it after.
    came: HashSet<(Uuid, String)>,
}

impl Moves {
    /// The files of `copy` alone.
    pub(crate) async fn of(tx: &mut Transaction<'static, Sqlite>, copy: Uuid) -> Result<Self, CatalogError> {
        let mut moves = Self::default();
        moves.add(tx, copy).await?;
        Ok(moves)
    }

    /// The files of `copy` too.
    pub(crate) async fn add(&mut self, tx: &mut Transaction<'static, Sqlite>, copy: Uuid) -> Result<(), CatalogError> {
        let files = sqlx::query_scalar!(r#"SELECT file_id AS "f!: Uuid" FROM copy_parts WHERE copy_id = ?1"#, copy)
            .fetch_all(&mut **tx)
            .await?;
        self.files.extend(files);
        Ok(())
    }

    /// The files of `copy`, which may move again: with every label of the
    /// title they're in, which they may have brought there.
    pub(crate) async fn again(
        &mut self,
        tx: &mut Transaction<'static, Sqlite>,
        copy: Uuid,
    ) -> Result<(), CatalogError> {
        self.came.clear();
        self.add(tx, copy).await
    }

    /// Whether `work` (a show or a season by its episodes) has no files but
    /// these: it's new, or was kept without any.
    pub(crate) async fn alone(&self, tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<bool, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT DISTINCT p.file_id AS "file!: Uuid", w.id AS "work!: Uuid"
               FROM works w JOIN visible_copies c ON c.work_id = w.id JOIN copy_parts p ON p.copy_id = c.id
               WHERE w.id = ?1 OR w.parent_id = ?1 OR w.root_id = ?1"#,
            work
        )
        .fetch_all(&mut **tx)
        .await?;
        Ok(rows.iter().all(|r| self.files.contains(&r.file) && !self.stay.contains(&(r.file, r.work))))
    }
}

/// One of `moves` left the title `from` for `to`: a title with no files of
/// its own (one split off, or one kept without any) keeps the labels `from`
/// had (catalog.md#identity-and-ids). One with files of its own has its own
/// labels, and `from` keeps its. An episode's go with it, and to another
/// show, its season's and its show's too. In the transaction that moves the
/// copy.
pub(crate) async fn labels_follow(
    tx: &mut Transaction<'static, Sqlite>,
    from: Uuid,
    to: Uuid,
    moves: &mut Moves,
    seq: i64,
) -> Result<(), CatalogError> {
    let labeled = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM works f JOIN work_tags t ON t.work_id IN (f.id, f.parent_id, f.root_id)
                          WHERE f.id = ?1 AND t.kind = 'label') AS "labeled!: bool""#,
        from
    )
    .fetch_one(&mut **tx)
    .await?;
    if from == to || !labeled {
        return Ok(());
    }
    let shows = sqlx::query!(
        r#"SELECT f.root_id AS "from!: Uuid", t.root_id AS "to!: Uuid", f.parent_id AS "from_season?: Uuid",
                  t.parent_id AS "to_season?: Uuid"
           FROM works f JOIN works t ON t.id = ?2 AND t.root_id <> f.root_id WHERE f.id = ?1 AND f.kind = 'episode'"#,
        from,
        to
    )
    .fetch_optional(&mut **tx)
    .await?;
    let mut places = vec![(from, to)];
    if let Some(shows) = shows {
        places.push((shows.from, shows.to));
        places.extend(shows.from_season.zip(shows.to_season));
    }
    for (from, to) in places {
        if !moves.alone(tx, to).await? {
            continue;
        }
        let came: Vec<&str> = moves.came.iter().filter(|(work, _)| *work == from).map(|(_, l)| l.as_str()).collect();
        let labels = labels_too(tx, from, to, &came).await?;
        moves.came.extend(labels.into_iter().map(|label| (to, label)));
        sqlx::query!("UPDATE works SET seq = max(seq, ?2) WHERE id = ?1", to, seq).execute(&mut **tx).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_trimmed_kept_once_and_checked() {
        let given = ["  Scary ".to_owned(), "scary".to_owned(), "Family Night".to_owned()];
        assert_eq!(clean_labels(&given).unwrap(), ["Scary", "Family Night"]);
        assert!(clean_labels(&[" ".to_owned()]).is_err());
        assert!(clean_labels(&["a".repeat(LABEL_AT_MOST + 1)]).is_err());
        assert!(clean_labels(&["bad\nlabel".to_owned()]).is_err());
        let many: Vec<String> = (0..=LABELS_AT_MOST).map(|n| format!("label {n}")).collect();
        assert!(clean_labels(&many).is_err());
    }
}
