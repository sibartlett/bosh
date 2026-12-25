//! What administrators change on a work by hand (catalog.md#where-values-come-from,
//! catalog.md#artwork): a field edited becomes the owner's and stays through
//! every refresh, with the value it replaced kept beside it (and kept up to
//! date by refreshes) as the way back; and a picture chosen of a kind,
//! which stays chosen over local and providers' pictures until the choice
//! is cleared.
//!
//! The values replaced are kept in the work's `details`, under `replaced`:
//! `{"title": {"value": "Heat", "source": "provider", "on": 1795000000000}}`.

use serde_json::{Map, Value};
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::scanned::sort_title;
use crate::{Catalog, CatalogError, invalid, next_seq};

/// The fields an administrator may edit, in the order a form shows them.
pub const EDITABLE: &[&str] =
    &["title", "sort_title", "original_title", "date", "content_rating", "genres", "tagline", "summary"];

/// One editable field of a work.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldValue {
    pub field: &'static str,
    /// A string, a list of strings (genres) or null.
    pub value: Value,
    /// Where it came from: `owner`, `local`, `embedded`, `provider` or
    /// `generated`.
    pub source: String,
    /// The country (ISO 3166-1) an age rating is for, where it's known. One
    /// the owner typed is for the server's, which it's read by, unless it's
    /// the rating the work had, written another way.
    pub country: Option<String>,
    /// What an edit replaced, for the owner's.
    pub replaced: Option<Replaced>,
}

/// The value an edit replaced.
#[derive(Debug, Clone, PartialEq)]
pub struct Replaced {
    pub value: Value,
    pub source: String,
    /// The country an age rating was for, where it's known.
    pub country: Option<String>,
    /// When the edit was made, in milliseconds since 1970.
    pub on: Option<i64>,
}

/// A change to one field.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// The owner's value: a string, a list of strings for genres, or null
    /// for none.
    Set(Value),
    /// Back to the value the owner's replaced.
    Revert,
}

/// A picture a work has of a kind, to choose from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtworkOption {
    pub id: Uuid,
    pub kind: String,
    /// `local`, `embedded`, `provider` or `generated`.
    pub source: String,
    /// The language of its text; `None` without any.
    pub language: Option<String>,
    /// Its hash, once fetched.
    pub hash: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// Shown now.
    pub chosen: bool,
    /// Chosen by the owner, rather than as catalog.md#artwork says.
    pub by_owner: bool,
    /// Where it can be fetched from, if it isn't yet.
    pub url: Option<String>,
    /// A logo's tone, `light` or `dark`, once it's read.
    pub tone: Option<String>,
}

/// What an administrator chooses for a kind of picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtworkChoice {
    /// The owner's choice cleared: chosen as catalog.md#artwork says.
    Automatic,
    /// One of the work's pictures, by its id.
    Picture(Uuid),
    /// No picture at all, kept through refreshes: a work with no logo
    /// shows its title as text.
    Nothing,
}

impl Catalog {
    /// `work`'s editable fields, each with where its value came from; `None`
    /// if there's no such work.
    pub async fn work_fields(&self, work: Uuid) -> Result<Option<Vec<FieldValue>>, CatalogError> {
        let mut read = self.db.read().begin().await?;
        let fields = fields_of(&mut read, work).await?;
        Ok(fields)
    }

    /// Makes `edits` to `work`'s fields, all or none; `None` if there's no
    /// such work. A field set becomes the owner's; one reverted takes the
    /// value the owner's replaced, and its source.
    pub async fn edit_work(
        &self,
        work: Uuid,
        edits: &[(String, Edit)],
    ) -> Result<Option<Vec<FieldValue>>, CatalogError> {
        let edits = checked(edits)?;
        let mut tx = self.db.write().await?;
        let Some(fields) = self.write_edits(&mut tx, work, edits).await? else { return Ok(None) };
        tx.commit().await?;
        Ok(Some(fields))
    }

