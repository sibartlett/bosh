//! What sidecars say (scanning.md#sidecars): an NFO beside a file gives
//! its work ids, taken as certain, and fields at `local` rank
//! (catalog.md#where-values-come-from). What the scan last read of each
//! file's NFO is kept in its `sidecars`, so one that hasn't changed isn't
//! read again.

use serde_json::{Map, Value};
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::matched::{kept_apart, merge, rank};
use crate::scanned::{Guess, availability, library_of_file, sort_title};
use crate::{Catalog, CatalogError, next_seq, now_ms};

/// The NFO a file takes, as the scan last read it: its size and times, to
/// tell when it changes, and what grouping takes of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NfoSidecar {
    /// In the location, as its files' paths are.
    pub path: String,
    pub size: i64,
    pub modified: Option<i64>,
    pub version: Option<String>,
    /// Its provider ids: (`tmdb`, `603`), (`imdb`, `tt0133093`).
    pub ids: Vec<(String, String)>,
    pub title: Option<String>,
    pub year: Option<i32>,
    pub edition: Option<String>,
}

/// What an NFO says of a work, beyond its ids.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LocalFields {
    pub title: Option<String>,
    pub original_title: Option<String>,
    pub summary: Option<String>,
    pub tagline: Option<String>,
    /// `YYYY-MM-DD`.
    pub date: Option<String>,
    pub year: Option<i64>,
    /// Each country's rating as the file gives them: (`GB`, `15`), or no
    /// country.
    pub content_ratings: Vec<(Option<String>, String)>,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    /// 0 to 10.
    pub rating: Option<f64>,
    /// Jellyfin's `<lockdata>`: no refresh from providers.
    pub locked: bool,
}

/// The fields an NFO can write, by their names in `field_sources`.
const LOCAL_FIELDS: &[&str] = &[
    "title",
    "original_title",
    "summary",
    "tagline",
    "date",
    "year",
    "content_rating",
    "genres",
    "studios",
    "audience_rating",
];

impl NfoSidecar {
    fn to_json(&self) -> Value {
        let mut entry = Map::new();
        entry.insert("kind".into(), "nfo".into());
        entry.insert("path".into(), self.path.clone().into());
        entry.insert("size".into(), self.size.into());
        entry.insert("modified".into(), self.modified.into());
        entry.insert("version".into(), self.version.clone().into());
        let ids = self.ids.iter().map(|(p, v)| Value::Array(vec![p.clone().into(), v.clone().into()])).collect();
        entry.insert("ids".into(), Value::Array(ids));
        entry.insert("title".into(), self.title.clone().into());
        entry.insert("year".into(), self.year.into());
        entry.insert("edition".into(), self.edition.clone().into());
        Value::Object(entry)
    }

    fn from_json(entry: &Value) -> Option<Self> {
        let text = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_owned);
        let ids = entry
            .get("ids")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|pair| Some((pair.get(0)?.as_str()?.to_owned(), pair.get(1)?.as_str()?.to_owned())))
            .collect();
        Some(Self {
            path: text("path")?,
            size: entry.get("size")?.as_i64()?,
            modified: entry.get("modified").and_then(Value::as_i64),
            version: text("version"),
            ids,
            title: text("title"),
            year: entry.get("year").and_then(Value::as_i64).and_then(|y| i32::try_from(y).ok()),
            edition: text("edition"),
        })
    }
}

/// The NFO a file's `sidecars` names, if it names one.
pub(crate) fn nfo_of(sidecars: &str) -> Option<NfoSidecar> {
    let Ok(Value::Array(entries)) = serde_json::from_str::<Value>(sidecars) else { return None };
    entries.iter().find(|e| e.get("kind").and_then(Value::as_str) == Some("nfo")).and_then(NfoSidecar::from_json)
}

/// `sidecars` with its NFO replaced by `nfo`, or taken out; what else it
/// names stays.
fn with_nfo(sidecars: &str, nfo: Option<&NfoSidecar>) -> String {
    let mut entries = match serde_json::from_str::<Value>(sidecars) {
        Ok(Value::Array(entries)) => entries,
        _ => Vec::new(),
    };
    entries.retain(|e| e.get("kind").and_then(Value::as_str) != Some("nfo"));
    entries.extend(nfo.map(NfoSidecar::to_json));
    Value::Array(entries).to_string()
}

