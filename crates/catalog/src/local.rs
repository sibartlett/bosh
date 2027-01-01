//! What sidecars say (scanning.md#sidecars): an NFO beside a file gives
//! its work ids, taken as certain, and fields at `local` rank
//! (catalog.md#where-values-come-from); pictures beside it are its work's
//! local artwork, chosen over providers' (catalog.md#artwork). What the
//! scan last read of each file's sidecars is kept in its `sidecars`, so
//! one that hasn't changed isn't read again.

use serde_json::{Map, Value};
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use context::Context;

use crate::labels::{Moves, labels_follow};
use crate::matched::{kept_apart, merge, rank};
use crate::scanned::{Guess, availability, library_of_file, sort_title, titles_of};
use crate::shows::EpisodeGuess;
use crate::{Catalog, CatalogError, next_seq};

/// The NFO a file takes, as the scan last read it: its size and times, to
/// tell when it changes, and what grouping takes of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NfoSidecar {
    /// In the location, as its files' paths are.
    pub path: String,
    pub size: i64,
    pub modified: Option<i64>,
    pub version: Option<String>,
    /// Which fields the scanner knew how to import when it read the file.
    pub reader: i64,
    /// Its provider ids: (`tmdb`, `603`), (`imdb`, `tt0133093`).
    pub ids: Vec<(String, String)>,
    pub title: Option<String>,
    pub year: Option<i32>,
    pub edition: Option<String>,
    /// It gave fields ([`LocalFields`]): it's a movie's, more than a link;
    /// the catalog sets it.
    pub said: bool,
    /// The fields it gave, by their names in `field_sources`; the catalog
    /// sets them.
    pub gives: Vec<String>,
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
    pub tags: Vec<String>,
    /// Actor name and character, in billing order.
    pub cast: Vec<(String, String)>,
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
    "tags",
    "cast",
];

impl NfoSidecar {
    /// Whether it gave its work fields or a lock, to let go when it goes.
    pub(crate) fn gave(&self) -> bool {
        self.said || self.locked
    }

    fn to_json(&self) -> Value {
        let mut entry = Map::new();
        entry.insert("kind".into(), "nfo".into());
        entry.insert("path".into(), self.path.clone().into());
        entry.insert("size".into(), self.size.into());
        entry.insert("modified".into(), self.modified.into());
        entry.insert("version".into(), self.version.clone().into());
        entry.insert("reader".into(), self.reader.into());
        let ids = self.ids.iter().map(|(p, v)| Value::Array(vec![p.clone().into(), v.clone().into()])).collect();
        entry.insert("ids".into(), Value::Array(ids));
        entry.insert("title".into(), self.title.clone().into());
        entry.insert("year".into(), self.year.into());
        entry.insert("edition".into(), self.edition.clone().into());
        entry.insert("said".into(), self.said.into());
        entry.insert("gives".into(), Value::Array(self.gives.iter().map(|f| f.clone().into()).collect()));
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
            reader: entry.get("reader").and_then(Value::as_i64).unwrap_or(0),
            ids,
            title: text("title"),
            year: entry.get("year").and_then(Value::as_i64).and_then(|y| i32::try_from(y).ok()),
            edition: text("edition"),
            said: flag("said"),
            gives: entry
                .get("gives")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|f| f.as_str().map(str::to_owned))
                .collect(),
            locked: flag("locked"),
        })
    }
}

/// A picture beside a file, as the scan last read it: its size and times,
/// to tell when it changes, and the blob it was stored as.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtworkSidecar {
    /// `poster`, `backdrop`, `logo`, `banner`, `disc`, `thumb`
    /// (catalog.md#artwork).
    pub kind: String,
    /// In the location, as its files' paths are.
    pub path: String,
    pub size: i64,
    pub modified: Option<i64>,
    pub version: Option<String>,
    /// Its SHA-256 in the blob store, with its width and height; `None`
    /// for a file that isn't a picture the server keeps.
    pub hash: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// Which reading of pictures read it: one read by an older reading
    /// (sizes not turned as the EXIF says, before 1) is read again at the
    /// next scan (scanning.md#sidecars).
    pub reader: i64,
}

impl ArtworkSidecar {
    fn to_json(&self) -> Value {
        let mut entry = Map::new();
        entry.insert("kind".into(), "artwork".into());
        entry.insert("art".into(), self.kind.clone().into());
        entry.insert("path".into(), self.path.clone().into());
        entry.insert("size".into(), self.size.into());
        entry.insert("modified".into(), self.modified.into());
        entry.insert("version".into(), self.version.clone().into());
        entry.insert("hash".into(), self.hash.clone().into());
        entry.insert("width".into(), self.width.into());
        entry.insert("height".into(), self.height.into());
        entry.insert("reader".into(), self.reader.into());
        Value::Object(entry)
    }

    fn from_json(entry: &Value) -> Option<Self> {
        let text = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_owned);
        // Only a hash as the blob store names them: it becomes a `blob:` row.
        let hash = text("hash")
            .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        Some(Self {
            kind: text("art")?,
            path: text("path")?,
            size: entry.get("size")?.as_i64()?,
            modified: entry.get("modified").and_then(Value::as_i64),
            version: text("version"),
            hash,
            width: entry.get("width").and_then(Value::as_i64),
            height: entry.get("height").and_then(Value::as_i64),
            reader: entry.get("reader").and_then(Value::as_i64).unwrap_or(0),
        })
    }
}

/// A subtitle file beside a file, as the scan last found it: its size and
/// times, to tell when it changes, and what its name says
/// (scanning.md#sidecars). It's read only when it plays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubtitleSidecar {
    /// In the location, as its files' paths are.
    pub path: String,
    pub size: i64,
    pub modified: Option<i64>,
    pub version: Option<String>,
    /// As its name gives it (`en`, `pt-BR`, `fre`); `None` when it gives
    /// none.
    pub language: Option<String>,
    pub forced: bool,
    /// `sdh`, `cc` or `hi` (after a language) in its name.
    pub hearing_impaired: bool,
    /// `default` in its name: it shows as a file's default track does.
    pub default: bool,
    /// The rest of its name between the video's and its extension, if any
    /// (`Commentary`).
    pub title: Option<String>,
    /// As the transcoder names it: `subrip`, `webvtt`, `ass`, `ssa`,
    /// `hdmv_pgs_subtitle`.
    pub codec: String,
}