    /// [`Catalog::edit_work`] in the caller's transaction, its edits
    /// [`checked`] already.
    pub(crate) async fn write_edits(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        work: Uuid,
        edits: Vec<(&'static str, Edit)>,
    ) -> Result<Option<Vec<FieldValue>>, CatalogError> {
        let now = self.context.now_ms();
        let Some(fields) = fields_of(tx, work).await? else {
            return Ok(None);
        };
        let row = sqlx::query!("SELECT field_sources, details, rating_country FROM works WHERE id = ?1", work)
            .fetch_one(&mut **tx)
            .await?;
        let mut sources = object(&row.field_sources);
        let mut details = object(&row.details);
        let mut replaced = match details.remove("replaced") {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        // A sort title cleared or taken back follows the title again,
        // as the title is once every edit is written.
        let mut sort_follows = false;
        for (field, edit) in edits {
            let Some(current) = fields.iter().find(|f| f.field == field) else { continue };
            // The country a rating written is read by: none for one the
            // owner types, which is read as the server's country's
            // (accounts.md#age-limits), unless it's the rating the work
            // has; `None` keeps the work's.
            let mut rating_country: Option<Option<String>> = match &edit {
                Edit::Set(value)
                    if field == "content_rating"
                        && !match (value.as_str(), current.value.as_str()) {
                            (Some(typed), Some(had)) => crate::ratings::same_rating(typed, had),
                            _ => *value == current.value,
                        } =>
                {
                    Some(None)
                }
                _ => None,
            };
            if field == "sort_title" && matches!(edit, Edit::Revert | Edit::Set(Value::Null)) {
                sources.remove(field);
                replaced.remove(field);
                details.remove(SORT_TITLE_TYPED);
                sort_follows = true;
                continue;
            }
            let value = match edit {
                Edit::Set(value) => {
                    if current.source != "owner" {
                        let mut entry = Map::new();
                        entry.insert("value".into(), current.value.clone());
                        entry.insert("source".into(), current.source.clone().into());
                        entry.insert("on".into(), now.into());
                        // A rating, with the country it was given in.
                        if field == "content_rating" {
                            entry.insert(
                                "country".into(),
                                row.rating_country.clone().map_or(Value::Null, Value::String),
                            );
                        }
                        replaced.insert(field.to_owned(), Value::Object(entry));
                    } else if let Some(Value::Object(entry)) = replaced.get_mut(field) {
                        entry.insert("on".into(), now.into());
                        // One kept before its country was: the work's is
                        // still the one it was given in.
                        if field == "content_rating" && !entry.contains_key("country") {
                            entry.insert(
                                "country".into(),
                                row.rating_country.clone().map_or(Value::Null, Value::String),
                            );
                        }
                    }
                    sources.insert(field.to_owned(), "owner".into());
                    // A sort title is kept as typed, to show, and sorts as
                    // the others do, in lower case.
                    if field == "sort_title"
                        && let Some(typed) = value.as_str()
                    {
                        details.insert(SORT_TITLE_TYPED.into(), typed.into());
                    }
                    value
                }
                Edit::Revert => {
                    if current.source != "owner" {
                        continue;
                    }
                    let entry = match replaced.remove(field) {
                        Some(Value::Object(entry)) => entry,
                        _ => Map::new(),
                    };
                    match entry.get("source").and_then(Value::as_str) {
                        Some(source) if source != "provider" && source != "owner" => {
                            sources.insert(field.to_owned(), source.into());
                        }
                        _ => {
                            sources.remove(field);
                        }
                    }
                    // A rating goes back to the country it was given in.
                    if field == "content_rating"
                        && let Some(country) = entry.get("country")
                    {
                        rating_country = Some(country.as_str().map(str::to_owned));
                    }
                    entry.get("value").cloned().unwrap_or(Value::Null)
                }
            };
            if let Some(country) = rating_country {
                sqlx::query!("UPDATE works SET rating_country = ?2 WHERE id = ?1", work, country)
                    .execute(&mut **tx)
                    .await?;
            }
            write_field(tx, work, field, &value, sources.get("sort_title").and_then(Value::as_str) == Some("owner"))
                .await?;
        }
        if sort_follows && sources.get("sort_title").and_then(Value::as_str) != Some("owner") {
            let title = sqlx::query_scalar!("SELECT title FROM works WHERE id = ?1", work).fetch_one(&mut **tx).await?;
            let sort = sort_title(&title);
            sqlx::query!("UPDATE works SET sort_title = ?2 WHERE id = ?1", work, sort).execute(&mut **tx).await?;
        }
        if !replaced.is_empty() {
            details.insert("replaced".into(), Value::Object(replaced));
        }
        let field_sources = Value::Object(sources).to_string();
        let details = Value::Object(details).to_string();
        let seq = next_seq(tx).await?;
        sqlx::query!(
            "UPDATE works SET field_sources = ?2, details = ?3, revision = revision + 1, seq = ?4 WHERE id = ?1",
            work,
            field_sources,
            details,
            seq
        )
        .execute(&mut **tx)
        .await?;
        fields_of(tx, work).await
    }

    /// `work`'s pictures of `kinds`, to choose from: each kind's in the
    /// order they'd be chosen in (local first, then the provider's by its
    /// rank), the owner's own choice shown as the picture it copied.
    pub async fn artwork_options(&self, work: Uuid, kinds: &[&str]) -> Result<Vec<ArtworkOption>, CatalogError> {
        Ok(self.artwork_choices(work, kinds).await?.0)
    }

    /// [`Catalog::artwork_options`], and the kinds the owner chose to have
    /// none of.
    pub async fn artwork_choices(
        &self,
        work: Uuid,
        kinds: &[&str],
    ) -> Result<(Vec<ArtworkOption>, Vec<String>), CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", kind, source, language, blob, url, width, height, tone,
                      chosen AS "chosen!: bool"
               FROM artwork WHERE work_id = ?1
               ORDER BY kind, source = 'owner' DESC, source = 'local' DESC, rank, id"#,
            work
        )
        .fetch_all(self.db.read())
        .await?;
        let mut options: Vec<ArtworkOption> = Vec::new();
        let mut owners: Vec<(String, Option<String>, Option<String>)> = Vec::new();
        // The owner's choices, in case what they copied has gone since.
        let mut chosen_by_owner: Vec<ArtworkOption> = Vec::new();
        for row in rows {
            if !kinds.contains(&row.kind.as_str()) {
                continue;
            }
            if row.source == "owner" {
                owners.push((row.kind.clone(), row.url.clone(), row.blob.clone()));
                chosen_by_owner.push(ArtworkOption {
                    id: row.id,
                    hash: row.blob.as_deref().and_then(|b| b.strip_prefix("blob:")).map(str::to_owned),
                    kind: row.kind,
                    source: row.source,
                    language: row.language,
                    width: row.width,
                    height: row.height,
                    chosen: true,
                    by_owner: true,
                    url: row.url,
                    tone: row.tone,
                });
                continue;
            }
            let owner = owners.iter().find(|(kind, _, _)| *kind == row.kind);
            let same = owner.is_some_and(|(_, url, blob)| {
                (url.is_some() && *url == row.url) || (row.url.is_none() && blob.is_some() && *blob == row.blob)
            });
            options.push(ArtworkOption {
                id: row.id,
                kind: row.kind,
                source: row.source,
                language: row.language,
                hash: row.blob.as_deref().and_then(|b| b.strip_prefix("blob:")).map(str::to_owned),
                width: row.width,
                height: row.height,
                chosen: if owner.is_some() { same } else { row.chosen },
                by_owner: same,
                url: row.url,
                tone: row.tone,
            });
        }
        // A choice whose picture the work no longer lists (another match,
        // or the provider dropped it) is listed itself, so it can be
        // seen, and the choice given back. The owner's choice of none has
        // no picture, and is said apart.
        let mut none = Vec::new();
        for owned in chosen_by_owner {
            if owned.hash.is_none() && owned.url.is_none() {
                none.push(owned.kind);
                continue;
            }
            if !options.iter().any(|o| o.kind == owned.kind && o.by_owner) {
                let at = options.iter().position(|o| o.kind == owned.kind).unwrap_or(options.len());
                options.insert(at, owned);
            }
        }
        Ok((options, none))
    }

