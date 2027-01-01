//! Search ([catalog.md](../../../specs/catalog.md#search)): finding works
//! by their names through slips.
//!
//! A query's words are found as typed through FTS5 (`search_words`, and
//! `search_chars` for Chinese and Japanese), kept from the names by the
//! catalog's triggers. Slips (a word nothing has standing for the closest
//! words that exist, words written together or apart, names alike enough)
//! come from an index of every word of every name kept in memory, built in
//! the background and again from the catalog's changes at most every
//! [`BUILD_EVERY`]; until it's built, words are found as typed only.
//!
//! The index knows each name's work and what an [`Access`] reads of it, so
//! a profile's slips come only from the names of works it sees: a word
//! only a hidden work has never stands for what was typed, nor takes the
//! place of one it sees (catalog.md#search).
//!
//! So far it finds works by their titles, sort and original titles and
//! aliases; people, collections and Live TV come with them.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use jobs::{CpuError, CpuPool};
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use uuid::Uuid;

use crate::access::WorkAccess;
use crate::double_files::Files;
use crate::{Access, Catalog, CatalogError};

/// What a kind's results come to unless the request says.
pub const RESULTS: u32 = 40;
/// The most a kind's results come to.
pub const RESULTS_AT_MOST: u32 = 200;
/// A query's length, in characters.
pub const QUERY_AT_MOST: usize = 200;
/// How often, at most, the index of slips is built again from the
/// catalog's changes.
pub const BUILD_EVERY: Duration = Duration::from_secs(30);

/// Names read from the database for each query, shortest first: those that
/// are the whole query or begin with it are among the shortest.
const NAMES_AT_MOST: i64 = 1000;
/// Closest words a slipped word stands for, at most.
const SLIPS_AT_MOST: usize = 16;
/// Ways of reading a word written together as several, at most.
const SPLITS_AT_MOST: usize = 4;
/// Names alike enough that are looked up, at most.
const ALIKE_AT_MOST: usize = 200;
/// Accesses whose works seen are kept, for the index they were worked out
/// on: a household has a few.
const SEEN_KEPT: usize = 8;
/// A year at the end of a query is one of these.
const YEARS: std::ops::RangeInclusive<i64> = 1800..=2199;

/// A work found, best first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub id: Uuid,
    pub kind: String,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i64>,
    /// Whether a copy of it plays now.
    pub available: bool,
    /// Whether the profile searching has watched it.
    pub watched: bool,
}

/// Search, with its index of slips. Cheap to clone.
#[derive(Clone)]
pub struct Search {
    inner: Arc<Inner>,
}

struct Inner {
    catalog: Catalog,
    cpu: CpuPool,
    words: RwLock<Option<Arc<Words>>>,
    /// The works each access sees of the index, latest used last.
    seen: Mutex<Vec<(Access, Arc<Seen>)>>,
    building: AtomicBool,
    /// When a build last started, or last made a new index, on the clock's
    /// `elapsed`.
    checked: Mutex<Option<Duration>>,
}

impl Search {
    /// Search over `catalog`, looking for slips in `cpu`'s turns.
    pub fn new(catalog: Catalog, cpu: CpuPool) -> Self {
        Self {
            inner: Arc::new(Inner {
                catalog,
                cpu,
                words: RwLock::new(None),
                seen: Mutex::new(Vec::new()),
                building: AtomicBool::new(false),
                checked: Mutex::new(None),
            }),
        }
    }

    /// Whether the index of slips is built: until it is, words are found as
    /// typed only.
    pub fn ready(&self) -> bool {
        self.words().is_some()
    }

    /// Starts building the index of slips in the background, unless it's
    /// being built, or a build started or made a new index within
    /// [`BUILD_EVERY`].
    /// Never waits for it. Outside an async runtime, does nothing.
    pub fn refresh(&self) {
        let now = self.inner.catalog.context.clock().elapsed();
        let due = self.checked().is_none_or(|checked| now.saturating_sub(checked) >= BUILD_EVERY);
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        if !due || self.inner.building.swap(true, Ordering::SeqCst) {
            return;
        }
        let search = self.clone();
        runtime.spawn(async move {
            // Let go of however the build ends, a panic included.
            let _building = Building(&search.inner.building);
            if let Err(err) = search.build().await {
                tracing::warn!("the index of slips couldn't be built: {err}");
            }
        });
    }