impl SubtitleSidecar {
    fn to_json(&self) -> Value {
        let mut entry = Map::new();
        entry.insert("kind".into(), "subtitle".into());
        entry.insert("path".into(), self.path.clone().into());
        entry.insert("size".into(), self.size.into());
        entry.insert("modified".into(), self.modified.into());
        entry.insert("version".into(), self.version.clone().into());
        entry.insert("language".into(), self.language.clone().into());
        entry.insert("forced".into(), self.forced.into());
        entry.insert("hearing_impaired".into(), self.hearing_impaired.into());
        entry.insert("default".into(), self.default.into());
        entry.insert("title".into(), self.title.clone().into());
        entry.insert("codec".into(), self.codec.clone().into());
        Value::Object(entry)
    }

    fn from_json(entry: &Value) -> Option<Self> {
        let text = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_owned);
        let flag = |key: &str| entry.get(key).and_then(Value::as_bool).unwrap_or(false);
        Some(Self {
            path: text("path")?,
            size: entry.get("size")?.as_i64()?,
            modified: entry.get("modified").and_then(Value::as_i64),
            version: text("version"),
            language: text("language"),
            forced: flag("forced"),
            hearing_impaired: flag("hearing_impaired"),
            default: flag("default"),
            title: text("title"),
            codec: text("codec")?,
        })
    }
}

/// The subtitle files a file's `sidecars` names, in the order kept.
pub(crate) fn subtitles_of(sidecars: &str) -> Vec<SubtitleSidecar> {
    let Ok(Value::Array(entries)) = serde_json::from_str::<Value>(sidecars) else { return Vec::new() };
    entries
        .iter()
        .filter(|e| e.get("kind").and_then(Value::as_str) == Some("subtitle"))
        .filter_map(SubtitleSidecar::from_json)
        .collect()
}

/// `sidecars` with its subtitle files replaced by `subtitles`.
fn with_subtitles(sidecars: &str, subtitles: &[SubtitleSidecar]) -> String {
    let mut entries = match serde_json::from_str::<Value>(sidecars) {
        Ok(Value::Array(entries)) => entries,
        _ => Vec::new(),
    };
    entries.retain(|e| e.get("kind").and_then(Value::as_str) != Some("subtitle"));
    entries.extend(subtitles.iter().map(SubtitleSidecar::to_json));
    Value::Array(entries).to_string()
}

/// The pictures a file's `sidecars` names.
pub(crate) fn artwork_of(sidecars: &str) -> Vec<ArtworkSidecar> {
    let Ok(Value::Array(entries)) = serde_json::from_str::<Value>(sidecars) else { return Vec::new() };
    entries
        .iter()
        .filter(|e| e.get("kind").and_then(Value::as_str) == Some("artwork"))
        .filter_map(ArtworkSidecar::from_json)
        .collect()
}