    /// Chooses `option` as `work`'s picture of `kind`, or with `None`
    /// clears the owner's choice, so the picture is chosen as
    /// catalog.md#artwork says. False if the work has no such picture.
    pub async fn choose_artwork(&self, work: Uuid, kind: &str, option: Option<Uuid>) -> Result<bool, CatalogError> {
        let choice = option.map_or(ArtworkChoice::Automatic, ArtworkChoice::Picture);
        self.choose_artworks(work, &[(kind, choice)]).await
    }

    /// Makes each of `choices` (a kind, and what's chosen for it) as
    /// [`Catalog::choose_artwork`] does, all or none: false, with nothing
    /// changed, if the work has no such picture for any of them.
    pub async fn choose_artworks(&self, work: Uuid, choices: &[(&str, ArtworkChoice)]) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        let exists = sqlx::query_scalar!(r#"SELECT 1 AS "x!: i64" FROM works WHERE id = ?1"#, work)
            .fetch_optional(&mut *tx)
            .await?
            .is_some();
        // Nothing to choose writes nothing.
        if !exists || choices.is_empty() {
            return Ok(exists);
        }
        for &(kind, option) in choices {
            if !self.choose_in(&mut tx, work, kind, option).await? {
                // Dropped unwritten: nothing chosen.
                return Ok(false);
            }
        }
        // A provider's picture it no longer lists was kept only while shown.
        crate::artwork::drop_unlisted(&mut tx, work).await?;
        let seq = next_seq(&mut tx).await?;
        sqlx::query!("UPDATE works SET revision = revision + 1, seq = ?2 WHERE id = ?1", work, seq)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// One choice of [`Catalog::choose_artworks`], in its transaction; false
    /// if the work has no such picture.
    async fn choose_in(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        work: Uuid,
        kind: &str,
        choice: ArtworkChoice,
    ) -> Result<bool, CatalogError> {
        // A picture to copy, while the owner's copy of another is still there.
        let picture = match choice {
            ArtworkChoice::Picture(option) => {
                let Some(picture) = sqlx::query!(
                    "SELECT url, blob, width, height, language, tone FROM artwork
                     WHERE id = ?1 AND work_id = ?2 AND kind = ?3 AND source != 'owner'",
                    option,
                    work,
                    kind
                )
                .fetch_optional(&mut **tx)
                .await?
                else {
                    return Ok(false);
                };
                Some(picture)
            }
            _ => None,
        };
        sqlx::query!("DELETE FROM artwork WHERE work_id = ?1 AND kind = ?2 AND source = 'owner'", work, kind)
            .execute(&mut **tx)
            .await?;
        if choice == ArtworkChoice::Automatic {
            let best = sqlx::query_scalar!(
                r#"SELECT id AS "id!: Uuid" FROM artwork WHERE work_id = ?1 AND kind = ?2
                   ORDER BY source = 'local' DESC, source = 'embedded' DESC, source = 'provider' DESC, rank, id
                   LIMIT 1"#,
                work,
                kind
            )
            .fetch_optional(&mut **tx)
            .await?;
            sqlx::query!("UPDATE artwork SET chosen = (id IS ?3) WHERE work_id = ?1 AND kind = ?2", work, kind, best)
                .execute(&mut **tx)
                .await?;
            return Ok(true);
        }
        sqlx::query!("UPDATE artwork SET chosen = 0 WHERE work_id = ?1 AND kind = ?2", work, kind)
            .execute(&mut **tx)
            .await?;
        if let Some(picture) = picture {
            let id = self.context.new_id();
            sqlx::query!(
                "INSERT INTO artwork (id, work_id, kind, source, language, blob, url, width, height, tone, rank, chosen,
                                      fetch_tier)
                 VALUES (?1, ?2, ?3, 'owner', ?4, ?5, ?6, ?7, ?8, ?9, 0, 1, coalesce((SELECT CASE WHEN w.parent_id IS NULL AND ?3 IN ('poster', 'square') THEN 0
                                     WHEN w.parent_id IS NULL THEN 1
                                     WHEN w.kind IN ('season', 'album', 'video_group') AND ?3 IN ('poster', 'square') THEN 2
                                     WHEN w.kind IN ('season', 'album', 'video_group') THEN 3 ELSE 4 END
                           FROM works w WHERE w.id = ?2), 4))",
                id,
                work,
                kind,
                picture.language,
                picture.blob,
                picture.url,
                picture.width,
                picture.height,
                picture.tone
            )
            .execute(&mut **tx)
            .await?;
        } else {
            // A row of the owner's with no picture: shown as none, and
            // never fetched, nor replaced by a refresh or local artwork.
            let id = self.context.new_id();
            sqlx::query!(
                "INSERT INTO artwork (id, work_id, kind, source, rank, chosen) VALUES (?1, ?2, ?3, 'owner', 0, 1)",
                id,
                work,
                kind
            )
            .execute(&mut **tx)
            .await?;
        }
        Ok(true)
    }