    /// Builds the index of slips now, if the catalog changed since it was
    /// last built. Whether the index is new.
    pub async fn build(&self) -> Result<bool, CatalogError> {
        // From its start, so the next is due [`BUILD_EVERY`] after this one
        // started, and a build that fails or panics isn't tried again at
        // once.
        self.set_checked();
        let catalog = &self.inner.catalog;
        let mut read = catalog.db.read().begin().await?;
        let seq = sqlx::query_scalar!(r#"SELECT value AS "v!: i64" FROM catalog_seq WHERE id = 1"#)
            .fetch_one(&mut *read)
            .await?;
        if self.words().is_some_and(|words| words.seq == seq) {
            return Ok(false);
        }
        let names: Vec<(Uuid, String)> =
            sqlx::query!(r#"SELECT id AS "id!: Uuid", name FROM search_names WHERE kind = 'work'"#)
                .fetch_all(&mut *read)
                .await?
                .into_iter()
                .map(|row| (row.id, row.name))
                .collect();
        // What an access reads of each named work: its kind, age and
        // labels (its show's), and its libraries.
        let mut works: HashMap<Uuid, Indexed> = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.min_age FROM works w
               WHERE w.id IN (SELECT id FROM search_names WHERE kind = 'work')"#
        )
        .fetch_all(&mut *read)
        .await?
        .into_iter()
        .map(|row| {
            let min_age = row.min_age.and_then(|a| u8::try_from(a).ok());
            (
                row.id,
                Indexed {
                    access: WorkAccess { kind: row.kind, min_age, labels: Vec::new(), own_labels: Vec::new() },
                    ..Indexed::default()
                },
            )
        })
        .collect();
        let labels = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", t.value FROM works w
               JOIN work_tags t ON t.work_id = w.root_id AND t.kind = 'label'
               WHERE w.id IN (SELECT id FROM search_names WHERE kind = 'work')"#
        )
        .fetch_all(&mut *read)
        .await?;
        for row in labels {
            if let Some(work) = works.get_mut(&row.id) {
                work.access.labels.push(row.value);
            }
        }
        // A season's or an episode's own, and an episode's season's: they
        // only hide it (catalog.md#access).
        let own = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", t.value FROM works w
               JOIN work_tags t ON t.work_id IN (w.id, w.parent_id) AND t.work_id <> w.root_id AND t.kind = 'label'
               WHERE w.id IN (SELECT id FROM search_names WHERE kind = 'work')"#
        )
        .fetch_all(&mut *read)
        .await?;
        for row in own {
            if let Some(work) = works.get_mut(&row.id) {
                work.access.own_labels.push(row.value);
            }
        }
        let libraries = sqlx::query!(
            r#"SELECT work_id AS "id!: Uuid", library_id AS "library!: Uuid" FROM library_works
               WHERE work_id IN (SELECT id FROM search_names WHERE kind = 'work')"#
        )
        .fetch_all(&mut *read)
        .await?;
        for row in libraries {
            if let Some(work) = works.get_mut(&row.id) {
                work.libraries.push(row.library);
            }
        }
        let files = Files::read(&mut read, None).await?;
        drop(read);
        // On a thread of its own, so it neither waits behind a scan's
        // pictures on the processor pool nor, as long work, takes a turn
        // from a search or a library's page ([`CpuPool::run_soon`]).
        // [`Self::refresh`] starts one build at a time.
        let words =
            tokio::task::spawn_blocking(move || Words::build(seq, &names, works, files)).await.map_err(|_| CpuError)?;
        let mut kept = self.inner.words.write().unwrap_or_else(PoisonError::into_inner);
        // A build that read the catalog earlier never replaces a later
        // one's.
        if kept.as_ref().is_some_and(|kept| kept.seq >= seq) {
            return Ok(false);
        }
        let old = kept.replace(Arc::new(words));
        drop(kept);
        // Freeing a large library's takes a while: not on this thread, nor
        // while searches wait to read the new one.
        tokio::task::spawn_blocking(move || drop(old));
        // And from its end, so a long build isn't followed by another at
        // once.
        self.set_checked();
        Ok(true)
    }

    /// The works whose names `query` finds that `access` sees, best
    /// first, with whether `profile` watched each, `limit` at most
    /// (catalog.md#search): a double file's episodes as the row they're in.
    pub async fn works(
        &self,
        query: &str,
        profile: Uuid,
        access: &Access,
        limit: u32,
    ) -> Result<Vec<Found>, CatalogError> {
        self.looked_up(query, Asking { profile, access, limit: at_most(limit), by_row: true }).await
    }

    /// [`Self::works`], with a double file's episodes each by itself: for
    /// what's asked of one of them alone.
    pub async fn works_apart(
        &self,
        query: &str,
        profile: Uuid,
        access: &Access,
        limit: u32,
    ) -> Result<Vec<Found>, CatalogError> {
        self.looked_up(query, Asking { profile, access, limit: at_most(limit), by_row: false }).await
    }

    async fn looked_up(&self, query: &str, asking: Asking<'_>) -> Result<Vec<Found>, CatalogError> {
        self.refresh();
        let words = fold(query);
        // Names kept in fullwidth letters are matched in them too.
        let fullwidth = has_fullwidth(query);
        // A year at the end keeps titles of that year or one either side,
        // unless none of those has the other words, as typed or through
        // slips: then it's a word of the title. Names alike enough come
        // last, when nothing else is found: of the year without its digits
        // first, then with them, of any year.
        if let [rest @ .., last] = words.as_slice()
            && !rest.is_empty()
            && let Some(year) = year(last)
        {
            for (words, year) in [(rest, Some(year)), (words.as_slice(), None)] {
                let found = self.find(words, year, asking, fullwidth).await?;
                if !found.is_empty() {
                    return Ok(found);
                }
            }
            let found = self.alike(rest, Some(year), asking).await?;
            if !found.is_empty() {
                return Ok(found);
            }
            return self.alike(&words, None, asking).await;
        }
        let found = self.find(&words, None, asking, fullwidth).await?;
        if !found.is_empty() {
            return Ok(found);
        }
        self.alike(&words, None, asking).await
    }

    /// The works with a name alike enough to `words`' letters, of `year` or
    /// one either side if given, the most alike first.
    async fn alike(&self, words: &[String], year: Option<i64>, asking: Asking<'_>) -> Result<Vec<Found>, CatalogError> {
        let Asking { profile, access, .. } = asking;
        let Some(index) = self.words().filter(|_| !words.is_empty() && !words.iter().any(|w| has_cjk(w))) else {
            return Ok(Vec::new());
        };
        let seen = self.seen(&index, access).await?;
        let asked = words.concat();
        let ours: Vec<char> = asked.chars().collect();
        let alike = self.inner.cpu.run_soon(move || index.alike(&asked, &seen)).await?;
        let ids: Vec<Uuid> = alike.iter().map(|(id, _)| *id).collect();
        // The index may be older than the names: each work is kept only if
        // a name it has now is alike enough, so a name gone finds nothing.
        let mut best: HashMap<Uuid, (usize, NameRow)> = HashMap::new();
        for row in self.inner.catalog.names_of(&ids, year, profile, access).await? {
            let theirs: Vec<char> =
                fold(&row.name).into_iter().filter(|w| !has_cjk(w)).collect::<String>().chars().collect();
            let Some(share) = alike_share(&ours, &theirs) else {
                continue;
            };
            if best.get(&row.work).is_none_or(|(had, _)| *had < share) {
                best.insert(row.work, (share, row));
            }
        }
        let mut rows: Vec<(usize, NameRow)> = best.into_values().collect();
        rows.sort_by(|(a, x), (b, y)| b.cmp(a).then_with(|| x.sort_title.cmp(&y.sort_title)).then(x.work.cmp(&y.work)));
        let found = rows.into_iter().map(|(_, row)| row.found()).collect();
        self.inner.catalog.by_row_as_seen(found, asking).await
    }

    /// What `words` find, as typed and through slips, of `year` or one
    /// either side if given.
    async fn find(
        &self,
        words: &[String],
        year: Option<i64>,
        asking: Asking<'_>,
        fullwidth: bool,
    ) -> Result<Vec<Found>, CatalogError> {
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let Asking { profile, access, limit, .. } = asking;
        let catalog = &self.inner.catalog;
        let names = catalog.names_as_typed(words, year, profile, access, fullwidth).await?;
        let mut found = catalog.best_of(names, |names| rank_as_typed(words, names), asking).await?;
        let index = self.words();
        let Some(index) = index.filter(|_| found.len() < limit && !words.iter().any(|w| has_cjk(w))) else {
            return Ok(found);
        };
        // Slips, when a word is one nothing it sees has or the words as
        // typed find nothing; what they find comes after, the closest
        // first.
        // Off the async threads: for a profile that sees little, whether a
        // word is one it has may look through many.
        let seen = self.seen(&index, access).await?;
        let (asked, nothing_found) = (words.to_vec(), found.is_empty());
        let slips = self
            .inner
            .cpu
            .run_soon(move || {
                let unknown = asked.iter().any(|w| !index.has_prefix(w, &seen));
                if unknown || nothing_found { index.slips(&asked, &seen) } else { None }
            })
            .await?;
        if let Some(slips) = slips {
            let mut seen: HashSet<Uuid> = found.iter().map(|f| f.id).collect();
            let names = catalog.names_matching(&slips, year, profile, access).await?;
            let slipped = catalog.best_of(names, |names| rank_slipped(words, names), asking).await?;
            found.extend(slipped.into_iter().filter(|f| seen.insert(f.id)));
        }
        found.truncate(limit);
        Ok(found)
    }

    fn words(&self) -> Option<Arc<Words>> {
        self.inner.words.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The works of `index` that `access` sees: worked out once for each
    /// access and index, the last [`SEEN_KEPT`] kept.
    async fn seen(&self, index: &Arc<Words>, access: &Access) -> Result<Arc<Seen>, CatalogError> {
        if access.is_everything() {
            return Ok(Arc::new(Seen::all()));
        }
        {
            let mut kept = self.inner.seen.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(at) = kept.iter().position(|(a, s)| a == access && s.seq == index.seq) {
                let found = kept.remove(at);
                let seen = found.1.clone();
                kept.push(found);
                return Ok(seen);
            }
        }
        let (index_, access_) = (index.clone(), access.clone());
        let seen = Arc::new(self.inner.cpu.run_soon(move || index_.seen_by(&access_)).await?);
        // Kept for the newest index only: one worked out on an index since
        // replaced is used this once.
        let mut kept = self.inner.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if self.words().is_some_and(|newest| newest.seq > index.seq) {
            return Ok(seen);
        }
        kept.retain(|(a, s)| s.seq >= index.seq && !(a == access && s.seq == index.seq));
        if kept.len() >= SEEN_KEPT {
            kept.remove(0);
        }
        kept.push((access.clone(), seen.clone()));
        Ok(seen)
    }

    fn checked(&self) -> Option<Duration> {
        *self.inner.checked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_checked(&self) {
        let now = self.inner.catalog.context.clock().elapsed();
        *self.inner.checked.lock().unwrap_or_else(PoisonError::into_inner) = Some(now);
    }
}

/// Marks the index of slips as being built while it lives.
struct Building<'a>(&'a AtomicBool);

