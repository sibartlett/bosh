//! People and their credits (catalog.md#people): what matching writes of
//! who's in a work and who made it, each person once by their provider id
//! with a photo fetched into the blob store as works' pictures are, and
//! what a work's page and a person's page read.
//!
//! A person's biography, dates and birthplace aren't in a work's credits:
//! they're fetched when their page is first opened ([`Catalog::person_to_fetch`]).
//! A person's works are those of theirs in a library, as every listing's
//! are (catalog.md#access).

use std::collections::HashMap;

use context::Context;
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::artwork::{FETCH_AGAIN_AT_MOST, FETCH_AGAIN_FOR_GOOD, fetch_again_after};
use crate::{Access, Catalog, CatalogError, Picture, next_seq};

/// A provider's credit, to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCredit {
    /// The provider's own id for the person.
    pub person: String,
    pub name: String,
    /// `cast`, `director`, `writer`, `producer`, `composer`…
    pub role: String,
    pub character: Option<String>,
    pub order: i64,
    /// Where their photo is.
    pub photo_url: Option<String>,
}

/// A credit, as a work's page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credit {
    pub person: Uuid,
    pub name: String,
    pub role: String,
    /// Whom they play; empty for crew.
    pub character: String,
    /// Their photo, once fetched.
    pub photo: Option<Picture>,
}

/// A person, as their page shows them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonDetail {
    pub id: Uuid,
    pub name: String,
    pub biography: Option<String>,
    pub born: Option<String>,
    pub died: Option<String>,
    pub birthplace: Option<String>,
    pub photo: Option<Picture>,
}

/// A person's part in one of their works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonWork {
    pub work: Uuid,
    /// The work's date or year, for newest first.
    pub date: Option<String>,
    /// Their roles in it, with whom they play for cast.
    pub roles: Vec<(String, String)>,
}

/// A person a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonFound {
    pub id: Uuid,
    pub name: String,
    /// How many works in a library they're credited in.
    pub works: i64,
    /// The role they have in the most of them.
    pub role: String,
    pub photo: Option<Picture>,
}

/// A person whose facts are to be fetched from a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonToFetch {
    pub id: Uuid,
    pub provider: String,
    /// The provider's own id for them.
    pub provider_id: String,
    /// The language their text is fetched in.
    pub language: String,
}

/// What a provider says of a person, to write.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PersonFacts {
    pub ids: Vec<(String, String)>,
    pub name: String,
    pub biography: Option<String>,
    pub born: Option<String>,
    pub died: Option<String>,
    pub birthplace: Option<String>,
    pub photo_url: Option<String>,
}

/// A person's photo to fetch, as it was when it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoToFetch {
    pub person: Uuid,
    pub url: String,
}

/// A movie matched before its credits were fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithoutCredits {
    pub id: Uuid,
    pub kind: String,
    /// Its provider ids.
    pub ids: Vec<(String, String)>,
    pub revision: i64,
    /// The language and country to ask for it in: a library's that holds
    /// it in the language its text is in (one in the country its age
    /// rating is for first, then the one asked about), so catching up its
    /// credits leaves its text's language, and its rating's country where
    /// a library there still holds it, as they are. Where no library holds
    /// it in that language any more, still its text's language, in the
    /// country of the one asked about; the one asked about's language only
    /// for a movie whose text's language isn't known.
    pub language: String,
    pub country: String,
}