    /// One of `work`'s pictures to choose from, with where to fetch it from
    /// if it isn't yet.
    pub async fn artwork_option(&self, work: Uuid, id: Uuid) -> Result<Option<ArtworkOption>, CatalogError> {
        let row = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", kind, source, language, blob, url, width, height, tone,
                      chosen AS "chosen!: bool"
               FROM artwork WHERE id = ?1 AND work_id = ?2"#,
            id,
            work
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|row| ArtworkOption {
            id: row.id,
            kind: row.kind,
            by_owner: row.source == "owner",
            source: row.source,
            language: row.language,
            hash: row.blob.as_deref().and_then(|b| b.strip_prefix("blob:")).map(str::to_owned),
            width: row.width,
            height: row.height,
            chosen: row.chosen,
            url: row.url,
            tone: row.tone,
        }))
    }

    /// A picture to choose from was fetched, to show it: kept on its row
    /// (and on the owner's copy of it). False if it changed meanwhile.
    pub async fn option_fetched(
        &self,
        work: Uuid,
        url: &str,
        hash: &str,
        width: u32,
        height: u32,
    ) -> Result<bool, CatalogError> {
        let blob = format!("blob:{hash}");
        let mut tx = self.db.write().await?;
        let written = sqlx::query!(
            "UPDATE artwork SET blob = ?3, width = ?4, height = ?5, fetch_tries = 0, fetch_retry_at = NULL,
                 fetch_error = NULL
             WHERE work_id = ?1 AND url = ?2 AND blob IS NULL",
            work,
            url,
            blob,
            width,
            height
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if written > 0 {
            let seq = next_seq(&mut tx).await?;
            sqlx::query!("UPDATE works SET seq = ?2 WHERE id = ?1", work, seq).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(written > 0)
    }

    /// The locations `work`'s copies' files are in: what scanning its
    /// folder scans.
    pub async fn work_locations(&self, work: Uuid) -> Result<Vec<Uuid>, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT DISTINCT f.location_id AS "l!: Uuid" FROM copies c JOIN copy_parts p ON p.copy_id = c.id
               JOIN files f ON f.id = p.file_id WHERE c.work_id = ?1"#,
            work
        )
        .fetch_all(self.db.read())
        .await?)
    }
}

