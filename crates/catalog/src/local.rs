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
    /// It gave fields ([`LocalFields`]): it's a movie's, more than a link.
    pub said: bool,
    /// Jellyfin's `<lockdata>`.
    pub locked: bool,
}

/// What an NFO says of a work, beyond its ids.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
    /// Jellyfin's `<lockdata>`: no refresh from providers.
    pub locked: bool,
}

/// What a file's name says its work is called, which a work not yet
/// identified takes again when its NFO goes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Named {
    pub title: String,
    pub year: Option<i32>,
}

/// The fields an NFO can write, by their names in `field_sources`. Its
/// audience rating isn't one: Top Rated is the providers', with their votes
/// (catalog.md).
const LOCAL_FIELDS: &[&str] =
    &["title", "original_title", "summary", "tagline", "date", "year", "content_rating", "genres", "studios"];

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
        entry.insert("said".into(), self.said.into());
        entry.insert("locked".into(), self.locked.into());
        Value::Object(entry)
    }

    fn from_json(entry: &Value) -> Option<Self> {
        let text = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_owned);
        let flag = |key: &str| entry.get(key).and_then(Value::as_bool).unwrap_or(false);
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
            said: flag("said"),
            locked: flag("locked"),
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

/// Whether two sets of ids name different works: another value of one
/// provider.
fn clash(a: &[(String, String)], b: &[(String, String)]) -> bool {
    a.iter().any(|(p, v)| b.iter().any(|(q, w)| p == q && v != w))
}

impl Catalog {
    /// Records the NFO `file` takes now, or that it has none, and writes
    /// what it says on the work of the file's copy: its ids, which move the
    /// copy to the work that has them (or merge the two, when the copy is
    /// its work's only one), unless the owner chose the copy's work or keeps
    /// the two apart, when the NFO, being another work's, writes nothing;
    /// and `fields`, at `local` rank, where the owner hasn't set them. An
    /// NFO that's gone, says nothing (`fields` `None`), or is another work's
    /// leaves the fields an NFO gave to providers, unless another of the
    /// work's files has one that said something; a work not yet identified
    /// takes `named` again. A file the catalog doesn't have is skipped.
    pub async fn set_nfo(
        &self,
        file: Uuid,
        nfo: Option<&NfoSidecar>,
        fields: Option<&LocalFields>,
        named: &Named,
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
        let mut work = Some(copy.work);
        if let Some(nfo) = nfo.filter(|nfo| !nfo.ids.is_empty()) {
            work = if copy.by_owner {
                let has = ids_of(&mut tx, copy.work).await?;
                (!clash(&nfo.ids, &has)).then_some(copy.work)
            } else {
                self.take_ids(&mut tx, file, copy.id, copy.work, &copy.kind, nfo, named, seq, now).await?
            };
        }
        // The work the copy is in now, which its NFO's fields are of, or
        // that they leave when its NFO is another work's.
        let now_in = work.unwrap_or(copy.work);
        let others = others_of(&mut tx, now_in, file).await?;
        match (work, fields) {
            (Some(work), Some(fields)) => {
                let country = sqlx::query_scalar!(
                    "SELECT b.country FROM files f JOIN locations l ON l.id = f.location_id
                     JOIN libraries b ON b.id = l.library_id WHERE f.id = ?1",
                    file
                )
                .fetch_one(&mut *tx)
                .await?;
                write_local(&mut tx, work, fields, &country, others.locked, named, seq).await?;
            }
            _ if !others.said => drop_local(&mut tx, now_in, Some(named), seq).await?,
            _ => {}
        }
        tx.commit().await?;
        Ok(())
    }