impl Catalog {
    /// `work`'s credits: cast in order, then crew by role and order.
    pub async fn credits(&self, work: Uuid) -> Result<Vec<Credit>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT c.person_id AS "person!: Uuid", p.name, c.role, c.character, p.photo
               FROM credits c JOIN people p ON p.id = c.person_id
               WHERE c.work_id = ?1
               ORDER BY c.role != 'cast', CASE c.role WHEN 'cast' THEN 0 WHEN 'director' THEN 1 WHEN 'writer' THEN 2
                        WHEN 'producer' THEN 3 ELSE 4 END, c.role, c.position, p.sort_name"#,
            work
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| Credit {
                person: r.person,
                name: r.name,
                role: r.role,
                character: r.character,
                photo: r.photo.as_deref().and_then(photo_of),
            })
            .collect())
    }

    /// The person `id`, if there is one.
    pub async fn person(&self, id: Uuid) -> Result<Option<PersonDetail>, CatalogError> {
        let row = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", name, biography, born, died, birthplace, photo FROM people WHERE id = ?1"#,
            id
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|r| PersonDetail {
            id: r.id,
            name: r.name,
            biography: r.biography,
            born: r.born,
            died: r.died,
            birthplace: r.birthplace,
            photo: r.photo.as_deref().and_then(photo_of),
        }))
    }

    /// The person's photo, once fetched.
    pub async fn person_photo(&self, id: Uuid) -> Result<Option<Picture>, CatalogError> {
        let photo = sqlx::query_scalar!("SELECT photo FROM people WHERE id = ?1", id)
            .fetch_optional(self.db.read())
            .await?
            .flatten();
        Ok(photo.as_deref().and_then(photo_of))
    }

    /// The photo of the person called `name`, exactly, of those credited in
    /// a work `access` sees: with several of the name, the one with a photo
    /// credited in the most such works.
    pub async fn person_photo_named(&self, access: &Access, name: &str) -> Result<Option<Picture>, CatalogError> {
        // `sort_name` is the name itself, and has the index.
        let named = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", photo AS "photo!: String" FROM people
               WHERE sort_name = ?1 AND photo IS NOT NULL ORDER BY id"#,
            name
        )
        .fetch_all(self.db.read())
        .await?;
        if named.is_empty() {
            return Ok(None);
        }
        let ids: Vec<Uuid> = named.iter().map(|p| p.id).collect();
        let works = self.people_counts(access, &ids).await?;
        let seen = named.iter().filter_map(|p| Some((works.get(&p.id)?, p)));
        Ok(seen.max_by_key(|(works, _)| **works).and_then(|(_, p)| photo_of(&p.photo)))
    }

    /// `person`'s works that `access` sees, newest first, with their part
    /// in each.
    pub async fn person_works(&self, access: &Access, person: Uuid) -> Result<Vec<PersonWork>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query!(
            r#"SELECT c.work_id AS "work!: Uuid", COALESCE(w.date, CAST(w.year AS TEXT)) AS "date?: String",
                      c.role, c.character
               FROM credits c JOIN works w ON w.id = c.work_id
               WHERE c.person_id = ?1
                 AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                             AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               ORDER BY COALESCE(w.date, CAST(w.year AS TEXT)) DESC, w.id, c.role != 'cast', c.role, c.position"#,
            person,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        let mut works: Vec<PersonWork> = Vec::new();
        for row in rows {
            if works.last().is_none_or(|w| w.work != row.work) {
                works.push(PersonWork { work: row.work, date: row.date, roles: Vec::new() });
            }
            if let Some(work) = works.last_mut() {
                work.roles.push((row.role, row.character));
            }
        }
        Ok(works)
    }

    /// How many works `access` sees each of `people` is credited in.
    pub async fn people_counts(&self, access: &Access, people: &[Uuid]) -> Result<HashMap<Uuid, i64>, CatalogError> {
        let wanted = crate::ids_json(people);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        Ok(sqlx::query!(
            r#"SELECT c.person_id AS "person!: Uuid", COUNT(DISTINCT c.work_id) AS "works!: i64"
               FROM credits c JOIN works w ON w.id = c.work_id
               WHERE c.person_id IN (SELECT unhex(value) FROM json_each(?1))
                 AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                             AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               GROUP BY c.person_id"#,
            wanted,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| (r.person, r.works))
        .collect())
    }

    /// People whose name has a word starting with `query` (folded for
    /// case), credited in a work `access` sees: those in the most such
    /// works first, at most `limit`.
    pub async fn find_people(
        &self,
        access: &Access,
        query: &str,
        limit: u32,
    ) -> Result<Vec<PersonFound>, CatalogError> {
        let words: Vec<String> = crate::search::fold(query);
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let words = serde_json::Value::from(words).to_string();
        let limit = i64::from(limit);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        // Each word searched for starts a word of the name, both folded;
        // the credits counted are those of works the profile sees.
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", name, photo, works AS "works!: i64", role AS "role!: String"
               FROM (SELECT p.id, p.name, p.photo, p.sort_name,
                            (SELECT COUNT(DISTINCT c.work_id) FROM credits c JOIN works w ON w.id = c.work_id
                             WHERE c.person_id = p.id
                               AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                             AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3))))
                               AND (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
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
          SELECT (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?4, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?4, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))) AS works,
                            (SELECT c.role FROM credits c JOIN works w ON w.id = c.work_id
                             WHERE c.person_id = p.id
                               AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                             AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3))))
                               AND (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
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
          SELECT (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?4, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?4, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
                             GROUP BY c.role ORDER BY COUNT(DISTINCT c.work_id) DESC, c.role != 'cast', c.role
                             LIMIT 1) AS role
                     FROM people p
                     WHERE NOT EXISTS (SELECT 1 FROM json_each(?1) q WHERE instr(p.folded, ' ' || q.value) = 0))
               WHERE works > 0
               ORDER BY works DESC, sort_name, id LIMIT ?2"#,
            words,
            limit,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| PersonFound {
                id: r.id,
                name: r.name,
                works: r.works,
                role: r.role,
                photo: r.photo.as_deref().and_then(photo_of),
            })
            .collect())
    }

    /// The person `id`, if their facts haven't been fetched yet: by which
    /// provider id, and in the language of a work they're in.
    pub async fn person_to_fetch(&self, id: Uuid) -> Result<Option<PersonToFetch>, CatalogError> {
        let row = sqlx::query!(
            r#"SELECT p.id AS "id!: Uuid", i.provider, i.value, p.language FROM people p
               JOIN person_ids i ON i.person_id = p.id
               WHERE p.id = ?1 AND p.refreshed IS NULL AND i.provider = 'tmdb'"#,
            id
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|r| PersonToFetch { id: r.id, provider: r.provider, provider_id: r.value, language: r.language }))
    }

    /// Writes what a provider says of `person`, except what the owner set.
    pub async fn write_person(&self, person: Uuid, facts: &PersonFacts) -> Result<bool, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let Some(sources) = sqlx::query_scalar!("SELECT field_sources FROM people WHERE id = ?1", person)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(false);
        };
        let owners = |field: &str| sources_of(&sources).contains(&field.to_owned());
        let seq = next_seq(&mut tx).await?;
        let name = (!owners("name")).then_some(facts.name.as_str());
        let folded = name.map(folded);
        let biography = (!owners("biography")).then_some(facts.biography.as_deref()).flatten();
        sqlx::query!(
            "UPDATE people SET name = coalesce(?2, name), sort_name = coalesce(?2, sort_name),
                 biography = CASE WHEN ?7 THEN biography ELSE ?3 END, born = ?4, died = ?5, birthplace = ?6,
                 refreshed = ?8, seq = ?9, folded = coalesce(?10, folded)
             WHERE id = ?1",
            person,
            name,
            biography,
            facts.born,
            facts.died,
            facts.birthplace,
            owners("biography"),
            now,
            seq,
            folded
        )
        .execute(&mut *tx)
        .await?;
        if let Some(url) = &facts.photo_url {
            set_photo_url(&mut tx, person, url).await?;
        }
        for (provider, value) in &facts.ids {
            sqlx::query!(
                "INSERT INTO person_ids (provider, value, person_id) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
                provider,
                value,
                person
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(true)
    }

    /// People's photos with an address and nothing fetched, in the order
    /// of their ids, after `after`, with the waits
    /// [`Catalog::artwork_to_fetch`] keeps for works' pictures, passing over
    /// photos on the servers `hosts` names (those taken as down).
    pub async fn photos_to_fetch_past(
        &self,
        after: Option<Uuid>,
        hosts: &[String],
        limit: u32,
    ) -> Result<Vec<PhotoToFetch>, CatalogError> {
        let now = self.context.now_ms();
        let longest = context::ms(FETCH_AGAIN_FOR_GOOD + FETCH_AGAIN_AT_MOST);
        let limit = i64::from(limit);
        let hosts = crate::artwork::host_patterns(hosts);
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", photo_url AS "url!" FROM people
               WHERE photo IS NULL AND photo_url IS NOT NULL
                 AND (photo_retry_at IS NULL OR photo_retry_at <= ?1 OR photo_retry_at > ?1 + ?4)
                 AND (?2 IS NULL OR id > ?2)
                 AND NOT EXISTS (SELECT 1 FROM json_each(?5) h WHERE photo_url LIKE h.value ESCAPE '\')
               ORDER BY id LIMIT ?3"#,
            now,
            after,
            limit,
            longest,
            hosts
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| PhotoToFetch { person: r.id, url: r.url }).collect())
    }

    /// How many photos due to be fetched are on the servers `hosts` names.
    pub async fn photos_waiting_on(&self, hosts: &[String]) -> Result<u64, CatalogError> {
        if hosts.is_empty() {
            return Ok(0);
        }
        let now = self.context.now_ms();
        let longest = context::ms(FETCH_AGAIN_FOR_GOOD + FETCH_AGAIN_AT_MOST);
        let hosts = crate::artwork::host_patterns(hosts);
        // Those due now, as `photos_to_fetch_past` would read them.
        let n = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM people
               WHERE photo IS NULL AND photo_url IS NOT NULL
                 AND (photo_retry_at IS NULL OR photo_retry_at <= ?2 OR photo_retry_at > ?2 + ?3)
                 AND EXISTS (SELECT 1 FROM json_each(?1) h WHERE photo_url LIKE h.value ESCAPE '\')"#,
            hosts,
            now,
            longest
        )
        .fetch_one(self.db.read())
        .await?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// `photo` was fetched into the blob store as `hash`; `false` when the
    /// person's photo changed or went since it was read.
    pub async fn photo_fetched(&self, photo: &PhotoToFetch, hash: &str) -> Result<bool, CatalogError> {
        let blob = format!("blob:{hash}");
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let written = sqlx::query!(
            "UPDATE people SET photo = ?3, photo_tries = 0, photo_retry_at = NULL, seq = ?4
             WHERE id = ?1 AND photo_url = ?2 AND photo IS NULL",
            photo.person,
            photo.url,
            blob,
            seq
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if written == 0 {
            return Ok(false);
        }
        tx.commit().await?;
        Ok(true)
    }

    /// `photo` couldn't be fetched: tried again later, as a work's picture
    /// is. Returns how many times in a row; 0 when it changed meanwhile.
    pub async fn photo_later(&self, photo: &PhotoToFetch, for_good: bool) -> Result<u32, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let Some(tries) = sqlx::query_scalar!(
            r#"SELECT photo_tries AS "tries!: i64" FROM people WHERE id = ?1 AND photo_url = ?2 AND photo IS NULL"#,
            photo.person,
            photo.url
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(0);
        };
        let tries = u32::try_from(tries.saturating_add(1)).unwrap_or(u32::MAX);
        let wait = if for_good { FETCH_AGAIN_FOR_GOOD } else { fetch_again_after(tries) };
        let retry_at = now.saturating_add(context::ms(wait));
        sqlx::query!(
            "UPDATE people SET photo_tries = ?2, photo_retry_at = ?3 WHERE id = ?1",
            photo.person,
            tries,
            retry_at
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(tries)
    }

    /// The provider has no credits to give for `work` (it doesn't know it
    /// any more, or its answer can't be read): it isn't asked again
    /// until the work is refreshed.
    pub async fn credits_not_found(&self, work: Uuid) -> Result<(), CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        sqlx::query!("UPDATE works SET credits_refreshed = ?2 WHERE id = ?1", work, now).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Movies in `library` matched before credits were fetched, after
    /// `after`, in the order of their ids, each with the language and
    /// country to ask for it in ([`WithoutCredits`]).
    pub async fn works_without_credits(
        &self,
        library: Uuid,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<WithoutCredits>, CatalogError> {
        let limit = i64::from(limit);
        let mut read = self.db.read().begin().await?;
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.revision,
                      COALESCE(held.language, NULLIF(w.language, ''), this.language) AS "language!: String",
                      COALESCE(held.country, this.country) AS "country!: String"
               FROM works w
               JOIN libraries this ON this.id = ?1
               LEFT JOIN libraries held ON held.id = (
                   SELECT l.id FROM library_works o JOIN libraries l ON l.id = o.library_id
                   WHERE o.work_id = w.id AND l.language = w.language
                   ORDER BY l.country IS NOT w.rating_country, l.id != ?1, l.id LIMIT 1)
               WHERE w.origin = 'provider' AND w.credits_refreshed IS NULL AND w.kind = 'movie'
                 AND w.refresh_locked = 0
                 AND EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = w.id AND lw.library_id = ?1)
                 AND (?2 IS NULL OR w.id > ?2)
               ORDER BY w.id LIMIT ?3"#,
            library,
            after,
            limit
        )
        .fetch_all(&mut *read)
        .await?;
        let mut works = Vec::with_capacity(rows.len());
        for row in rows {
            let ids = crate::matched::ids_of(&mut read, row.id).await?;
            works.push(WithoutCredits {
                id: row.id,
                kind: row.kind,
                ids,
                revision: row.revision,
                language: row.language,
                country: row.country,
            });
        }
        Ok(works)
    }
}