impl Drop for Building<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// A name of a work, with what ranking needs of the work.
#[derive(Clone)]
struct NameRow {
    work: Uuid,
    name: String,
    kind: String,
    title: String,
    sort_title: String,
    original_title: Option<String>,
    year: Option<i64>,
    available: bool,
    watched: bool,
}

impl NameRow {
    fn found(self) -> Found {
        Found {
            id: self.work,
            kind: self.kind,
            title: self.title,
            original_title: self.original_title,
            year: self.year,
            available: self.available,
            watched: self.watched,
        }
    }
}

impl Catalog {
    /// The names, of works the profile may see, that have every one of
    /// `words` as typed; of `year` or one either side, if given.
    async fn names_as_typed(
        &self,
        words: &[String],
        year: Option<i64>,
        profile: Uuid,
        access: &Access,
        fullwidth: bool,
    ) -> Result<Vec<NameRow>, CatalogError> {
        // Chinese and Japanese, written without spaces, are matched by
        // characters: by trigram from three, by scanning the names below.
        let (cjk, latin): (Vec<&String>, Vec<&String>) = words.iter().partition(|w| has_cjk(w));
        let (long, short): (Vec<&String>, Vec<&String>) = cjk.into_iter().partition(|w| w.chars().count() >= 3);
        // A query typed in fullwidth letters matches names kept in them
        // too, as the tokenizers keep them.
        let term = |w: &str, star: &str| {
            if fullwidth && w.chars().any(|c| c.is_ascii_alphanumeric()) {
                format!("(\"{w}\"{star} OR \"{}\"{star})", to_fullwidth(w))
            } else {
                format!("\"{w}\"{star}")
            }
        };
        let words = (!latin.is_empty()).then(|| latin.iter().map(|w| term(w, "*")).collect::<Vec<_>>().join(" AND "));
        let chars = (!long.is_empty()).then(|| long.iter().map(|w| term(w, "")).collect::<Vec<_>>().join(" AND "));
        let scan =
            (!short.is_empty()).then(|| Value::from(short.iter().map(|w| w.as_str()).collect::<Vec<_>>()).to_string());
        match (words, chars) {
            (Some(words), chars) => {
                let mut names =
                    self.names_matching_with(&words, chars.as_deref(), scan.as_deref(), year, profile, access).await?;
                // The names read are the shortest: when there are more, those
                // that begin with the query are read apart, so a long one
                // isn't left out.
                let cut = i64::try_from(names.len()).unwrap_or(i64::MAX) >= NAMES_AT_MOST;
                if cut && chars.is_none() && scan.is_none() {
                    let phrase = latin.iter().map(|w| w.as_str()).collect::<Vec<_>>().join(" ");
                    names.extend(self.names_matching(&format!("^\"{phrase}\"*"), year, profile, access).await?);
                }
                Ok(names)
            }
            (None, Some(chars)) => self.names_by_chars(&chars, scan.as_deref(), year, profile, access).await,
            (None, None) => self.names_scanned(scan.as_deref().unwrap_or("[]"), year, profile, access).await,
        }
    }

    /// The names an FTS5 query of `search_words` finds.
    async fn names_matching(
        &self,
        words: &str,
        year: Option<i64>,
        profile: Uuid,
        access: &Access,
    ) -> Result<Vec<NameRow>, CatalogError> {
        self.names_matching_with(words, None, None, year, profile, access).await
    }