/// `sidecars` with its pictures replaced by `artwork`; what else it names
/// stays.
fn with_artwork(sidecars: &str, artwork: &[ArtworkSidecar]) -> String {
    let mut entries = match serde_json::from_str::<Value>(sidecars) {
        Ok(Value::Array(entries)) => entries,
        _ => Vec::new(),
    };
    entries.retain(|e| e.get("kind").and_then(Value::as_str) != Some("artwork"));
    entries.extend(artwork.iter().map(ArtworkSidecar::to_json));
    Value::Array(entries).to_string()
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

/// What gives a file's name's title and year, by its work's kind and its
/// path: the scan's reading of names, which the catalog doesn't do
/// (`scan::names`).
pub type NameOf<'a> = &'a (dyn Fn(&str, &str) -> Named + Sync);

impl Catalog {
    /// Records the subtitle files beside `file` now; its works' listings
    /// change, as what they play with does, but not the works themselves:
    /// a match being written stands. A file the catalog doesn't have is
    /// skipped.
    pub async fn set_subtitles(&self, file: Uuid, subtitles: &[SubtitleSidecar]) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        let Some(sidecars) =
            sqlx::query_scalar!("SELECT sidecars FROM files WHERE id = ?1", file).fetch_optional(&mut *tx).await?
        else {
            return Ok(());
        };
        let written = with_subtitles(&sidecars, subtitles);
        let works =
            sqlx::query_scalar!("SELECT count(*) FROM copy_parts WHERE file_id = ?1", file).fetch_one(&mut *tx).await?;
        if works == 0 {
            sqlx::query!("UPDATE files SET sidecars = ?2 WHERE id = ?1", file, written).execute(&mut *tx).await?;
            tx.commit().await?;
            return Ok(());
        }
        let seq = next_seq(&mut tx).await?;
        // Not a change of the file's: its probe stands.
        sqlx::query!("UPDATE files SET sidecars = ?2 WHERE id = ?1", file, written).execute(&mut *tx).await?;
        sqlx::query!(
            "UPDATE works SET seq = ?2
             WHERE id IN (SELECT c.work_id FROM copy_parts p JOIN copies c ON c.id = p.copy_id WHERE p.file_id = ?1)",
            file,
            seq
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Records the pictures beside `file` now, and gives the work of its
    /// copy its local artwork again ([`local_artwork`]). A file the catalog
    /// doesn't have is skipped.
    pub async fn set_artwork(&self, file: Uuid, artwork: &[ArtworkSidecar]) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        let Some(sidecars) =
            sqlx::query_scalar!("SELECT sidecars FROM files WHERE id = ?1", file).fetch_optional(&mut *tx).await?
        else {
            return Ok(());
        };
        let written = with_artwork(&sidecars, artwork);
        sqlx::query!("UPDATE files SET sidecars = ?2 WHERE id = ?1", file, written).execute(&mut *tx).await?;
        let works = sqlx::query_scalar!(
            r#"SELECT DISTINCT c.work_id AS "w!: Uuid" FROM copy_parts p JOIN copies c ON c.id = p.copy_id
               WHERE p.file_id = ?1"#,
            file
        )
        .fetch_all(&mut *tx)
        .await?;
        for work in works {
            local_artwork(&mut tx, &self.context, work).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Records the NFO `file` takes now, or that it has none, and writes
    /// what it says on the work of the file's copy: its ids, which move the
    /// copy to the work that has them (or merge the two, when the copy is
    /// its work's only one), unless the owner chose the copy's work or keeps
    /// the two apart (or the work that has them disagrees with it), when
    /// the NFO, being another work's, leaves the copy's work as it is; and
    /// `fields`, at `local` rank, where the owner hasn't set them. An NFO
    /// that's gone or says nothing (`fields` `None`) leaves the fields an
    /// NFO gave to providers, but those another of the work's files' NFOs
    /// gives; a work no provider will write takes its files' names' title
    /// and year again ([`NameOf`]), and loses the rest. A file the catalog
    /// doesn't have is skipped. A copy that moves takes its title's labels
    /// and date as [`Catalog::regroup`]'s do, `moves` the scan's.
    pub async fn set_nfo(
        &self,
        file: Uuid,
        nfo: Option<&NfoSidecar>,
        fields: Option<&LocalFields>,
        name_of: NameOf<'_>,
        moves: &mut Moves,
    ) -> Result<(), CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let Some(row) =
            sqlx::query!("SELECT path, sidecars FROM files WHERE id = ?1", file).fetch_optional(&mut *tx).await?
        else {
            return Ok(());
        };
        // Whether the file's NFO gave fields or a lock before: one that
        // didn't, or no NFO, leaves nothing to take back.
        let gave = nfo_of(&row.sidecars).is_some_and(|had| had.gave());
        let nfo = nfo.map(|nfo| NfoSidecar {
            said: fields.is_some(),
            gives: fields.map(LocalFields::given).unwrap_or_default(),
            ..nfo.clone()
        });
        let nfo = nfo.as_ref();
        let written = with_nfo(&row.sidecars, nfo);
        sqlx::query!("UPDATE files SET sidecars = ?2 WHERE id = ?1", file, written).execute(&mut *tx).await?;
        let copy = sqlx::query!(
            r#"SELECT c.id AS "id!: Uuid", c.work_id AS "work!: Uuid", c.work_by_owner AS "by_owner!: bool", w.kind
               FROM copy_parts p JOIN copies c ON c.id = p.copy_id JOIN works w ON w.id = c.work_id
               WHERE p.file_id = ?1 AND c.origin = 'scanned' AND c.part_of IS NULL ORDER BY c.id LIMIT 1"#,
            file
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(copy) = copy else {
            tx.commit().await?;
            return Ok(());
        };
        let seq = next_seq(&mut tx).await?;
        // `None`: the NFO is another work's, which the copy can't go to; the
        // work is left as it is.
        let mut work = Some(copy.work);
        // An episode's NFO ids are its show's (a `tvshow.nfo`'s): its show
        // takes them, or the episode goes to the show that has them.
        if let Some(nfo) = nfo.filter(|nfo| !nfo.ids.is_empty() && copy.kind == "episode" && !copy.by_owner) {
            work = Some(self.take_show_ids(&mut tx, file, copy.id, copy.work, nfo, name_of, moves, seq, now).await?);
        }
        if let Some(nfo) = nfo.filter(|nfo| !nfo.ids.is_empty() && copy.kind != "episode") {
            work = if copy.by_owner {
                // The owner's choice stands; an NFO of another work says
                // nothing of it.
                let has = ids_of(&mut tx, copy.work).await?;
                let elsewhere = held_elsewhere(&mut tx, &nfo.ids, &copy.kind, copy.work).await?;
                (!clash(&nfo.ids, &has) && elsewhere.is_none()).then_some(copy.work)
            } else {
                let at = Moving { file, path: &row.path, copy: copy.id, work: copy.work, kind: &copy.kind };
                self.take_ids(&mut tx, &at, nfo, name_of, moves, seq, now).await?
            };
        }
        let Some(work) = work else {
            tx.commit().await?;
            return Ok(());
        };
        let others = others_of(&mut tx, work, file).await?;
        match fields {
            Some(fields) => {
                let country = sqlx::query_scalar!(
                    "SELECT b.country FROM files f JOIN locations l ON l.id = f.location_id
                     JOIN libraries b ON b.id = l.library_id WHERE f.id = ?1",
                    file
                )
                .fetch_one(&mut *tx)
                .await?;
                let content = choose_local(&fields.content_ratings, &country, &copy.kind);
                write_local(&mut tx, &self.context, work, fields, content, &others, name_of, seq).await?;
            }
            None if !gave => {}
            None => {
                let keep = |field: &str| others.gives.iter().any(|f| f == field);
                forget(&mut tx, work, &keep, !others.locked, name_of, seq).await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// Gives `at.work` the ids `nfo` names, or moves `at.copy` to the work
    /// that has them: the work they name is found, or made when `at.work`
    /// has another id of the same provider. The work the copy is in after;
    /// `None` when the NFO names another work it can't go to: the owner
    /// keeps the two apart, or that work's ids disagree with the NFO's.
    #[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
    async fn take_ids(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        at: &Moving<'_>,
        nfo: &NfoSidecar,
        name_of: NameOf<'_>,
        moves: &mut Moves,
        seq: i64,
        now: i64,
    ) -> Result<Option<Uuid>, CatalogError> {
        let (work, kind) = (at.work, at.kind);
        let has = ids_of(tx, work).await?;
        if nfo.ids.iter().all(|id| has.contains(id)) {
            return Ok(Some(work));
        }
        let other = held_elsewhere(tx, &nfo.ids, kind, work).await?;
        // Another id of a provider the NFO names: the work is another one.
        let mut differs = clash(&nfo.ids, &has);
        let into = match other {
            Some(into) => {
                let theirs = ids_of(tx, into).await?;
                if clash(&nfo.ids, &theirs) {
                    // The other work isn't the NFO's; the copy's may be.
                    if differs {
                        return Ok(None);
                    }
                    add_ids(tx, work, kind, &nfo.ids, seq).await?;
                    return Ok(Some(work));
                }
                // Two works whose ids disagree aren't one, whatever they share.
                differs |= clash(&has, &theirs);
                into
            }
            None if differs => {
                let library = library_of_file(tx, at.file).await?;
                let named = name_of(kind, at.path);
                let guess = Guess {
                    kind: guess_kind(kind),
                    // A link names no title: the file's name stands in until
                    // the work is matched.
                    title: nfo.title.clone().unwrap_or(named.title),
                    year: if nfo.title.is_some() { nfo.year } else { named.year },
                    ids: nfo.ids.iter().filter_map(|(p, v)| Some((provider_name(p)?, v.clone()))).collect(),
                    edition: nfo.edition.clone(),
                    episode: None,
                };
                if guess.ids.is_empty() {
                    return Ok(None);
                }
                self.work_for(tx, &library, &guess, None, None, seq, now).await?
            }
            None => {
                add_ids(tx, work, kind, &nfo.ids, seq).await?;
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
            local_artwork(tx, &self.context, into).await?;
        } else {
            let library = library_of_file(tx, at.file).await?.id;
            let had = titles_of(tx, at.file, library).await?;
            sqlx::query!("UPDATE copies SET work_id = ?2, seq = ?3 WHERE id = ?1", at.copy, into, seq)
                .execute(&mut **tx)
                .await?;
            moves.again(tx, at.copy).await?;
            labels_follow(tx, work, into, moves, seq).await?;
            for changed in [work, into] {
                sqlx::query!("UPDATE works SET revision = revision + 1, seq = ?2 WHERE id = ?1", changed, seq)
                    .execute(&mut **tx)
                    .await?;
                availability(tx, changed, now).await?;
            }
            self.date_follows(tx, library, &had, (work, into), moves).await?;
            // What the copy's NFO gave the work it left goes with it.
            let others = others_of(tx, work, at.file).await?;
            let keep = |field: &str| others.gives.iter().any(|f| f == field);
            forget(tx, work, &keep, !others.locked, name_of, seq).await?;
            for changed in [work, into] {
                local_artwork(tx, &self.context, changed).await?;
            }
        }
        Ok(Some(into))
    }
}

impl Catalog {
    /// Gives episode `episode`'s show the show ids its NFO names (a
    /// `tvshow.nfo`'s, found or changed after the episode was placed), as
    /// a folder whose ids come to agree with another show's joins it
    /// (scanning.md#names): the show takes them where it has none that
    /// disagree; it merges into the show that has them where theirs agree;
    /// else the NFO's word is taken over the show's, and the copy (with a
    /// double episode's others) goes to the same place in the show the NFO
    /// names, found or made. The episode the copy is in after.
    #[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
    async fn take_show_ids(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        file: Uuid,
        copy: Uuid,
        episode: Uuid,
        nfo: &NfoSidecar,
        name_of: NameOf<'_>,
        moves: &mut Moves,
        seq: i64,
        now: i64,
    ) -> Result<Uuid, CatalogError> {
        let ids: Vec<(&'static str, String)> =
            nfo.ids.iter().filter_map(|(p, v)| Some((provider_name(p)?, v.clone()))).collect();
        let owned: Vec<(String, String)> = ids.iter().map(|(p, v)| ((*p).to_owned(), v.clone())).collect();
        if ids.is_empty() {
            return Ok(episode);
        }
        let show = sqlx::query!(
            r#"SELECT w.root_id AS "id!: Uuid", sh.title, sh.year FROM works w JOIN works sh ON sh.id = w.root_id
               WHERE w.id = ?1"#,
            episode
        )
        .fetch_one(&mut **tx)
        .await?;
        // A show the owner matched by hand keeps its folders whatever
        // their NFOs say.
        let has = ids_of(tx, show.id).await?;
        if owned.iter().all(|id| has.contains(id)) || crate::shows::owners_show(tx, show.id).await? {
            return Ok(episode);
        }
        let mut other = None;
        for (provider, value) in &ids {
            other = sqlx::query_scalar!(
                r#"SELECT work_id AS "w!: Uuid" FROM work_ids
                   WHERE provider = ?1 AND kind = 'show' AND value = ?2 AND work_id != ?3"#,
                provider,
                value,
                show.id
            )
            .fetch_optional(&mut **tx)
            .await?;
            if other.is_some() {
                break;
            }
        }
        match other {
            // The owner keeps the two apart: the NFO says nothing of it.
            Some(other) if kept_apart(tx, show.id, other).await? => return Ok(episode),
            Some(other) => {
                let theirs = ids_of(tx, other).await?;
                if !clash(&has, &theirs) && !clash(&owned, &theirs) {
                    merge(tx, show.id, other, seq, now).await?;
                    add_ids(tx, other, "show", &owned, seq).await?;
                    local_artwork(tx, &self.context, other).await?;
                    return Ok(sqlx::query_scalar!(r#"SELECT work_id AS "w!: Uuid" FROM copies WHERE id = ?1"#, copy)
                        .fetch_one(&mut **tx)
                        .await?);
                }
            }
            None if !clash(&owned, &has) => {
                add_ids(tx, show.id, "show", &owned, seq).await?;
                return Ok(episode);
            }
            None => {}
        }
        let library = library_of_file(tx, file).await?;
        let guess = Guess {
            kind: "episode",
            year: if nfo.title.is_some() { nfo.year } else { show.year.and_then(|y| i32::try_from(y).ok()) },
            title: nfo.title.clone().unwrap_or(show.title),
            ids,
            edition: None,
            episode: None,
        };
        let into =
            crate::shows::show_for(tx, &self.context, &library, &guess, &EpisodeGuess::default(), None, seq, now)
                .await?;
        if into == show.id {
            return Ok(episode);
        }
        let mut moving = vec![(copy, episode)];
        moving.extend(
            sqlx::query!(r#"SELECT id AS "id!: Uuid", work_id AS "work!: Uuid" FROM copies WHERE part_of = ?1"#, copy)
                .fetch_all(&mut **tx)
                .await?
                .into_iter()
                .map(|r| (r.id, r.work)),
        );
        let had = titles_of(tx, file, library.id).await?;
        moves.again(tx, copy).await?;
        let mut placed = episode;
        for (at, (copy, from)) in moving.into_iter().enumerate() {
            let to = crate::shows::episode_like(tx, &self.context, &library, into, from, &guess, seq, now).await?;
            sqlx::query!("UPDATE copies SET work_id = ?2, seq = ?3 WHERE id = ?1", copy, to, seq)
                .execute(&mut **tx)
                .await?;
            labels_follow(tx, from, to, moves, seq).await?;
            for changed in [from, to] {
                sqlx::query!("UPDATE works SET revision = revision + 1, seq = ?2 WHERE id = ?1", changed, seq)
                    .execute(&mut **tx)
                    .await?;
                availability(tx, changed, now).await?;
            }
            self.date_follows(tx, library.id, &had, (from, to), moves).await?;
            if at == 0 {
                placed = to;
                // What the file's NFO gave the episode it left goes with it.
                let others = others_of(tx, from, file).await?;
                let keep = |field: &str| others.gives.iter().any(|f| f == field);
                forget(tx, from, &keep, !others.locked, name_of, seq).await?;
            }
        }
        for changed in [show.id, into] {
            local_artwork(tx, &self.context, changed).await?;
        }
        Ok(placed)
    }
}

/// Writes the content rating each NFO gives on the work of its new file
/// in `location` (by path), at `local` rank, ahead of the rest of what
/// NFOs say ([`Catalog::set_nfo`], at the end of the scan), so a title
/// isn't shown unrated before then: the rating for the library's country,
/// else the United States', else another's ([`crate::ratings::choose`]).
/// Only where the file's copy is its work's only one; with others, their
/// NFOs may say otherwise, and the end settles it. In the transaction that
/// placed the files ([`Catalog::regroup`]), so none is ever left unrated.
pub(crate) async fn nfo_ratings(
    tx: &mut Transaction<'static, Sqlite>,
    location: Uuid,
    rated: &[(&str, &LocalFields)],
    seq: i64,
) -> Result<(), CatalogError> {
    for (path, fields) in rated {
        let row = sqlx::query!(
            r#"SELECT c.work_id AS "work!: Uuid", b.country, w.kind, w.field_sources,
                      (SELECT COUNT(*) FROM copies o WHERE o.work_id = c.work_id) AS "copies!: i64"
               FROM files f JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id
               JOIN works w ON w.id = c.work_id
               JOIN locations l ON l.id = f.location_id JOIN libraries b ON b.id = l.library_id
               WHERE f.location_id = ?1 AND f.path = ?2 AND c.origin = 'scanned' AND c.part_of IS NULL
               ORDER BY c.id LIMIT 1"#,
            location,
            path
        )
        .fetch_optional(&mut **tx)
        .await?;
        let Some(row) = row.filter(|r| r.copies == 1) else { continue };
        let Some((country, rating)) = choose_local(&fields.content_ratings, &row.country, &row.kind) else {
            continue;
        };
        let mut sources = sources_of(&row.field_sources);
        let source = sources.get("content_rating").and_then(Value::as_str).unwrap_or("provider");
        if rank(source) < rank("local") {
            continue;
        }
        sources.insert("content_rating".into(), "local".into());
        let field_sources = Value::Object(sources).to_string();
        sqlx::query!(
            "UPDATE works SET content_rating = ?2, rating_country = ?3, field_sources = ?4,
                 revision = revision + 1, seq = ?5
             WHERE id = ?1",
            row.work,
            rating,
            country,
            field_sources,
            seq
        )
        .execute(&mut **tx)
        .await?;
        crate::labels::rate(tx, row.work).await?;
    }
    Ok(())
}

/// The copy an NFO may move, and where it is.
struct Moving<'a> {
    file: Uuid,
    path: &'a str,
    copy: Uuid,
    work: Uuid,
    kind: &'a str,
}

/// Gives `work` the ids no other work has.
pub(crate) async fn add_ids(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    kind: &str,
    ids: &[(String, String)],
    seq: i64,
) -> Result<(), CatalogError> {
    for (provider, value) in ids {
        sqlx::query!(
            "INSERT INTO work_ids (provider, kind, value, work_id) VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING",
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
    Ok(())
}

async fn ids_of(tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<Vec<(String, String)>, CatalogError> {
    Ok(sqlx::query!("SELECT provider, value FROM work_ids WHERE work_id = ?1", work)
        .fetch_all(&mut **tx)
        .await?
        .into_iter()
        .map(|row| (row.provider, row.value))
        .collect())
}

/// A work other than `work` that has one of `ids`.
pub(crate) async fn held_elsewhere(
    tx: &mut Transaction<'static, Sqlite>,
    ids: &[(String, String)],
    kind: &str,
    work: Uuid,
) -> Result<Option<Uuid>, CatalogError> {
    for (provider, value) in ids {
        let other = sqlx::query_scalar!(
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
            return Ok(other);
        }
    }
    Ok(None)
}

/// What the NFOs of `work`'s other files say, missing ones' too: a copy on
/// a drive that's offline keeps what its NFO gave.
#[derive(Default)]
struct Others {
    /// The fields they gave.
    gives: Vec<String>,
    /// One of them locks the work.
    locked: bool,
}

async fn others_of(tx: &mut Transaction<'static, Sqlite>, work: Uuid, file: Uuid) -> Result<Others, CatalogError> {
    let sidecars = sqlx::query_scalar!(
        r#"SELECT f.sidecars FROM copies c JOIN copy_parts p ON p.copy_id = c.id
           JOIN files f ON f.id = p.file_id
           WHERE c.work_id = ?1 AND f.id != ?2"#,
        work,
        file
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut others = Others::default();
    for nfo in sidecars.iter().filter_map(|s| nfo_of(s)) {
        // One that only links to the work gives no fields, but may lock it.
        others.locked |= nfo.locked;
        if nfo.said {
            others.gives.extend(nfo.gives);
        }
    }
    Ok(others)
}

/// What NFOs gave `work` that its files left, removed for good, no longer
/// give: let go to providers, as when an NFO goes, keeping what its other
/// files' NFOs give (missing ones' too) and their lock.
pub(crate) async fn forget_gone_nfos(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    name_of: NameOf<'_>,
    seq: i64,
) -> Result<(), CatalogError> {
    let exists = sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM works WHERE id = ?1) AS "x!: bool""#, work)
        .fetch_one(&mut **tx)
        .await?;
    if !exists {
        return Ok(());
    }
    let others = others_of(tx, work, Uuid::nil()).await?;
    let keep = |field: &str| others.gives.iter().any(|f| f == field);
    forget(tx, work, &keep, !others.locked, name_of, seq).await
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

impl LocalFields {
    fn gives(&self, field: &str, has_rating: bool) -> bool {
        match field {
            "title" => self.title.is_some(),
            "original_title" => self.original_title.is_some(),
            "summary" => self.summary.is_some(),
            "tagline" => self.tagline.is_some(),
            "date" => self.date.is_some(),
            "year" => self.year.is_some(),
            "content_rating" => has_rating,
            "genres" => !self.genres.is_empty(),
            "studios" => !self.studios.is_empty(),
            "tags" => !self.tags.is_empty(),
            "cast" => !self.cast.is_empty(),
            _ => false,
        }
    }

    /// The sidecar records a rating before one is chosen for the library.
    fn given(&self) -> Vec<String> {
        LOCAL_FIELDS
            .iter()
            .filter(|field| self.gives(field, !self.content_ratings.is_empty()))
            .map(|field| (*field).to_owned())
            .collect()
    }
}

/// The rating an NFO's give a work in a library of `country`
/// ([`crate::ratings::choose`]).
fn choose_local<'a>(
    ratings: &'a [(Option<String>, String)],
    country: &str,
    kind: &str,
) -> Option<&'a (Option<String>, String)> {
    crate::ratings::choose(ratings, country, kind, |(c, _)| c.as_deref(), |(_, r)| r.as_str())
}

/// Writes `fields` on `work` at `local` rank, where what's there came from
/// a source `local` outranks or equals. A field an NFO gave before and this one
/// doesn't is forgotten ([`forget`]), unless another of the work's files'
/// NFOs gives it. It's locked when this NFO or another of its files' says
/// so.
#[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
async fn write_local(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    work: Uuid,
    fields: &LocalFields,
    content: Option<&(Option<String>, String)>,
    others: &Others,
    name_of: NameOf<'_>,
    seq: i64,
) -> Result<(), CatalogError> {
    let given = |field: &str| fields.gives(field, content.is_some());
    let locked = others.locked || fields.locked;
    let keep = |field: &str| given(field) || others.gives.iter().any(|f| f == field);
    forget(tx, work, &keep, !locked, name_of, seq).await?;
    let current = sqlx::query!(
        r#"SELECT title, original_title, summary, tagline, date, year, content_rating, rating_country, field_sources
           FROM works WHERE id = ?1"#,
        work
    )
    .fetch_one(&mut **tx)
    .await?;
    let mut sources = sources_of(&current.field_sources);
    let mut may = |field: &str| -> bool {
        let source = sources.get(field).and_then(Value::as_str).unwrap_or("provider");
        let ok = given(field) && rank(source) >= rank("local");
        if ok {
            sources.insert(field.into(), "local".into());
        }
        ok
    };
    let pick = |ok: bool, new: &Option<String>, old: Option<String>| if ok { new.clone() } else { old };
    let title = match &fields.title {
        Some(given) if may("title") => given.clone(),
        _ => current.title,
    };
    let original_title = pick(may("original_title"), &fields.original_title, current.original_title);
    let summary = pick(may("summary"), &fields.summary, current.summary);
    let tagline = pick(may("tagline"), &fields.tagline, current.tagline);
    let date = pick(may("date"), &fields.date, current.date);
    let year = if may("year") { fields.year } else { current.year };
    let (content_rating, rating_country) = match content {
        Some((rating_country, rating)) if may("content_rating") => (Some(rating.clone()), rating_country.clone()),
        _ => (current.content_rating, current.rating_country),
    };
    let tags = [
        ("genre", may("genres"), &fields.genres),
        ("studio", may("studios"), &fields.studios),
        ("tag", may("tags"), &fields.tags),
    ];
    if may("cast") {
        crate::people::write_cast(tx, context, work, &fields.cast, seq).await?;
    }
    let field_sources = Value::Object(sources).to_string();
    let sort = sort_title(&title);
    sqlx::query!(
        "UPDATE works SET title = ?2, sort_title = CASE WHEN json_extract(field_sources, '$.sort_title') = 'owner'
                 THEN sort_title ELSE ?3 END, original_title = ?4, summary = ?5, tagline = ?6, date = ?7,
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
    crate::labels::rate(tx, work).await?;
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

/// Leaves `work`'s `local` fields but those `keep` names to providers,
/// which write them at their next match or refresh. A work no provider
/// will write (not yet identified, the owner's own, or locked after:
/// `unlock` false) loses
/// their values, but for its title and year, which its files' names give
/// again (`generated`). `unlock` lifts a lock an NFO set.
async fn forget(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    keep: &(dyn Fn(&str) -> bool + Sync),
    unlock: bool,
    name_of: NameOf<'_>,
    seq: i64,
) -> Result<(), CatalogError> {
    let row = sqlx::query!(
        r#"SELECT kind, origin, title, year, refresh_locked AS "locked!: bool", field_sources FROM works WHERE id = ?1"#,
        work
    )
    .fetch_one(&mut **tx)
    .await?;
    // No provider will write it: not yet identified, the owner's own, or
    // locked after.
    let clear = row.origin != "provider" || !unlock;
    let mut sources = sources_of(&row.field_sources);
    let (mut title, mut year) = (row.title, row.year);
    let mut cleared = Vec::new();
    let forgotten: Vec<&str> = LOCAL_FIELDS
        .iter()
        .copied()
        .filter(|field| !keep(field) && sources.get(*field).and_then(Value::as_str) == Some("local"))
        .collect();
    let named = match clear && forgotten.iter().any(|f| matches!(*f, "title" | "year")) {
        true => named_of_work(tx, work, &row.kind, name_of).await?,
        false => None,
    };
    for field in forgotten {
        if clear && matches!(field, "title" | "year") {
            // Its files' names give them again; with none there, they stay.
            let Some(named) = &named else { continue };
            sources.insert(field.into(), "generated".into());
            match field {
                "title" => title.clone_from(&named.title),
                _ => year = named.year.map(i64::from),
            }
        } else {
            sources.remove(field);
            // A provider never replaces local credit rows or public tags,
            // and supplies age ratings for shows but not individual episodes.
            if clear || matches!(field, "cast" | "tags") || (field == "content_rating" && row.kind == "episode") {
                cleared.push(field);
            }
        }
    }
    let field_sources = Value::Object(sources).to_string();
    let sort = sort_title(&title);
    let locked = row.locked && !unlock;
    sqlx::query!(
        "UPDATE works SET title = ?2, sort_title = CASE WHEN json_extract(field_sources, '$.sort_title') = 'owner'
                 THEN sort_title ELSE ?3 END, year = ?4, field_sources = ?5, refresh_locked = ?6,
             revision = revision + 1, seq = ?7
         WHERE id = ?1",
        work,
        title,
        sort,
        year,
        field_sources,
        locked,
        seq
    )
    .execute(&mut **tx)
    .await?;
    for field in cleared {
        clear_field(tx, work, field).await?;
    }
    crate::labels::rate(tx, work).await?;
    Ok(())
}

/// The title and year the name of `work`'s first file there gives.
async fn named_of_work(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    kind: &str,
    name_of: NameOf<'_>,
) -> Result<Option<Named>, CatalogError> {
    let path = sqlx::query_scalar!(
        "SELECT f.path FROM copies c JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id
         WHERE c.work_id = ?1 AND f.missing_since IS NULL ORDER BY c.added, c.id, p.position LIMIT 1",
        work
    )
    .fetch_optional(&mut **tx)
    .await?;
    Ok(path.map(|path| name_of(kind, &path)))
}

/// Empties one of [`LOCAL_FIELDS`] other than the title and year.
async fn clear_field(tx: &mut Transaction<'static, Sqlite>, work: Uuid, field: &str) -> Result<(), CatalogError> {
    match field {
        "original_title" => {
            sqlx::query!("UPDATE works SET original_title = NULL WHERE id = ?1", work).execute(&mut **tx).await?
        }
        "summary" => sqlx::query!("UPDATE works SET summary = NULL WHERE id = ?1", work).execute(&mut **tx).await?,
        "tagline" => sqlx::query!("UPDATE works SET tagline = NULL WHERE id = ?1", work).execute(&mut **tx).await?,
        "date" => sqlx::query!("UPDATE works SET date = NULL WHERE id = ?1", work).execute(&mut **tx).await?,
        "content_rating" => {
            sqlx::query!("UPDATE works SET content_rating = NULL, rating_country = NULL WHERE id = ?1", work)
                .execute(&mut **tx)
                .await?
        }
        "cast" => {
            sqlx::query!("DELETE FROM credits WHERE work_id = ?1 AND role = 'cast' AND source = 'local'", work)
                .execute(&mut **tx)
                .await?
        }
        "tags" | "genres" | "studios" => {
            let kind = field.trim_end_matches('s');
            sqlx::query!("DELETE FROM work_tags WHERE work_id = ?1 AND kind = ?2", work, kind)
                .execute(&mut **tx)
                .await?
        }
        _ => return Ok(()),
    };
    Ok(())
}

/// What [`picture_missing`] found: the works whose local artwork it gave
/// again, and the locations of the files that had the picture, to scan.
#[derive(Debug, Default)]
pub(crate) struct PictureMissing {
    pub works: Vec<Uuid>,
    pub locations: Vec<Uuid>,
}

/// Forgets the pictures stored as `hash` that files' `sidecars` name, and
/// gives their works their local artwork again: the blob is gone from the
/// store, so the next scan of their locations reads them again.
pub(crate) async fn picture_missing(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    hash: &str,
) -> Result<PictureMissing, CatalogError> {
    let mut found = PictureMissing::default();
    // Only a hash as the store names them is looked for.
    if !(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))) {
        return Ok(found);
    }
    let files = sqlx::query!(
        r#"SELECT id AS "id!: Uuid", location_id AS "location!: Uuid", sidecars FROM files
           WHERE instr(sidecars, ?1) > 0"#,
        hash
    )
    .fetch_all(&mut **tx)
    .await?;
    for file in files {
        let had = artwork_of(&file.sidecars);
        let kept: Vec<ArtworkSidecar> = had.iter().filter(|a| a.hash.as_deref() != Some(hash)).cloned().collect();
        if kept.len() == had.len() {
            continue;
        }
        let written = with_artwork(&file.sidecars, &kept);
        sqlx::query!("UPDATE files SET sidecars = ?2 WHERE id = ?1", file.id, written).execute(&mut **tx).await?;
        found.locations.push(file.location);
        found.works.extend(
            sqlx::query_scalar!(
                r#"SELECT c.work_id AS "w!: Uuid" FROM copy_parts p JOIN copies c ON c.id = p.copy_id
                   WHERE p.file_id = ?1"#,
                file.id
            )
            .fetch_all(&mut **tx)
            .await?,
        );
    }
    let blob = format!("blob:{hash}");
    found.works.extend(
        sqlx::query_scalar!(
            r#"SELECT DISTINCT work_id AS "w!: Uuid" FROM artwork WHERE blob = ?1 AND source = 'local'"#,
            blob
        )
        .fetch_all(&mut **tx)
        .await?,
    );
    found.works.sort_unstable();
    found.works.dedup();
    found.locations.sort_unstable();
    found.locations.dedup();
    for work in &found.works {
        local_artwork(tx, context, *work).await?;
    }
    Ok(found)
}

/// Gives `work` its local artwork again, from the pictures beside its
/// files, the first copy's first: one of each kind. A missing file's
/// count only for kinds no file there gives, as the scan doesn't look at
/// them: a share half mounted keeps its works' pictures, and a file there
/// whose picture changed isn't hidden by a missing one's. A kind's chosen
/// picture is then the owner's, else the local one, else the one chosen
/// before, else the provider's best (catalog.md#artwork).
///
/// An episode's files carry its season's and show's pictures too, their
/// kinds named `season.poster`, `show.backdrop` (scanning.md#sidecars): its
/// season and show take theirs again with it, from all their episodes'
/// files.
pub(crate) async fn local_artwork(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    work: Uuid,
) -> Result<(), CatalogError> {
    local_artwork_for(tx, context, work, |_| true).await
}

/// As [`local_artwork`], skipping seasons and shows already covered
/// in the same batch.
pub(crate) async fn local_artwork_for(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    work: Uuid,
    mut include: impl FnMut(Uuid) -> bool,
) -> Result<(), CatalogError> {
    let Some(tree) = sqlx::query!(
        r#"SELECT kind, parent_id AS "parent?: Uuid", root_id AS "root!: Uuid" FROM works WHERE id = ?1"#,
        work
    )
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(());
    };
    own_artwork(tx, context, work, &tree.kind).await?;
    if tree.kind == "episode" {
        if let Some(parent) = tree.parent
            && parent != tree.root
            && include(parent)
        {
            own_artwork(tx, context, parent, "season").await?;
        }
        if include(tree.root) {
            own_artwork(tx, context, tree.root, "show").await?;
        }
    }
    Ok(())
}

/// [`local_artwork`] for `work` alone, of `kind`.
async fn own_artwork(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    work: Uuid,
    kind: &str,
) -> Result<(), CatalogError> {
    let (sidecars, prefix) = match kind {
        "show" | "season" => (
            sqlx::query_scalar!(
                "SELECT f.sidecars FROM works e JOIN copies c ON c.work_id = e.id JOIN copy_parts p ON p.copy_id = c.id
                 JOIN files f ON f.id = p.file_id
                 WHERE e.kind = 'episode' AND (e.parent_id = ?1 OR e.root_id = ?1) AND c.part_of IS NULL
                 ORDER BY f.missing_since IS NOT NULL, f.path",
                work
            )
            .fetch_all(&mut **tx)
            .await?,
            if kind == "show" { "show." } else { "season." },
        ),
        _ => (
            sqlx::query_scalar!(
                "SELECT f.sidecars FROM copies c JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id
                 WHERE c.work_id = ?1 ORDER BY f.missing_since IS NOT NULL, c.added, c.id, p.position",
                work
            )
            .fetch_all(&mut **tx)
            .await?,
            "",
        ),
    };
    let mut wanted: Vec<ArtworkSidecar> = Vec::new();
    for mut picture in sidecars.iter().flat_map(|s| artwork_of(s)) {
        // Its own kinds have no prefix; a show's and season's theirs.
        let own = if prefix.is_empty() {
            !picture.kind.contains('.')
        } else if let Some(kind) = picture.kind.strip_prefix(prefix) {
            picture.kind = kind.to_owned();
            true
        } else {
            false
        };
        if own && picture.hash.is_some() && !wanted.iter().any(|w| w.kind == picture.kind) {
            wanted.push(picture);
        }
    }
    let had = sqlx::query!(
        r#"SELECT kind, blob AS "blob!", width, height FROM artwork
           WHERE work_id = ?1 AND source = 'local' AND blob IS NOT NULL ORDER BY kind"#,
        work
    )
    .fetch_all(&mut **tx)
    .await?;
    let blob = |p: &ArtworkSidecar| p.hash.as_ref().map(|h| format!("blob:{h}")).unwrap_or_default();
    let mut now: Vec<(String, String, Option<i64>, Option<i64>)> =
        wanted.iter().map(|p| (p.kind.clone(), blob(p), p.width, p.height)).collect();
    now.sort();
    // Its size too: a picture read again turned as its EXIF says keeps its
    // blob, and takes its new size.
    let before: Vec<(String, String, Option<i64>, Option<i64>)> =
        had.into_iter().map(|r| (r.kind, r.blob, r.width, r.height)).collect();
    let mut before = before;
    before.sort();
    let mut changed = before != now;
    if changed {
        sqlx::query!("DELETE FROM artwork WHERE work_id = ?1 AND source = 'local'", work).execute(&mut **tx).await?;
        for picture in &wanted {
            let id = context.new_id();
            let blob = blob(picture);
            sqlx::query!(
                "INSERT INTO artwork (id, work_id, kind, source, blob, width, height, rank, chosen, fetch_tier)
                 VALUES (?1, ?2, ?3, 'local', ?4, ?5, ?6, 0, 0, coalesce((SELECT CASE WHEN w.parent_id IS NULL AND ?3 IN ('poster', 'square') THEN 0
                                     WHEN w.parent_id IS NULL THEN 1
                                     WHEN w.kind IN ('season', 'album', 'video_group') AND ?3 IN ('poster', 'square') THEN 2
                                     WHEN w.kind IN ('season', 'album', 'video_group') THEN 3 ELSE 4 END
                           FROM works w WHERE w.id = ?2), 4))",
                id,
                work,
                picture.kind,
                blob,
                picture.width,
                picture.height
            )
            .execute(&mut **tx)
            .await?;
        }
    }
    let kinds =
        sqlx::query_scalar!("SELECT DISTINCT kind FROM artwork WHERE work_id = ?1", work).fetch_all(&mut **tx).await?;
    for kind in kinds {
        let chosen = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", source FROM artwork WHERE work_id = ?1 AND kind = ?2 AND chosen = 1 LIMIT 1"#,
            work,
            kind
        )
        .fetch_optional(&mut **tx)
        .await?;
        if chosen.as_ref().is_some_and(|c| c.source == "owner") {
            continue;
        }
        let best = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM artwork WHERE work_id = ?1 AND kind = ?2
               ORDER BY source = 'local' DESC, rank, id LIMIT 1"#,
            work,
            kind
        )
        .fetch_one(&mut **tx)
        .await?;
        // A local picture goes first; without one, a provider's chosen
        // before stays.
        let local =
            sqlx::query_scalar!(r#"SELECT source = 'local' AS "local!: bool" FROM artwork WHERE id = ?1"#, best)
                .fetch_one(&mut **tx)
                .await?;
        let pick = match &chosen {
            Some(c) if !local && c.source != "local" => continue,
            _ => best,
        };
        if chosen.as_ref().map(|c| c.id) != Some(pick) {
            sqlx::query!("UPDATE artwork SET chosen = (id = ?3) WHERE work_id = ?1 AND kind = ?2", work, kind, pick)
                .execute(&mut **tx)
                .await?;
            changed = true;
        }
    }
    if changed {
        // A provider's picture it no longer lists was kept only while shown.
        crate::artwork::drop_unlisted(tx, work).await?;
        let seq = next_seq(tx).await?;
        sqlx::query!("UPDATE works SET revision = revision + 1, seq = ?2 WHERE id = ?1", work, seq)
            .execute(&mut **tx)
            .await?;
    }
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
            reader: 1,
            path: "Heat (1995)/Heat (1995).nfo".into(),
            size: 120,
            modified: Some(5),
            version: None,
            ids: vec![("tmdb".into(), "949".into())],
            title: Some("Heat".into()),
            year: Some(1995),
            edition: None,
            said: true,
            gives: vec!["title".into()],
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