fn object(json: &str) -> Map<String, Value> {
    match serde_json::from_str::<Value>(json) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// `edits`, each as [`check`] has it; a value refused is said of its field.
pub(crate) fn checked(edits: &[(String, Edit)]) -> Result<Vec<(&'static str, Edit)>, CatalogError> {
    edits
        .iter()
        .map(|(field, edit)| {
            check(field, edit).map_err(|err| match (err, EDITABLE.iter().find(|f| **f == field.as_str())) {
                (CatalogError::Invalid { field: "value", why }, Some(named)) => {
                    CatalogError::Invalid { field: named, why }
                }
                (err, _) => err,
            })
        })
        .collect()
}

/// `edit` of `field`, checked: its field's name as [`EDITABLE`] has it, and
/// a value it takes, trimmed.
fn check(field: &str, edit: &Edit) -> Result<(&'static str, Edit), CatalogError> {
    let Some(field) = EDITABLE.iter().copied().find(|f| *f == field) else {
        return Err(invalid("field", "catalog.invalid.noSuchField"));
    };
    let Edit::Set(value) = edit else {
        return Ok((field, Edit::Revert));
    };
    let text = |value: &Value, at_most: usize| -> Result<Value, CatalogError> {
        match value {
            Value::Null => Ok(Value::Null),
            Value::String(s) => {
                let s = s.trim();
                if s.chars().count() > at_most {
                    return Err(invalid("value", "catalog.invalid.tooLong"));
                }
                Ok(if s.is_empty() { Value::Null } else { Value::String(s.to_owned()) })
            }
            _ => Err(invalid("value", "catalog.invalid.notText")),
        }
    };
    let value = match field {
        "genres" => {
            let Value::Array(list) = value else {
                return Err(invalid("value", "catalog.invalid.genresList"));
            };
            if list.len() > 32 {
                return Err(invalid("value", "catalog.invalid.tooManyGenres"));
            }
            let mut genres: Vec<Value> = Vec::new();
            for genre in list {
                let genre = text(genre, 100)?;
                if !genre.is_null() && !genres.contains(&genre) {
                    genres.push(genre);
                }
            }
            Value::Array(genres)
        }
        "summary" => text(value, 10_000)?,
        "content_rating" => text(value, 16)?,
        "date" => {
            let date = text(value, 10)?;
            if let Value::String(s) = &date
                && !is_date(s)
            {
                return Err(invalid("value", "catalog.invalid.date"));
            }
            date
        }
        _ => text(value, 500)?,
    };
    if field == "title" && value.is_null() {
        return Err(invalid("value", "catalog.invalid.titleEmpty"));
    }
    Ok((field, Edit::Set(value)))
}

/// A `YYYY-MM-DD` date that's on a calendar.
fn is_date(s: &str) -> bool {
    context::time::day_number(s).is_some() && &s[..4] >= "1000"
}

async fn fields_of(
    read: &mut Transaction<'static, Sqlite>,
    work: Uuid,
) -> Result<Option<Vec<FieldValue>>, CatalogError> {
    let Some(row) = sqlx::query!(
        "SELECT title, sort_title, original_title, date, content_rating, rating_country, tagline, summary,
                field_sources, details, origin
         FROM works WHERE id = ?1",
        work
    )
    .fetch_optional(&mut **read)
    .await?
    else {
        return Ok(None);
    };
    let genres = sqlx::query_scalar!(
        "SELECT value FROM work_tags WHERE work_id = ?1 AND kind = 'genre' ORDER BY position, value",
        work
    )
    .fetch_all(&mut **read)
    .await?;
    let sources = object(&row.field_sources);
    let mut details = object(&row.details);
    let replaced = match details.remove("replaced") {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    // The owner's sort title as they typed it; it sorts in lower case.
    let sort_title = match details.remove(SORT_TITLE_TYPED) {
        Some(Value::String(typed)) if sources.get("sort_title").and_then(Value::as_str) == Some("owner") => typed,
        _ => row.sort_title,
    };
    let servers =
        sqlx::query_scalar!("SELECT country FROM catalog_defaults WHERE id = 1").fetch_one(&mut **read).await?;
    let known = |country: Option<&str>| country.filter(|c| !c.is_empty()).map(str::to_owned);
    let rating_country = known(row.rating_country.as_deref());
    // A field not named is the provider's once matched, and made by the
    // server before.
    let unnamed = if row.origin == "provider" { "provider" } else { "generated" };
    let text = |value: Option<String>| value.map_or(Value::Null, Value::String);
    let values = [
        ("title", Value::String(row.title)),
        ("sort_title", Value::String(sort_title)),
        ("original_title", text(row.original_title)),
        ("date", text(row.date)),
        ("content_rating", text(row.content_rating)),
        ("genres", Value::Array(genres.into_iter().map(Value::String).collect())),
        ("tagline", text(row.tagline)),
        ("summary", text(row.summary)),
    ];
    Ok(Some(
        values
            .into_iter()
            .map(|(field, value)| {
                let source = sources.get(field).and_then(Value::as_str).unwrap_or(unnamed).to_owned();
                let replaced =
                    (source == "owner").then(|| replaced.get(field)).flatten().and_then(Value::as_object).map(
                        |entry| Replaced {
                            value: entry.get("value").cloned().unwrap_or(Value::Null),
                            source: entry.get("source").and_then(Value::as_str).unwrap_or("provider").to_owned(),
                            country: known(entry.get("country").and_then(Value::as_str)),
                            on: entry.get("on").and_then(Value::as_i64),
                        },
                    );
                let country = match field {
                    "content_rating" if !value.is_null() => {
                        rating_country.clone().or_else(|| (source == "owner").then(|| servers.clone()))
                    }
                    _ => None,
                };
                FieldValue { field, value, source, country, replaced }
            })
            .collect(),
    ))
}

/// Where a work's `details` keep the sort title the owner typed.
const SORT_TITLE_TYPED: &str = "sort_title_typed";

/// The key a sort title the owner typed sorts by: in lower case, as the
/// ones made from titles are ([`crate::alike`]), but with any article left
/// as typed.
pub(crate) fn owners_sort_key(typed: &str) -> String {
    crate::alike(typed.trim())
}

/// Writes `value` as `work`'s `field`, and what follows from it: a title's
/// sort title (unless the owner set that), a date's year.
async fn write_field(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    field: &str,
    value: &Value,
    sort_by_owner: bool,
) -> Result<(), CatalogError> {
    let text = value.as_str();
    match field {
        "title" => {
            let Some(title) = text else { return Ok(()) };
            let sort = if sort_by_owner { None } else { Some(sort_title(title)) };
            sqlx::query!(
                "UPDATE works SET title = ?2, sort_title = coalesce(?3, sort_title) WHERE id = ?1",
                work,
                title,
                sort
            )
            .execute(&mut **tx)
            .await?;
        }
        "sort_title" => {
            // Cleared, it follows the title: written once every edit is.
            let Some(sort) = text else { return Ok(()) };
            let sort = owners_sort_key(sort);
            sqlx::query!("UPDATE works SET sort_title = ?2 WHERE id = ?1", work, sort).execute(&mut **tx).await?;
        }
        "original_title" => {
            sqlx::query!("UPDATE works SET original_title = ?2 WHERE id = ?1", work, text).execute(&mut **tx).await?;
        }
        "date" => {
            let year = text.and_then(|d| d.get(..4)).and_then(|y| y.parse::<i64>().ok());
            sqlx::query!("UPDATE works SET date = ?2, year = coalesce(?3, year) WHERE id = ?1", work, text, year)
                .execute(&mut **tx)
                .await?;
        }
        "content_rating" => {
            sqlx::query!("UPDATE works SET content_rating = ?2 WHERE id = ?1", work, text).execute(&mut **tx).await?;
            crate::labels::rate(tx, work).await?;
        }
        "tagline" => {
            sqlx::query!("UPDATE works SET tagline = ?2 WHERE id = ?1", work, text).execute(&mut **tx).await?;
        }
        "summary" => {
            sqlx::query!("UPDATE works SET summary = ?2 WHERE id = ?1", work, text).execute(&mut **tx).await?;
        }
        "genres" => {
            sqlx::query!("DELETE FROM work_tags WHERE work_id = ?1 AND kind = 'genre'", work)
                .execute(&mut **tx)
                .await?;
            let genres = value.as_array().map(Vec::as_slice).unwrap_or_default();
            for (position, genre) in genres.iter().filter_map(Value::as_str).enumerate() {
                let position = i64::try_from(position).unwrap_or(i64::MAX);
                sqlx::query!(
                    "INSERT INTO work_tags (work_id, kind, value, position) VALUES (?1, 'genre', ?2, ?3)
                     ON CONFLICT DO NOTHING",
                    work,
                    genre,
                    position
                )
                .execute(&mut **tx)
                .await?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_on_a_calendar() {
        assert!(is_date("1995-12-15"));
        assert!(is_date("2024-02-29"));
        for bad in ["2023-02-29", "1995-13-01", "1995-1-01", "95-12-15", "1995-12-1x", "1995/12/15", ""] {
            assert!(!is_date(bad), "{bad}");
        }
    }

    #[test]
    fn edits_are_checked_and_trimmed() {
        assert_eq!(check("title", &Edit::Set(" Heat ".into())).unwrap(), ("title", Edit::Set("Heat".into())));
        assert!(check("title", &Edit::Set("  ".into())).is_err());
        assert!(check("runtime", &Edit::Set("1".into())).is_err());
        assert!(check("date", &Edit::Set("15 Dec 1995".into())).is_err());
        let genres = check("genres", &Edit::Set(serde_json::json!(["Crime", " Crime ", "", "Drama"]))).unwrap();
        assert_eq!(genres.1, Edit::Set(serde_json::json!(["Crime", "Drama"])));
        assert!(check("genres", &Edit::Set("Crime".into())).is_err());
        assert_eq!(check("summary", &Edit::Set(Value::Null)).unwrap().1, Edit::Set(Value::Null));
    }
}