    async fn names_matching_with(
        &self,
        words: &str,
        chars: Option<&str>,
        scan: Option<&str>,
        year: Option<i64>,
        profile: Uuid,
        access: &Access,
    ) -> Result<Vec<NameRow>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query_as!(
            NameRow,
            r#"SELECT c.id AS "work!: Uuid", c.name AS "name!", w.kind, w.title, w.sort_title, w.original_title, w.year,
                      EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = w.id AND lw.reachable > 0
                              AND (?7 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?7))))
                        AS "available!: bool",
                      EXISTS (SELECT 1 FROM work_states ws WHERE ws.profile_id = ?2 AND ws.work_id = w.id
                              AND (ws.watched = 1 OR ws.times_watched > 0)) AS "watched!: bool"
               FROM (SELECT sn.id, sn.name FROM search_words f JOIN search_names sn ON sn.rowid = f.rowid
                     JOIN works w ON w.id = sn.id
                     WHERE search_words MATCH ?1 AND sn.kind = 'work'
                       AND (?3 IS NULL OR sn.rowid IN (SELECT rowid FROM search_chars WHERE search_chars MATCH ?3))
                       AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?4) j WHERE instr(sn.words, j.value) = 0))
                       AND (?5 IS NULL OR w.year BETWEEN ?5 - 1 AND ?5 + 1)
                       AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                   AND (?7 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?7))))
                       AND (?8 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?8) r WHERE NOT (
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
          SELECT (?8 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?8) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?8, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?8, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
                     ORDER BY length(sn.name), sn.rowid LIMIT ?6) c
               JOIN works w ON w.id = c.id"#,
            words,
            profile,
            chars,
            scan,
            year,
            NAMES_AT_MOST,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows)
    }

    async fn names_by_chars(
        &self,
        chars: &str,
        scan: Option<&str>,
        year: Option<i64>,
        profile: Uuid,
        access: &Access,
    ) -> Result<Vec<NameRow>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query_as!(
            NameRow,
            r#"SELECT c.id AS "work!: Uuid", c.name AS "name!", w.kind, w.title, w.sort_title, w.original_title, w.year,
                      EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = w.id AND lw.reachable > 0
                              AND (?6 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?6))))
                        AS "available!: bool",
                      EXISTS (SELECT 1 FROM work_states ws WHERE ws.profile_id = ?2 AND ws.work_id = w.id
                              AND (ws.watched = 1 OR ws.times_watched > 0)) AS "watched!: bool"
               FROM (SELECT sn.id, sn.name FROM search_chars f JOIN search_names sn ON sn.rowid = f.rowid
                     JOIN works w ON w.id = sn.id
                     WHERE search_chars MATCH ?1 AND sn.kind = 'work'
                       AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) j WHERE instr(sn.words, j.value) = 0))
                       AND (?4 IS NULL OR w.year BETWEEN ?4 - 1 AND ?4 + 1)
                       AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                   AND (?6 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?6))))
                       AND (?7 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?7) r WHERE NOT (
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
          SELECT (?7 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?7) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?7, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?7, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
                     ORDER BY length(sn.name), sn.rowid LIMIT ?5) c
               JOIN works w ON w.id = c.id"#,
            chars,
            profile,
            scan,
            year,
            NAMES_AT_MOST,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows)
    }

    /// Names with every one of `scan` (a JSON array of one or two
    /// characters each) in them, read one by one.
    async fn names_scanned(
        &self,
        scan: &str,
        year: Option<i64>,
        profile: Uuid,
        access: &Access,
    ) -> Result<Vec<NameRow>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query_as!(
            NameRow,
            r#"SELECT c.id AS "work!: Uuid", c.name AS "name!", w.kind, w.title, w.sort_title, w.original_title, w.year,
                      EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = w.id AND lw.reachable > 0
                              AND (?5 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?5))))
                        AS "available!: bool",
                      EXISTS (SELECT 1 FROM work_states ws WHERE ws.profile_id = ?2 AND ws.work_id = w.id
                              AND (ws.watched = 1 OR ws.times_watched > 0)) AS "watched!: bool"
               FROM (SELECT sn.id, sn.name FROM search_names sn JOIN works w ON w.id = sn.id
                     WHERE sn.kind = 'work'
                       AND NOT EXISTS (SELECT 1 FROM json_each(?1) j
                                       WHERE instr(CASE WHEN j.value GLOB '*[a-z]*' THEN sn.words ELSE sn.name END,
                                                   j.value) = 0)
                       AND (?3 IS NULL OR w.year BETWEEN ?3 - 1 AND ?3 + 1)
                       AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                   AND (?5 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?5))))
                       AND (?6 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?6) r WHERE NOT (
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
          SELECT (?6 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?6) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?6, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?6, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
                     ORDER BY length(sn.name), sn.rowid LIMIT ?4) c
               JOIN works w ON w.id = c.id"#,
            scan,
            profile,
            year,
            NAMES_AT_MOST,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows)
    }

    /// The most asked for of what `names` belong to, best first by `ranked`,
    /// which has what's available first among equals. A word or two may find
    /// a thousand, and the rules are slow to check, so the most asked for
    /// alone are: only when one of them doesn't play for the access, and so
    /// would come later, is each looked at and all ranked again.
    async fn best_of(
        &self,
        mut names: Vec<NameRow>,
        ranked: impl Fn(Vec<NameRow>) -> Vec<Found>,
        asking: Asking<'_>,
    ) -> Result<Vec<Found>, CatalogError> {
        if asking.access.rules().is_empty() {
            return self.by_row_as_seen(ranked(names), asking).await;
        }
        let first = ranked(names.clone());
        // Those ranked first, as well as those listed: a double file's
        // episode is listed as another, which may not be among the names.
        let mut silent: HashSet<Uuid> = first.iter().take(asking.limit).map(|f| f.id).collect();
        let front = first.iter().take(asking.limit).map(|f| (f.id, f.kind.as_str()));
        for playing in self.playing(asking.access, front).await? {
            silent.remove(&playing);
        }
        let found = self.by_row_as_seen(first, asking).await?;
        silent.extend(found.iter().filter(|f| !f.available).map(|f| f.id));
        if !names.iter().any(|n| n.available && silent.contains(&n.work)) {
            return Ok(found);
        }
        let playing = self.playing(asking.access, names.iter().map(|n| (n.work, n.kind.as_str()))).await?;
        for name in &mut names {
            name.available &= playing.contains(&name.work);
        }
        self.by_row_as_seen(ranked(names), asking).await
    }

    /// Those of `works`, each with its kind, but the shows with no episode
    /// that `access` sees playing, and the episodes that play by no copy it
    /// gets. Their own rows in `library_works`, which the names are read
    /// with, count every episode and copy. [`Catalog::work_summaries`] counts
    /// how many of a show's play by the same rule.
    async fn playing<'a>(
        &self,
        access: &Access,
        works: impl Iterator<Item = (Uuid, &'a str)>,
    ) -> Result<HashSet<Uuid>, CatalogError> {
        // Each once, though it may have several names.
        let works: HashMap<Uuid, &str> = works.collect();
        let mut playing: HashSet<Uuid> = works.keys().copied().collect();
        let Some(rules) = access.rules_json() else { return Ok(playing) };
        let of = |kind: &str| works.iter().filter(|(_, k)| **k == kind).map(|(work, _)| *work).collect::<Vec<_>>();
        let (shows, episodes) = (of("show"), of("episode"));
        for (episode, (_, plays)) in self.copies_seen(access, &episodes).await? {
            if plays == 0 {
                playing.remove(&episode);
            }
        }
        if shows.is_empty() {
            return Ok(playing);
        }
        let silent = crate::ids_json(&self.silent_episodes(access, Some(&shows), None).await?);
        let (asked, libraries, rules) = (crate::ids_json(&shows), access.libraries_json(), Some(rules));
        // Each up to the first of its episodes that plays.
        let seen: HashSet<Uuid> = sqlx::query_scalar!(
            r#"SELECT s.id AS "id!: Uuid" FROM (SELECT unhex(value) AS id FROM json_each(?1)) s
               WHERE EXISTS (SELECT 1 FROM libraries b CROSS JOIN library_works v INDEXED BY library_works_by_root
                               ON v.library_id = b.id AND v.root_id = s.id AND v.kind = 'episode'
                             CROSS JOIN works w ON w.id = v.work_id
                             WHERE v.reachable > 0 AND v.work_id NOT IN (SELECT unhex(value) FROM json_each(?4))
                               AND (?2 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?2)))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))"#,
            asked,
            libraries,
            rules,
            silent
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .collect();
        for show in shows.iter().filter(|show| !seen.contains(show)) {
            playing.remove(show);
        }
        Ok(playing)
    }

    /// [`Self::by_row`], each available as [`Self::playing`] has it.
    async fn by_row_as_seen(&self, found: Vec<Found>, asking: Asking<'_>) -> Result<Vec<Found>, CatalogError> {
        let mut rows = self.by_row(found, asking).await?;
        let playing = self.playing(asking.access, rows.iter().map(|f| (f.id, f.kind.as_str()))).await?;
        for row in &mut rows {
            row.available &= playing.contains(&row.id);
        }
        Ok(rows)
    }

    /// The most asked for of `found`, as lists have them: a double file's
    /// episode as the one whose row it's in, once, where the first of them
    /// was found. One that row doesn't name (it's of another season) stays
    /// itself.
    async fn by_row(&self, mut found: Vec<Found>, asking: Asking<'_>) -> Result<Vec<Found>, CatalogError> {
        let Asking { profile, access, limit, by_row } = asking;
        if !by_row {
            found.truncate(limit);
            return Ok(found);
        }
        let mut listed = HashSet::new();
        let mut rows = Vec::new();
        // As many at a time as are asked for: a word or two may find a
        // thousand.
        for some in found.chunks(limit.max(1)) {
            let episodes: Vec<Uuid> = some.iter().filter(|f| f.kind == "episode").map(|f| f.id).collect();
            let follows = self.follows(access, &episodes).await?;
            let mut row_of: HashMap<Uuid, Found> = HashMap::new();
            if !follows.is_empty() {
                let firsts: Vec<Uuid> = follows.values().copied().collect();
                let also = self.also_in_row(access, &firsts).await?;
                for row in self.names_of(&firsts, None, profile, access).await? {
                    let first = row.found();
                    let named = also.get(&first.id).into_iter().flatten();
                    row_of.extend(named.map(|also| (also.id, first.clone())));
                }
            }
            rows.extend(some.iter().map(|f| row_of.get(&f.id).unwrap_or(f)).filter(|f| listed.insert(f.id)).cloned());
            if rows.len() >= limit {
                rows.truncate(limit);
                break;
            }
        }
        Ok(rows)
    }

    /// The names now of works of `ids` the profile may see.
    async fn names_of(
        &self,
        ids: &[Uuid],
        year: Option<i64>,
        profile: Uuid,
        access: &Access,
    ) -> Result<Vec<NameRow>, CatalogError> {
        let wanted = crate::ids_json(ids);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query_as!(
            NameRow,
            r#"SELECT w.id AS "work!: Uuid", sn.name, w.kind, w.title, w.sort_title, w.original_title, w.year,
                      EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = w.id AND lw.reachable > 0
                              AND (?4 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?4))))
                        AS "available!: bool",
                      EXISTS (SELECT 1 FROM work_states ws WHERE ws.profile_id = ?2 AND ws.work_id = w.id
                              AND (ws.watched = 1 OR ws.times_watched > 0)) AS "watched!: bool"
               FROM search_names sn JOIN works w ON w.id = sn.id
               WHERE sn.kind = 'work' AND sn.id IN (SELECT unhex(value) FROM json_each(?1))
                 AND (?3 IS NULL OR w.year BETWEEN ?3 - 1 AND ?3 + 1)
                 AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                   AND (?4 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?4))))
                       AND (?5 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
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
          SELECT (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?5, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?5, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))"#,
            wanted,
            profile,
            year,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows)
    }
}