/// The picture in a `blob:<sha256>`.
fn photo_of(blob: &str) -> Option<Picture> {
    let hash = blob.strip_prefix("blob:")?;
    Some(Picture { kind: "photo".into(), hash: hash.to_owned(), width: None, height: None, tone: None })
}

/// The fields the owner set, from a `field_sources` value.
fn sources_of(field_sources: &str) -> Vec<String> {
    match serde_json::from_str::<serde_json::Value>(field_sources) {
        Ok(serde_json::Value::Object(map)) => {
            map.into_iter().filter(|(_, v)| v.as_str() == Some("owner")).map(|(k, _)| k).collect()
        }
        _ => Vec::new(),
    }
}

/// Sets `person`'s photo's address: a new one is fetched again.
async fn set_photo_url(tx: &mut Transaction<'static, Sqlite>, person: Uuid, url: &str) -> Result<(), CatalogError> {
    sqlx::query!(
        "UPDATE people SET photo_url = ?2, photo = NULL, photo_tries = 0, photo_retry_at = NULL
         WHERE id = ?1 AND photo_url IS NOT ?2",
        person,
        url
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A name folded as search folds it, each word after a space: " zoe saldana ".
fn folded(name: &str) -> String {
    let words = crate::search::fold(name);
    format!(" {} ", words.join(" "))
}

/// Writes `credits` as `work`'s provider's, in place of those it had from
/// providers (the owner's stay), each person found by `provider`'s id for
/// them or added. A person's name follows their credits until their own
/// details are fetched, which name them from then on.
#[allow(clippy::too_many_arguments, reason = "one transaction's parts")]
pub(crate) async fn write_credits(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    work: Uuid,
    provider: &str,
    language: &str,
    credits: &[NewCredit],
    seq: i64,
    now: i64,
) -> Result<(), CatalogError> {
    sqlx::query!("DELETE FROM credits WHERE work_id = ?1 AND source = 'provider'", work).execute(&mut **tx).await?;
    for credit in credits {
        let found = sqlx::query_scalar!(
            r#"SELECT person_id AS "p!: Uuid" FROM person_ids WHERE provider = ?1 AND value = ?2"#,
            provider,
            credit.person
        )
        .fetch_optional(&mut **tx)
        .await?;
        let folded = folded(&credit.name);
        let person = match found {
            Some(person) => {
                sqlx::query!(
                    "UPDATE people SET name = ?2, sort_name = ?2, seq = ?3, folded = ?4
                     WHERE id = ?1 AND (name != ?2 OR folded != ?4) AND refreshed IS NULL
                       AND json_extract(field_sources, '$.name') IS NOT 'owner'",
                    person,
                    credit.name,
                    seq,
                    folded
                )
                .execute(&mut **tx)
                .await?;
                person
            }
            None => {
                let person = context.new_id();
                sqlx::query!(
                    "INSERT INTO people (id, name, sort_name, language, seq, folded) VALUES (?1, ?2, ?2, ?3, ?4, ?5)",
                    person,
                    credit.name,
                    language,
                    seq,
                    folded
                )
                .execute(&mut **tx)
                .await?;
                sqlx::query!(
                    "INSERT INTO person_ids (provider, value, person_id) VALUES (?1, ?2, ?3)",
                    provider,
                    credit.person,
                    person
                )
                .execute(&mut **tx)
                .await?;
                person
            }
        };
        if let Some(url) = &credit.photo_url {
            set_photo_url(tx, person, url).await?;
        }
        let character = credit.character.clone().unwrap_or_default();
        sqlx::query!(
            "INSERT INTO credits (work_id, person_id, role, character, position, source)
             VALUES (?1, ?2, ?3, ?4, ?5, 'provider') ON CONFLICT DO NOTHING",
            work,
            person,
            credit.role,
            character,
            credit.order
        )
        .execute(&mut **tx)
        .await?;
    }
    sqlx::query!("UPDATE works SET credits_refreshed = ?2 WHERE id = ?1", work, now).execute(&mut **tx).await?;
    Ok(())
}