    /// Gives `work` the ids `nfo` names, or moves `copy` to the work that
    /// has them: the work they name is found, or made when `work` has
    /// another id of the same provider. The work `copy` is in after;
    /// `None` when the NFO names another work it can't go to, the owner
    /// keeping the two apart.
    #[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
    async fn take_ids(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        file: Uuid,
        copy: Uuid,
        work: Uuid,
        kind: &str,
        nfo: &NfoSidecar,
        named: &Named,
        seq: i64,
        now: i64,
    ) -> Result<Option<Uuid>, CatalogError> {
        let has = ids_of(tx, work).await?;
        if nfo.ids.iter().all(|id| has.contains(id)) {
            return Ok(Some(work));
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
        let mut differs = clash(&nfo.ids, &has);
        let into = match other {
            Some(into) => {
                // Two works whose ids disagree aren't one, whatever they share.
                differs |= clash(&has, &ids_of(tx, into).await?);
                into
            }
            None if differs => {
                let library = library_of_file(tx, file).await?;
                let guess = Guess {
                    kind: guess_kind(kind),
                    // A link names no title: the file's name stands in until
                    // the work is matched.
                    title: nfo.title.clone().unwrap_or_else(|| named.title.clone()),
                    year: if nfo.title.is_some() { nfo.year } else { named.year },
                    ids: nfo.ids.iter().filter_map(|(p, v)| Some((provider_name(p)?, v.clone()))).collect(),
                    edition: nfo.edition.clone(),
                };
                if guess.ids.is_empty() {
                    return Ok(None);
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
                return Ok(Some(work));
            }
        };
        if into == work {
            return Ok(Some(work));
        }
        if kept_apart(tx, work, into).await? {
            return Ok(None);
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
            // What the copy's NFO gave the work it left goes with it.
            if !others_of(tx, work, file).await?.said {
                drop_local(tx, work, None, seq).await?;
            }
        }
        Ok(Some(into))
    }
}

async fn ids_of(tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<Vec<(String, String)>, CatalogError> {
    Ok(sqlx::query!("SELECT provider, value FROM work_ids WHERE work_id = ?1", work)
        .fetch_all(&mut **tx)
        .await?
        .into_iter()
        .map(|row| (row.provider, row.value))
        .collect())
}

/// What the NFOs of `work`'s other files there say.
#[derive(Default)]
struct Others {
    /// One of them gave fields.
    said: bool,
    /// One of them locks the work.
    locked: bool,
}

async fn others_of(tx: &mut Transaction<'static, Sqlite>, work: Uuid, file: Uuid) -> Result<Others, CatalogError> {
    let sidecars = sqlx::query_scalar!(
        r#"SELECT f.sidecars FROM copies c JOIN copy_parts p ON p.copy_id = c.id
           JOIN files f ON f.id = p.file_id
           WHERE c.work_id = ?1 AND f.id != ?2 AND f.missing_since IS NULL"#,
        work,
        file
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut others = Others::default();
    for nfo in sidecars.iter().filter_map(|s| nfo_of(s)).filter(|nfo| nfo.said) {
        others.said = true;
        others.locked |= nfo.locked;
    }
    Ok(others)
}

/// The kinds a [`Guess`] names, as `'static`.
fn guess_kind(kind: &str) -> &'static str {
    match kind {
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
/// United States', else the first. A field an NFO gave before and this one
/// doesn't is left to providers. It's locked when this NFO or another of
/// its files' (`locked`) says so.
#[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
async fn write_local(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    fields: &LocalFields,
    country: &str,
    locked: bool,
    named: &Named,
    seq: i64,
) -> Result<(), CatalogError> {
    let current = sqlx::query!(
        r#"SELECT origin, title, original_title, summary, tagline, date, year, content_rating, rating_country,
                  field_sources
           FROM works WHERE id = ?1"#,
        work
    )
    .fetch_one(&mut **tx)
    .await?;
    let mut sources = sources_of(&current.field_sources);
    let content = {
        let of = |c: &str| fields.content_ratings.iter().find(|(country, _)| country.as_deref() == Some(c));
        of(country).or_else(|| of("US")).or(fields.content_ratings.first())
    };
    let given = |field: &str| match field {
        "title" => fields.title.is_some(),
        "original_title" => fields.original_title.is_some(),
        "summary" => fields.summary.is_some(),
        "tagline" => fields.tagline.is_some(),
        "date" => fields.date.is_some(),
        "year" => fields.year.is_some(),
        "content_rating" => content.is_some(),
        "genres" => !fields.genres.is_empty(),
        "studios" => !fields.studios.is_empty(),
        _ => false,
    };
    let (mut title, mut year) = (current.title, current.year);
    for field in LOCAL_FIELDS {
        if !given(field) && sources.get(*field).and_then(Value::as_str) == Some("local") {
            let named_field = current.origin == "unidentified" && matches!(*field, "title" | "year");
            if named_field {
                sources.insert((*field).into(), "generated".into());
                match *field {
                    "title" => title.clone_from(&named.title),
                    _ => year = named.year.map(i64::from),
                }
            } else {
                sources.remove(*field);
            }
        }
    }
    let mut may = |field: &str| -> bool {
        let source = sources.get(field).and_then(Value::as_str).unwrap_or("provider");
        let ok = given(field) && rank(source) >= rank("local");
        if ok {
            sources.insert(field.into(), "local".into());
        }
        ok
    };
    let pick = |ok: bool, new: &Option<String>, old: Option<String>| if ok { new.clone() } else { old };
    if may("title")
        && let Some(given) = &fields.title
    {
        title.clone_from(given);
    }
    let original_title = pick(may("original_title"), &fields.original_title, current.original_title);
    let summary = pick(may("summary"), &fields.summary, current.summary);
    let tagline = pick(may("tagline"), &fields.tagline, current.tagline);
    let date = pick(may("date"), &fields.date, current.date);
    if may("year") {
        year = fields.year;
    }
    let (content_rating, rating_country) = match content {
        Some((rating_country, rating)) if may("content_rating") => (Some(rating.clone()), rating_country.clone()),
        _ => (current.content_rating, current.rating_country),
    };
    let tags = [("genre", may("genres"), &fields.genres), ("studio", may("studios"), &fields.studios)];
    let field_sources = Value::Object(sources).to_string();
    let sort = sort_title(&title);
    let locked = locked || fields.locked;
    sqlx::query!(
        "UPDATE works SET title = ?2, sort_title = ?3, original_title = ?4, summary = ?5, tagline = ?6, date = ?7,
             year = ?8, content_rating = ?9, rating_country = ?10, field_sources = ?11, refresh_locked = ?12,
             revision = revision + 1, seq = ?13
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
        field_sources,
        locked,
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
/// next match or refresh; a work not yet identified takes its title and
/// year from `named` again, as names' (`generated`), or keeps them, as
/// such, without. Its lock from an NFO goes.
async fn drop_local(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    named: Option<&Named>,
    seq: i64,
) -> Result<(), CatalogError> {
    let row = sqlx::query!("SELECT origin, title, year, field_sources FROM works WHERE id = ?1", work)
        .fetch_one(&mut **tx)
        .await?;
    let mut sources = sources_of(&row.field_sources);
    let (mut title, mut year) = (row.title, row.year);
    for field in LOCAL_FIELDS {
        if sources.get(*field).and_then(Value::as_str) == Some("local") {
            if row.origin == "unidentified" && matches!(*field, "title" | "year") {
                sources.insert((*field).into(), "generated".into());
                match (*field, named) {
                    ("title", Some(named)) => title.clone_from(&named.title),
                    (_, Some(named)) => year = named.year.map(i64::from),
                    _ => {}
                }
            } else {
                sources.remove(*field);
            }
        }
    }
    let field_sources = Value::Object(sources).to_string();
    let sort = sort_title(&title);
    sqlx::query!(
        "UPDATE works SET title = ?2, sort_title = ?3, year = ?4, field_sources = ?5, refresh_locked = 0,
             revision = revision + 1, seq = ?6
         WHERE id = ?1",
        work,
        title,
        sort,
        year,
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
            said: true,
            locked: false,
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

    #[test]
    fn ids_clash_by_provider() {
        let ids = |list: &[(&str, &str)]| -> Vec<(String, String)> {
            list.iter().map(|(p, v)| ((*p).to_owned(), (*v).to_owned())).collect()
        };
        assert!(clash(&ids(&[("tmdb", "1")]), &ids(&[("tmdb", "2"), ("imdb", "tt1")])));
        assert!(!clash(&ids(&[("tmdb", "1")]), &ids(&[("imdb", "tt1")])));
        assert!(!clash(&ids(&[("tmdb", "1")]), &ids(&[("tmdb", "1")])));
    }
}