impl Catalog {
    /// Records the NFO `file` takes now, or that it has none, and writes
    /// what it says on the work of the file's copy: its ids, which move the
    /// copy to the work that has them (or merge the two, when the copy is
    /// its work's only one), unless the owner chose the copy's work or keeps
    /// the two apart; and `fields`, at `local` rank, where the owner hasn't
    /// set them. An NFO that's gone, or says nothing (`fields` `None`),
    /// leaves its fields to providers, unless another of the work's files
    /// has an NFO still. A file the catalog doesn't have is skipped.
    pub async fn set_nfo(
        &self,
        file: Uuid,
        nfo: Option<&NfoSidecar>,
        fields: Option<&LocalFields>,
    ) -> Result<(), CatalogError> {
        let now = now_ms(&self.context);
        let mut tx = self.db.write().await?;
        let Some(sidecars) =
            sqlx::query_scalar!("SELECT sidecars FROM files WHERE id = ?1", file).fetch_optional(&mut *tx).await?
        else {
            return Ok(());
        };
        let written = with_nfo(&sidecars, nfo);
        sqlx::query!("UPDATE files SET sidecars = ?2 WHERE id = ?1", file, written).execute(&mut *tx).await?;
        let copy = sqlx::query!(
            r#"SELECT c.id AS "id!: Uuid", c.work_id AS "work!: Uuid", c.work_by_owner AS "by_owner!: bool", w.kind
               FROM copy_parts p JOIN copies c ON c.id = p.copy_id JOIN works w ON w.id = c.work_id
               WHERE p.file_id = ?1 AND c.origin = 'scanned' ORDER BY c.id LIMIT 1"#,
            file
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(copy) = copy else {
            tx.commit().await?;
            return Ok(());
        };
        let seq = next_seq(&mut tx).await?;
        let mut work = copy.work;
        if let Some(nfo) = nfo.filter(|nfo| !nfo.ids.is_empty() && !copy.by_owner) {
            work = self.take_ids(&mut tx, file, copy.id, copy.work, &copy.kind, nfo, seq, now).await?;
        }
        match fields {
            Some(fields) => {
                let country = sqlx::query_scalar!(
                    "SELECT b.country FROM files f JOIN locations l ON l.id = f.location_id
                     JOIN libraries b ON b.id = l.library_id WHERE f.id = ?1",
                    file
                )
                .fetch_one(&mut *tx)
                .await?;
                write_local(&mut tx, work, fields, &country, seq).await?;
            }
            None => {
                let others = sqlx::query_scalar!(
                    r#"SELECT f.sidecars FROM copies c JOIN copy_parts p ON p.copy_id = c.id
                       JOIN files f ON f.id = p.file_id
                       WHERE c.work_id = ?1 AND f.id != ?2 AND f.missing_since IS NULL"#,
                    work,
                    file
                )
                .fetch_all(&mut *tx)
                .await?;
                if !others.iter().any(|sidecars| nfo_of(sidecars).is_some()) {
                    drop_local(&mut tx, work, seq).await?;
                }
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// Gives `work` the ids `nfo` names, or moves `copy` to the work that
    /// has them: the work they name is found, or made when `work` has
    /// another id of the same provider. The work `copy` is in after.
    #[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
    async fn take_ids(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        file: Uuid,
        copy: Uuid,
        work: Uuid,
        kind: &str,
        nfo: &NfoSidecar,
        seq: i64,
        now: i64,
    ) -> Result<Uuid, CatalogError> {
        let has =
            sqlx::query!("SELECT provider, value FROM work_ids WHERE work_id = ?1", work).fetch_all(&mut **tx).await?;
        if nfo.ids.iter().all(|(p, v)| has.iter().any(|h| h.provider == *p && h.value == *v)) {
            return Ok(work);
        }
        let mut other = None;
        for (provider, value) in &nfo.ids {
            other = sqlx::query_scalar!(
                r#"SELECT work_id AS "w!: Uuid" FROM work_ids
                   WHERE provider = ?1 AND kind = ?2 AND value = ?3 AND work_id != ?4"#,
                provider,
                kind,
                value,
                work
            )
            .fetch_optional(&mut **tx)
            .await?;
            if other.is_some() {
                break;
            }
        }
        // Another id of a provider the NFO names: the work is another one.
        let differs = nfo.ids.iter().any(|(p, v)| has.iter().any(|h| h.provider == *p && h.value != *v));
        let into = match other {
            Some(into) => into,
            None if differs => {
                let library = library_of_file(tx, file).await?;
                let guess = Guess {
                    kind: guess_kind(kind),
                    title: nfo.title.clone().unwrap_or_default(),
                    year: nfo.year,
                    ids: nfo.ids.iter().filter_map(|(p, v)| Some((provider_name(p)?, v.clone()))).collect(),
                    edition: nfo.edition.clone(),
                };
                if guess.title.is_empty() || guess.ids.is_empty() {
                    return Ok(work);
                }
                self.work_for(tx, &library, &guess, None, None, seq, now).await?
            }
            None => {
                for (provider, value) in &nfo.ids {
                    sqlx::query!(
                        "INSERT INTO work_ids (provider, kind, value, work_id) VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT DO NOTHING",
                        provider,
                        kind,
                        value,
                        work
                    )
                    .execute(&mut **tx)
                    .await?;
                }
                sqlx::query!("UPDATE works SET revision = revision + 1, seq = ?2 WHERE id = ?1", work, seq)
                    .execute(&mut **tx)
                    .await?;
                return Ok(work);
            }
        };
        if into == work || kept_apart(tx, work, into).await? {
            return Ok(work);
        }
        let copies = sqlx::query_scalar!(r#"SELECT count(*) AS "n!: i64" FROM copies WHERE work_id = ?1"#, work)
            .fetch_one(&mut **tx)
            .await?;
        if copies == 1 && !differs {
            // The same work by the ids: what people have of it goes along.
            merge(tx, work, into, seq, now).await?;
        } else {
            sqlx::query!("UPDATE copies SET work_id = ?2, seq = ?3 WHERE id = ?1", copy, into, seq)
                .execute(&mut **tx)
                .await?;
            for changed in [work, into] {
                sqlx::query!("UPDATE works SET revision = revision + 1, seq = ?2 WHERE id = ?1", changed, seq)
                    .execute(&mut **tx)
                    .await?;
                availability(tx, changed, now).await?;
            }
        }
        Ok(into)
    }
}

/// The kinds a [`Guess`] names, as `'static`.
fn guess_kind(kind: &str) -> &'static str {
    match kind {
        "movie" => "movie",
        "show" => "show",
        "episode" => "episode",
        _ => "movie",
    }
}

/// The providers an NFO's ids are of, as `'static`.
fn provider_name(provider: &str) -> Option<&'static str> {
    match provider {
        "tmdb" => Some("tmdb"),
        "imdb" => Some("imdb"),
        "tvdb" => Some("tvdb"),
        "tvmaze" => Some("tvmaze"),
        _ => None,
    }
}

/// Writes `fields` on `work` at `local` rank, where what's there came from
/// a source `local` outranks or equals; the rating for `country`, else the
/// United States', else the first.
async fn write_local(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    fields: &LocalFields,
    country: &str,
    seq: i64,
) -> Result<(), CatalogError> {
    let current = sqlx::query!(
        r#"SELECT title, original_title, summary, tagline, date, year, content_rating, rating_country,
                  audience_rating, field_sources
           FROM works WHERE id = ?1"#,
        work
    )
    .fetch_one(&mut **tx)
    .await?;
    let mut sources = sources_of(&current.field_sources);
    let mut may = |field: &str, given: bool| -> bool {
        let source = sources.get(field).and_then(Value::as_str).unwrap_or("provider");
        let ok = given && rank(source) >= rank("local");
        if ok {
            sources.insert(field.into(), "local".into());
        }
        ok
    };
    let pick = |ok: bool, new: &Option<String>, old: Option<String>| if ok { new.clone() } else { old };
    let title = match &fields.title {
        Some(title) if may("title", true) => title.clone(),
        _ => current.title,
    };
    let original_title =
        pick(may("original_title", fields.original_title.is_some()), &fields.original_title, current.original_title);
    let summary = pick(may("summary", fields.summary.is_some()), &fields.summary, current.summary);
    let tagline = pick(may("tagline", fields.tagline.is_some()), &fields.tagline, current.tagline);
    let date = pick(may("date", fields.date.is_some()), &fields.date, current.date);
    let year = if may("year", fields.year.is_some()) { fields.year } else { current.year };
    let rating = if may("audience_rating", fields.rating.is_some()) { fields.rating } else { current.audience_rating };
    let content = {
        let of = |c: &str| fields.content_ratings.iter().find(|(country, _)| country.as_deref() == Some(c));
        of(country).or_else(|| of("US")).or(fields.content_ratings.first())
    };
    let (content_rating, rating_country) = match content {
        Some((rating_country, rating)) if may("content_rating", true) => (Some(rating.clone()), rating_country.clone()),
        _ => (current.content_rating, current.rating_country),
    };
    let tags = [
        ("genre", may("genres", !fields.genres.is_empty()), &fields.genres),
        ("studio", may("studios", !fields.studios.is_empty()), &fields.studios),
    ];
    let field_sources = Value::Object(sources).to_string();
    let sort = sort_title(&title);
    sqlx::query!(
        "UPDATE works SET title = ?2, sort_title = ?3, original_title = ?4, summary = ?5, tagline = ?6, date = ?7,
             year = ?8, content_rating = ?9, rating_country = ?10, audience_rating = ?11, field_sources = ?12,
             refresh_locked = ?13, revision = revision + 1, seq = ?14
         WHERE id = ?1",
        work,
        title,
        sort,
        original_title,
        summary,
        tagline,
        date,
        year,
        content_rating,
        rating_country,
        rating,
        field_sources,
        fields.locked,
        seq
    )
    .execute(&mut **tx)
    .await?;
    for (tag, ok, values) in tags {
        if !ok {
            continue;
        }
        sqlx::query!("DELETE FROM work_tags WHERE work_id = ?1 AND kind = ?2", work, tag).execute(&mut **tx).await?;
        for (position, value) in values.iter().enumerate() {
            let position = i64::try_from(position).unwrap_or(i64::MAX);
            sqlx::query!(
                "INSERT INTO work_tags (work_id, kind, value, position) VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING",
                work,
                tag,
                value,
                position
            )
            .execute(&mut **tx)
            .await?;
        }
    }
    Ok(())
}

/// Leaves `work`'s `local` fields to providers, which write them at their
/// next match or refresh; a work not yet identified keeps its title and
/// year, as names' (`generated`). Its lock from an NFO goes.
async fn drop_local(tx: &mut Transaction<'static, Sqlite>, work: Uuid, seq: i64) -> Result<(), CatalogError> {
    let row = sqlx::query!("SELECT origin, field_sources FROM works WHERE id = ?1", work).fetch_one(&mut **tx).await?;
    let mut sources = sources_of(&row.field_sources);
    for field in LOCAL_FIELDS {
        if sources.get(*field).and_then(Value::as_str) == Some("local") {
            if row.origin == "unidentified" && matches!(*field, "title" | "year") {
                sources.insert((*field).into(), "generated".into());
            } else {
                sources.remove(*field);
            }
        }
    }
    let field_sources = Value::Object(sources).to_string();
    sqlx::query!(
        "UPDATE works SET field_sources = ?2, refresh_locked = 0, revision = revision + 1, seq = ?3 WHERE id = ?1",
        work,
        field_sources,
        seq
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn sources_of(field_sources: &str) -> Map<String, Value> {
    match serde_json::from_str::<Value>(field_sources) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecars_keep_what_else_they_name() {
        let nfo = NfoSidecar {
            path: "Heat (1995)/Heat (1995).nfo".into(),
            size: 120,
            modified: Some(5),
            version: None,
            ids: vec![("tmdb".into(), "949".into())],
            title: Some("Heat".into()),
            year: Some(1995),
            edition: None,
        };
        let other = r#"[{"kind":"subtitle","path":"Heat (1995)/Heat (1995).en.srt"}]"#;
        let written = with_nfo(other, Some(&nfo));
        assert_eq!(nfo_of(&written), Some(nfo));
        assert!(written.contains("subtitle"));
        let without = with_nfo(&written, None);
        assert_eq!(nfo_of(&without), None);
        assert!(without.contains("subtitle"));
        assert_eq!(nfo_of("not json"), None);
        assert_eq!(nfo_of("[]"), None);
    }
}