/// Who a search is for, and how its results are listed.
#[derive(Clone, Copy)]
struct Asking<'a> {
    profile: Uuid,
    access: &'a Access,
    /// How many are asked for.
    limit: usize,
    /// A double file's episodes as the row they're in, or each by itself.
    by_row: bool,
}

/// How many results are given of `limit` asked for.
fn at_most(limit: u32) -> usize {
    usize::try_from(limit.clamp(1, RESULTS_AT_MOST)).unwrap_or(usize::MAX)
}

/// How well a name has the query's words, best first: the whole name, the
/// name's start, a word of the name onwards, anywhere. Each of the query's
/// words may be cut short, or with `whole` only the last.
pub(crate) fn tier(query: &[String], name: &[String], whole: bool) -> u8 {
    let last = query.len().saturating_sub(1);
    let from = |start: usize| {
        name.len().saturating_sub(start) >= query.len()
            && query
                .iter()
                .zip(&name[start..])
                .enumerate()
                .all(|(n, (q, word))| if whole && n < last { word == q } else { word.starts_with(q.as_str()) })
    };
    if query == name {
        0
    } else if from(0) {
        1
    } else if (1..name.len()).any(from) {
        2
    } else {
        3
    }
}

/// Movies, shows, artists and books before their episodes, albums and
/// tracks.
fn kind_rank(kind: &str) -> u8 {
    match kind {
        "movie" | "show" | "artist" | "book" | "podcast" | "video_group" => 0,
        _ => 1,
    }
}

/// The works the names belong to, each once, best first; among equals,
/// what's watched, then what's available.
fn rank_as_typed(query: &[String], names: Vec<NameRow>) -> Vec<Found> {
    rank(names, |name| u32::from(tier(query, name, false)))
}

/// As [`rank_as_typed`], the closest to the query first.
fn rank_slipped(query: &[String], names: Vec<NameRow>) -> Vec<Found> {
    rank(names, |name| closeness(query, name).saturating_mul(4).saturating_add(u32::from(tier(query, name, false))))
}

fn rank(names: Vec<NameRow>, score: impl Fn(&[String]) -> u32) -> Vec<Found> {
    let mut best: HashMap<Uuid, (u32, NameRow)> = HashMap::new();
    for row in names {
        let score = score(&fold(&row.name));
        match best.get(&row.work) {
            Some((had, _)) if *had <= score => {}
            _ => {
                best.insert(row.work, (score, row));
            }
        }
    }
    let mut ranked: Vec<(u32, NameRow)> = best.into_values().collect();
    ranked.sort_by(|(a, x), (b, y)| {
        (a, kind_rank(&x.kind), !x.watched, !x.available, &x.sort_title, x.work).cmp(&(
            b,
            kind_rank(&y.kind),
            !y.watched,
            !y.available,
            &y.sort_title,
            y.work,
        ))
    });
    ranked.into_iter().map(|(_, row)| row.found()).collect()
}

/// How far a name's words are from the query's: for each word of the
/// query, the fewest slips to a word of the name, or two words of it
/// written together.
fn closeness(query: &[String], name: &[String]) -> u32 {
    let joined: Vec<String> = name.windows(2).map(|pair| pair.concat()).collect();
    let mut total: u32 = 0;
    for word in query {
        let nearest = name
            .iter()
            .chain(&joined)
            .map(|n| if n.starts_with(word.as_str()) { 0 } else { prefix_distance(word, n) })
            .min()
            .unwrap_or(u32::MAX);
        total = total.saturating_add(nearest);
    }
    // Written apart where the name has them together.
    if query.len() > 1 && name.concat().contains(&query.concat()) { total.min(1) } else { total }
}

/// Edits from `word` to `other`, or to its start as long as `word`, typed
/// so far.
fn prefix_distance(word: &str, other: &str) -> u32 {
    let start: String = other.chars().take(word.chars().count()).collect();
    distance(word, other).min(distance(word, &start))
}

/// Letters added, dropped, changed or two swapped (the optimal string
/// alignment distance).
fn distance(a: &str, b: &str) -> u32 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let width = b.len() + 1;
    let mut d = vec![0u32; (a.len() + 1) * width];
    let at = |i: usize, j: usize| i * width + j;
    for i in 0..=a.len() {
        d[at(i, 0)] = u32::try_from(i).unwrap_or(u32::MAX);
    }
    for j in 0..=b.len() {
        d[at(0, j)] = u32::try_from(j).unwrap_or(u32::MAX);
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = u32::from(a[i - 1] != b[j - 1]);
            let mut best = (d[at(i - 1, j)] + 1).min(d[at(i, j - 1)] + 1).min(d[at(i - 1, j - 1)] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[at(i - 2, j - 2)] + 1);
            }
            d[at(i, j)] = best;
        }
    }
    d[at(a.len(), b.len())]
}

/// Letters of `a` found in `b` in the same order (the longest common
/// subsequence).
fn in_order(a: &[char], b: &[char]) -> usize {
    let mut row = vec![0usize; b.len() + 1];
    for &x in a {
        let mut diagonal = 0;
        for (j, &y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if x == y { diagonal + 1 } else { above.max(row[j]) };
            diagonal = above;
        }
    }
    row[b.len()]
}

/// How alike a name's letters are to the query's, in thousandths of the
/// longer, if they're alike enough: three letters in four at least, in
/// the same order.
fn alike_share(ours: &[char], theirs: &[char]) -> Option<usize> {
    if ours.len() < 4 || theirs.len() * 4 < ours.len() * 3 || ours.len() * 4 < theirs.len() * 3 {
        return None;
    }
    let longer = ours.len().max(theirs.len());
    let shared = in_order(ours, theirs);
    (shared * 4 >= longer * 3).then(|| shared * 1000 / longer)
}

/// How many slips a word of `len` letters may have.
fn slips_for(len: usize) -> u32 {
    if len >= 8 { 2 } else { 1 }
}

/// Which of an index's works an access sees, by their place.
struct Seen {
    /// `None`: all of them.
    works: Option<Vec<bool>>,
    /// The index's change counter it was worked out at.
    seq: i64,
}

impl Seen {
    fn all() -> Self {
        Self { works: None, seq: 0 }
    }

    fn has(&self, work: u32) -> bool {
        self.works
            .as_ref()
            .is_none_or(|seen| usize::try_from(work).ok().and_then(|w| seen.get(w)).copied() == Some(true))
    }
}

/// A named work, as an access reads it.
#[derive(Default)]
struct Indexed {
    access: WorkAccess,
    libraries: Vec<Uuid>,
}

/// The index of slips: every word of every name, and every name's letters,
/// each with the works that have it. Kept in memory, never written to the
/// database.
struct Words {
    /// The catalog's change counter it was built at.
    seq: i64,
    /// Every word, in order, for whether one starts with what's typed.
    sorted: Vec<Box<str>>,
    /// The works whose names have each word of `sorted`, by their place
    /// in `works`.
    holders: Vec<Box<[u32]>>,
    /// Every word of 4 letters or more that isn't a number, by its first
    /// letter, as its place in `sorted`.
    by_first: HashMap<char, Vec<u32>>,
    /// Each name's letters, without spaces, with its work's place.
    names: Vec<(u32, Box<[char]>)>,
    /// The works, by place.
    works: Vec<(Uuid, Indexed)>,
    /// The files with several episodes, and what an access reads of each
    /// of those: a file with one it doesn't see is hidden whole.
    files: Files,
    together: HashMap<Uuid, WorkAccess>,
}

impl Words {
    fn build(seq: i64, names: &[(Uuid, String)], mut indexed: HashMap<Uuid, Indexed>, files: Files) -> Self {
        let together =
            files.episodes().filter_map(|id| indexed.get(&id).map(|work| (id, work.access.clone()))).collect();
        let mut works: Vec<(Uuid, Indexed)> = Vec::new();
        let mut places: HashMap<Uuid, u32> = HashMap::new();
        let mut all: HashMap<Box<str>, Vec<u32>> = HashMap::new();
        let mut letters = Vec::with_capacity(names.len());
        for (work, name) in names {
            // Chinese and Japanese have no slips: their words are left out.
            let words: Vec<String> = fold(name).into_iter().filter(|w| !has_cjk(w)).collect();
            if words.is_empty() {
                continue;
            }
            let place = *places.entry(*work).or_insert_with(|| {
                works.push((*work, indexed.remove(work).unwrap_or_default()));
                u32::try_from(works.len() - 1).unwrap_or(u32::MAX)
            });
            letters.push((place, words.concat().chars().collect::<Box<[char]>>()));
            for word in words {
                let holders = all.entry(word.into_boxed_str()).or_default();
                if holders.last() != Some(&place) {
                    holders.push(place);
                }
            }
        }
        let mut sorted: Vec<(Box<str>, Vec<u32>)> = all.into_iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let mut by_first: HashMap<char, Vec<u32>> = HashMap::new();
        for (at, (word, _)) in sorted.iter().enumerate() {
            if word.chars().count() >= 4
                && !word.chars().all(|c| c.is_ascii_digit())
                && let Some(first) = word.chars().next()
            {
                by_first.entry(first).or_default().push(u32::try_from(at).unwrap_or(u32::MAX));
            }
        }
        let (sorted, holders) = sorted.into_iter().map(|(word, works)| (word, works.into_boxed_slice())).unzip();
        Self { seq, sorted, holders, by_first, names: letters, works, files, together }
    }

    /// The works `access` sees: in a library it sees, and let through by
    /// its rules, as the catalog's queries check them.
    fn seen_by(&self, access: &Access) -> Seen {
        let allowed: HashSet<Uuid> =
            self.together.iter().filter(|(_, work)| access.allows(work)).map(|(id, _)| *id).collect();
        let seen = self
            .works
            .iter()
            .map(|(id, work)| {
                work.libraries.iter().any(|l| access.sees_library(*l))
                    && access.allows(&work.access)
                    && self.files.sees(access, &allowed, *id)
            })
            .collect();
        Seen { works: Some(seen), seq: self.seq }
    }

    /// Whether a work `seen` has the word at `at` of `sorted`.
    fn seen_at(&self, at: usize, seen: &Seen) -> bool {
        self.holders.get(at).is_some_and(|works| works.iter().any(|w| seen.has(*w)))
    }

    /// Whether a word of a work `seen` starts with `typed`.
    fn has_prefix(&self, typed: &str, seen: &Seen) -> bool {
        let from = self.sorted.partition_point(|w| &**w < typed);
        (from..self.sorted.len()).take_while(|at| self.sorted[*at].starts_with(typed)).any(|at| self.seen_at(at, seen))
    }

    fn has(&self, word: &str, seen: &Seen) -> bool {
        self.sorted.binary_search_by(|w| (**w).cmp(word)).is_ok_and(|at| self.seen_at(at, seen))
    }

    /// An FTS5 query for `query` with its slips: each word nothing `seen`
    /// has standing for the closest words that exist, words written
    /// together read apart and words written apart read together. None if
    /// a word stands for nothing.
    fn slips(&self, query: &[String], seen: &Seen) -> Option<String> {
        let mut groups: Vec<String> = Vec::new();
        let mut n = 0;
        while let Some(word) = query.get(n) {
            let last = n + 1 == query.len();
            // Written apart: this word and the next, together.
            if let Some(next) = query.get(n + 1) {
                let together = format!("{word}{next}");
                let found =
                    if n + 2 == query.len() { self.has_prefix(&together, seen) } else { self.has(&together, seen) };
                if found {
                    let star = if n + 2 == query.len() { "*" } else { "" };
                    let apart =
                        [self.alternatives(word, false, seen), self.alternatives(next, n + 2 == query.len(), seen)];
                    let apart = match apart {
                        [Some(a), Some(b)] => format!(" OR ({a} AND {b})"),
                        _ => String::new(),
                    };
                    groups.push(format!("(\"{together}\"{star}{apart})"));
                    n += 2;
                    continue;
                }
            }
            groups.push(format!("({})", self.alternatives(word, last, seen)?));
            n += 1;
        }
        Some(groups.join(" AND "))
    }

    /// What one word of a query may be found as, as an FTS5 query: itself
    /// if a word starts with it; else the closest words, and the words it
    /// may be written together from.
    fn alternatives(&self, word: &str, last: bool, seen: &Seen) -> Option<String> {
        if self.has_prefix(word, seen) {
            return Some(format!("\"{word}\"*"));
        }
        let mut found: Vec<String> =
            self.splits(word, seen).into_iter().map(|parts| format!("\"{}\"", parts.join(" "))).collect();
        found.extend(self.closest(word, last, seen));
        (!found.is_empty()).then(|| found.join(" OR "))
    }

    /// The closest words to `word` that exist, as FTS5 terms: one slip from
    /// 4 letters, two from 8, never the first letter; numbers and shorter
    /// words only as typed. The last word of a query may be the start of
    /// a word.
    fn closest(&self, word: &str, last: bool, seen: &Seen) -> Vec<String> {
        let len = word.chars().count();
        if len < 4 || word.chars().all(|c| c.is_ascii_digit()) {
            return Vec::new();
        }
        let Some(candidates) = word.chars().next().and_then(|first| self.by_first.get(&first)) else {
            return Vec::new();
        };
        let most = slips_for(len);
        let mut near: Vec<(u32, String)> = Vec::new();
        for at in candidates {
            let at = usize::try_from(*at).unwrap_or(usize::MAX);
            let Some(candidate) = self.sorted.get(at).filter(|_| self.seen_at(at, seen)) else {
                continue;
            };
            let their = candidate.chars().count();
            if their.abs_diff(len) <= usize::try_from(most).unwrap_or(0) {
                let d = distance(word, candidate);
                if d <= most {
                    near.push((d, format!("\"{candidate}\"")));
                    continue;
                }
            }
            if last && their > len {
                let start: String = candidate.chars().take(len).collect();
                let d = distance(word, &start);
                if d <= most {
                    near.push((d, format!("\"{start}\"*")));
                }
            }
        }
        near.sort();
        near.dedup_by(|a, b| a.1 == b.1);
        near.into_iter().take(SLIPS_AT_MOST).map(|(_, term)| term).collect()
    }

    /// Ways `word` reads as two or three words that exist, fewest first.
    fn splits(&self, word: &str, seen: &Seen) -> Vec<Vec<String>> {
        let chars: Vec<char> = word.chars().collect();
        let mut found = Vec::new();
        for i in 1..chars.len() {
            let first: String = chars[..i].iter().collect();
            if !self.has(&first, seen) {
                continue;
            }
            let rest: String = chars[i..].iter().collect();
            if self.has(&rest, seen) {
                found.push(vec![first.clone(), rest.clone()]);
            }
            for j in i + 1..chars.len() {
                let second: String = chars[i..j].iter().collect();
                let third: String = chars[j..].iter().collect();
                if self.has(&second, seen) && self.has(&third, seen) {
                    found.push(vec![first.clone(), second, third]);
                }
            }
        }
        found.sort_by_key(Vec::len);
        found.truncate(SPLITS_AT_MOST);
        found
    }

    /// Works `seen` with a name alike enough to `letters` (most of their
    /// letters in the same order), the most alike first.
    fn alike(&self, letters: &str, seen: &Seen) -> Vec<(Uuid, usize)> {
        let ours: Vec<char> = letters.chars().collect();
        if ours.len() < 4 {
            return Vec::new();
        }
        let mut found: Vec<(Reverse<usize>, Uuid)> = Vec::new();
        for (work, theirs) in &self.names {
            if !seen.has(*work) {
                continue;
            }
            let Some((id, _)) = usize::try_from(*work).ok().and_then(|w| self.works.get(w)) else {
                continue;
            };
            if let Some(share) = alike_share(&ours, theirs) {
                found.push((Reverse(share), *id));
            }
        }
        found.sort();
        let mut seen = HashSet::new();
        found.retain(|(_, work)| seen.insert(*work));
        found.into_iter().take(ALIKE_AT_MOST).map(|(Reverse(share), work)| (work, share)).collect()
    }
}

/// A text's words as compared: lower case, without apostrophes, and
/// without accents on Latin letters, split at what isn't a letter or a
/// digit; fullwidth Latin letters and digits as their usual forms, and
/// letters also written with plain ones so ("cœur" is "coeur"). Close to
/// how FTS5's tokenizer (`unicode61 remove_diacritics 2`) folds names, and
/// never further for what people type: other scripts' letters are kept as
/// they are (й isn't и, Hangul isn't split).
pub fn fold(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let add = |c: char, word: &mut String, words: &mut Vec<String>| {
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        } else if !word.is_empty() {
            words.push(std::mem::take(word));
        }
    };
    for c in text.chars() {
        let c = match c {
            // Fullwidth forms, as Japanese and Chinese input methods type
            // Latin letters and digits.
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(u32::from(c) - 0xfee0).unwrap_or(c),
            '\u{3000}' => ' ',
            // As the tokenizer folds them.
            'ς' => 'σ',
            'ſ' => 's',
            _ => c,
        };
        if matches!(c, '\'' | '\u{2019}' | '\u{02bc}') {
            continue;
        }
        if let Some(plain) = plain(c) {
            word.push_str(plain);
        } else if let Some(c) = unaccented(c) {
            add(c, &mut word, &mut words);
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// A Latin letter FTS5's tokenizer keeps as it is and people also write
/// with plain ones, as search spells it. `search_names.words`, which the
/// indexes read, spells them the same way: a letter here is one there too.
/// Titles are matched with a provider's so as well.
pub fn plain(c: char) -> Option<&'static str> {
    Some(match c {
        'œ' | 'Œ' => "oe",
        'æ' | 'Æ' => "ae",
        'ß' | 'ẞ' => "ss",
        'ł' | 'Ł' => "l",
        'ø' | 'Ø' => "o",
        'đ' | 'Đ' => "d",
        'ı' => "i",
        _ => return None,
    })
}

/// `c` without its accent if it's a Latin letter; none for an accent
/// written apart, after its letter. Other scripts' letters are kept.
pub(crate) fn unaccented(c: char) -> Option<char> {
    if ('\u{300}'..='\u{36f}').contains(&c) {
        return None;
    }
    let mut parts = std::iter::once(c).nfd();
    let base = parts.next().filter(|b| b.is_ascii_alphabetic() && parts.all(is_combining_mark));
    Some(base.unwrap_or(c))
}

/// Whether `query` is typed in fullwidth letters, or some of it is.
pub(crate) fn has_fullwidth(query: &str) -> bool {
    query.chars().any(|c| ('\u{ff01}'..='\u{ff5e}').contains(&c))
}

/// `word` with its ASCII letters and digits in fullwidth forms.
pub(crate) fn to_fullwidth(word: &str) -> String {
    word.chars()
        .map(|c| if c.is_ascii_graphic() { char::from_u32(u32::from(c) + 0xfee0).unwrap_or(c) } else { c })
        .collect()
}

/// Hiragana and katakana, CJK ideographs (with extension A and the
/// compatibility ones), and halfwidth katakana.
fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3005}'..='\u{3007}' | '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}' | '\u{ff66}'..='\u{ff9f}')
}

fn has_cjk(word: &str) -> bool {
    word.chars().any(is_cjk)
}

/// The year a word is, if it's one.
fn year(word: &str) -> Option<i64> {
    if word.len() != 4 || !word.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    word.parse().ok().filter(|y| YEARS.contains(y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        fold(text)
    }

    #[test]
    fn words_fold_case_accents_apostrophes_and_punctuation() {
        assert_eq!(fold("Amélie"), ["amelie"]);
        assert_eq!(fold("Captain's Log"), ["captains", "log"]);
        assert_eq!(fold("Spider-Man: No Way Home"), ["spider", "man", "no", "way", "home"]);
        assert_eq!(fold("  "), Vec::<String>::new());
        // Other scripts keep their marks, as FTS5 does: ぎ isn't き, й isn't
        // и, Hangul isn't split, fullwidth letters stay so.
        assert_eq!(fold("ぎ"), ["ぎ"]);
        assert_eq!(fold("Мой друг"), ["мой", "друг"]);
        assert_eq!(fold("기생충"), ["기생충"]);
        assert_eq!(fold("Ἀλέξανδρος"), ["ἀλέξανδροσ"]);
        // Fullwidth, as input methods type it.
        assert_eq!(fold("ＨＥＡＴ　１９９５"), ["heat", "1995"]);
        assert_eq!(fold("ＤＯＮ＇Ｔ ＬＯＯＫ ＵＰ"), fold("Don't Look Up"));
        assert_eq!(to_fullwidth("naruto2"), "ｎａｒｕｔｏ２");
        assert_eq!(fold("Łódź"), ["lodz"]);
        assert_eq!(fold("ŒÆẞŁØĐ œæßłøđı"), ["oeaesslod", "oeaesslodi"]);
        assert_eq!(fold("Ame\u{301}lie"), ["amelie"]);
        assert_eq!(fold("千と千尋の神隠し"), ["千と千尋の神隠し"]);
    }

    #[test]
    fn names_rank_whole_then_start_then_a_word_onwards_then_the_rest() {
        let q = words("office");
        assert_eq!(tier(&q, &words("office"), false), 0);
        assert_eq!(tier(&q, &words("Office Space"), false), 1);
        assert_eq!(tier(&q, &words("The Office"), false), 2);
        assert_eq!(tier(&words("space office"), &words("Office Space"), false), 3);
        assert_eq!(tier(&words("star wa"), &words("Star Wars"), false), 1);
    }

    #[test]
    fn slips_are_counted_as_letters_added_dropped_changed_or_swapped() {
        assert_eq!(distance("matirx", "matrix"), 1);
        assert_eq!(distance("kaenu", "keanu"), 1);
        assert_eq!(distance("heat", "heat"), 0);
        assert_eq!(distance("hat", "heat"), 1);
        assert_eq!(distance("abc", ""), 3);
        assert_eq!(slips_for(4), 1);
        assert_eq!(slips_for(8), 2);
    }

    /// A library every work is in.
    const LIBRARY: Uuid = Uuid::from_u128(100);

    fn index(names: &[&str]) -> Words {
        index_of(&names.iter().map(|name| (*name, None)).collect::<Vec<_>>())
    }

    /// An index of works named so, each in [`LIBRARY`], with its age.
    fn index_of(works: &[(&str, Option<u8>)]) -> Words {
        let names: Vec<(Uuid, String)> = works
            .iter()
            .enumerate()
            .map(|(n, (name, _))| (Uuid::from_u128(n as u128 + 1), (*name).to_owned()))
            .collect();
        let indexed = works
            .iter()
            .enumerate()
            .map(|(n, (_, age))| {
                let access =
                    WorkAccess { kind: "movie".into(), min_age: *age, labels: Vec::new(), own_labels: Vec::new() };
                (Uuid::from_u128(n as u128 + 1), Indexed { access, libraries: vec![LIBRARY] })
            })
            .collect();
        Words::build(1, &names, indexed, Files::default())
    }

    #[test]
    fn a_word_nothing_has_stands_for_the_closest_that_exist() {
        let index = index(&["The Matrix", "John Wick", "Heat", "Mother"]);
        assert_eq!(index.slips(&words("matirx"), &Seen::all()).as_deref(), Some("(\"matrix\")"));
        // Never the first letter.
        assert_eq!(index.slips(&words("natrix"), &Seen::all()), None);
        // Words under 4 letters and numbers only as typed.
        assert_eq!(index.slips(&words("hwat"), &Seen::all()).as_deref(), Some("(\"heat\")"));
        assert_eq!(index.slips(&words("het"), &Seen::all()), None);
        // Words that exist stay as typed, a start of one included.
        assert_eq!(index.slips(&words("matirx jo"), &Seen::all()).as_deref(), Some("(\"matrix\") AND (\"jo\"*)"));
        // The last word may be the start of one, typed with a slip.
        assert_eq!(index.slips(&words("jhon wi"), &Seen::all()).as_deref(), Some("(\"john\") AND (\"wi\"*)"));
    }

    #[test]
    fn words_written_together_or_apart_are_read_the_other_way() {
        let index = index(&["Spider-Man", "Rent a Boat", "Spiderwick", "Batman Begins"]);
        assert_eq!(index.slips(&words("spiderman"), &Seen::all()).as_deref(), Some("(\"spider man\")"));
        assert_eq!(index.slips(&words("rentaboat"), &Seen::all()).as_deref(), Some("(\"rent a boat\")"));
        assert_eq!(
            index.slips(&words("bat man begins"), &Seen::all()).as_deref(),
            Some("(\"batman\" OR (\"bat\"* AND \"man\"*)) AND (\"begins\"*)")
        );
    }

    #[test]
    fn names_alike_enough_are_found_when_nothing_else_is() {
        let index = index(&["Spider-Man", "Heat", "Alien"]);
        let found = index.alike("sppjderman", &Seen::all());
        assert_eq!(found.first().map(|(work, _)| *work), Some(Uuid::from_u128(1)));
        assert!(index.alike("zzzzzzzz", &Seen::all()).is_empty());
        assert!(index.alike("spi", &Seen::all()).is_empty(), "too short to tell");
    }

    #[test]
    fn a_profiles_slips_come_from_what_it_sees() {
        // "Matrix" is rated 18: past the profile's 12.
        let index = index_of(&[("The Matrix", Some(18)), ("Matron", Some(12)), ("Heat", Some(18))]);
        let rule = crate::Rule { age: Some(12), ..crate::Rule::default() };
        let twelve = index.seen_by(&Access::new(None, vec![rule]));
        assert_eq!(index.slips(&words("matirx"), &Seen::all()).as_deref(), Some("(\"matrix\")"));
        assert_eq!(index.slips(&words("matirx"), &twelve), None, "only a hidden work has it");
        // A word only a hidden work starts with isn't one it has.
        assert!(index.has_prefix("matr", &Seen::all()));
        assert!(index.has_prefix("matr", &twelve), "Matron");
        assert!(!index.has_prefix("matri", &twelve));
        assert_eq!(index.slips(&words("hwat"), &twelve), None);
        assert!(index.alike("thematrix", &twelve).is_empty());
        assert!(!index.alike("thematrix", &Seen::all()).is_empty());
        // Nor what's in a library it doesn't see.
        let elsewhere = index.seen_by(&Access::new(Some(vec![Uuid::from_u128(7)]), Vec::new()));
        assert_eq!(index.slips(&words("matirx"), &elsewhere), None);
        assert!(!index.has_prefix("heat", &elsewhere));
    }

    #[test]
    fn a_year_is_four_digits_in_range() {
        assert_eq!(year("1979"), Some(1979));
        assert_eq!(year("2049"), Some(2049));
        assert_eq!(year("0042"), None);
        assert_eq!(year("19790"), None);
    }
}
