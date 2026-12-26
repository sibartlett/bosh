//! The order every per-file background job goes in (scanning.md#the-order):
//! the files most likely to be played next first. Seek previews take it
//! now; markers, chapter pictures, subtitle extraction and artwork fetched
//! for files take it as they're built, each with its own condition for
//! what's still to do ([`RankFilter`]).
//!
//! The tiers, best first:
//!
//! 1. Next up and Continue Watching, across every profile, none weighted
//!    over another: each show's place (its episode part way, else its
//!    next) as the profile's limits let it see the show, and anything
//!    else part way through.
//! 2. My List, any profile's: the whole title.
//! 3. Titles played in the last 30 days (History, or a place kept; a
//!    watched mark by hand isn't a play): the rest of the show, or the film.
//! 4. Files that appeared in the last 30 days, by the file's own date (its
//!    modified time, or when the scan found it if that's earlier), the
//!    title with the newest first.
//! 5. Everything else.
//!
//! Within a tier, titles go by their sort title, then id; a title's files
//! in order from its start (seasons, albums and the like in order, then
//! their episodes or tracks; specials after, extras last; a copy's parts
//! in order), then by file id.
//!
//! The order is kept in `file_ranks`, a key per file that sorts as the
//! order goes, so a job pages it by keyset ([`RankCursor`]). Triggers mark
//! a title whose rank may have changed (`ranks_changed`): its files
//! played, a place kept, My List or a watched mark changed, files added or
//! gone, its episodes renumbered. The [`RANKS`] job ranks the marked
//! titles again every quarter hour, and everything once a day, as the 30
//! days move on; one at a time, so two never write over each other.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use jobs::{BoxFuture, Claim, Class, Done, Handler, JobCx, JobError, Schedule};
use uuid::Uuid;

use crate::ids_json;
use crate::next_up::show_place;
use crate::{Access, Catalog, CatalogError};

/// The job that ranks files again: its subject is [`RANK_CHANGED`] or
/// [`RANK_ALL`].
pub const RANKS: &str = "background.rank";
/// Ranks the titles marked as changed.
pub const RANK_CHANGED: &str = "changed";
/// Ranks every file.
pub const RANK_ALL: &str = "all";
/// How often the marked titles are ranked again.
pub const RANK_CHANGED_EVERY: Duration = Duration::from_secs(15 * 60);
/// How often every file is: the 30 days of tiers 3 and 4 move on a day at
/// a time.
pub const RANK_ALL_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// How far back a play puts its title in tier 3, and a file's date in
/// tier 4.
const RECENT_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// Titles ranked in one go: one write at a time holds the database.
const BATCH: usize = 100;
/// What a checkpoint holding a [`RankCursor`] starts with, so one written
/// before (a file id) isn't taken for one.
const CHECKPOINT: &[u8] = b"rank1:";

/// Next up and Continue Watching.
pub const TIER_NEXT_UP: u8 = 1;
/// My List.
pub const TIER_MY_LIST: u8 = 2;
/// Played in the last 30 days.
pub const TIER_PLAYED: u8 = 3;
/// Appeared in the last 30 days.
pub const TIER_ADDED: u8 = 4;
/// Everything else.
pub const TIER_REST: u8 = 5;

/// Where a job is in the order: past the file whose key this is. It
/// sorts as the order goes; the empty cursor is before every file.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RankCursor(String);

impl RankCursor {
    /// As a job's checkpoint keeps it.
    pub fn to_checkpoint(&self) -> Vec<u8> {
        let mut bytes = CHECKPOINT.to_vec();
        bytes.extend_from_slice(self.0.as_bytes());
        bytes
    }

    /// From a job's checkpoint: `None` when it holds none.
    pub fn from_checkpoint(bytes: &[u8]) -> Option<Self> {
        let key = std::str::from_utf8(bytes.strip_prefix(CHECKPOINT)?).ok()?;
        (!key.is_empty()).then(|| Self(key.to_owned()))
    }

    /// Past the file whose key in `file_ranks` is `key`.
    pub(crate) fn past(key: String) -> Self {
        Self(key)
    }

    /// The key it's past, as `file_ranks` keeps it: empty before every
    /// file.
    pub(crate) fn key(&self) -> &str {
        &self.0
    }

    /// The tier of the file it's past.
    pub fn tier(&self) -> u8 {
        self.0.bytes().next().map_or(TIER_REST, |b| b.saturating_sub(b'0'))
    }
}

/// What a ranking did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ranking {
    /// Titles ranked again.
    pub titles: u64,
    /// Files whose rank changed.
    pub files: u64,
    /// It stopped before its end, as asked: what's left is ranked next time.
    pub stopped: bool,
    /// Stopped ranking every file, the title it goes on from.
    pub go_on_from: Option<Uuid>,
}

/// Which of a location's files a job wants: those it still has to do.
/// A new kind of per-file work adds its own, with its condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RankFilter {
    /// Every file there now (not missing).
    Present,
    /// Those that need seek previews from a transcoder of `version`, as
    /// [`Catalog::file_to_preview`] says: none made or an older one's,
    /// not failed, not only in copies in several files, in a library with
    /// them on, the location reachable.
    Previews { version: u32 },
}

/// A file in the order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ranked {
    pub file: Uuid,
    /// 1 to 5 ([`TIER_NEXT_UP`]…[`TIER_REST`]).
    pub tier: u8,
    /// Where the next page starts, past it.
    pub cursor: RankCursor,
}

/// A file of a title, as ranking reads it.
#[derive(Debug, Clone)]
struct TitleFile {
    file: Uuid,
    location: Uuid,
    /// When it appeared (milliseconds since 1970).
    appeared: i64,
    work: Uuid,
    /// Its title; `None` for a file in no copy, its own title.
    root: Option<Uuid>,
    /// As it sorts ([`work_title`], [`loose_title`]).
    title: String,
    place: Place,
}

impl TitleFile {
    /// A file in no copy: its own title, by its path.
    fn loose(file: Uuid, location: Uuid, path: &str, appeared: i64) -> Self {
        Self { file, location, appeared, work: file, root: None, title: loose_title(path), place: Place::TITLE }
    }

    /// What it sorts with: its title's id, or its own.
    fn title_id(&self) -> Uuid {
        self.root.unwrap_or(self.file)
    }
}

/// A work's sort title as a key holds it: lower case as sort titles are made
/// ([`crate::alike`]), without control characters (the key's separator is
/// one).
fn work_title(sort_title: &str) -> String {
    crate::alike(sort_title).chars().filter(|c| !c.is_control()).collect()
}

/// A loose file's path as a key holds it: lower case as SQLite's `lower`
/// makes it (ASCII only), without the key's separator, so it's the key the
/// migration's trigger gives.
fn loose_title(path: &str) -> String {
    path.to_ascii_lowercase().replace('\u{1}', "")
}

/// A file's place in its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    /// 0 the title itself, 1 its own episodes, tracks and other children,
    /// 2 specials, 3 extras.
    class: u8,
    /// Its parent's number (a season's, an album's), unless its parent is
    /// the title.
    season: i64,
    /// Its parent, so two parents without numbers don't interleave.
    parent: Uuid,
    /// A track's disc.
    disc: i64,
    number: i64,
    /// Its part in a copy of several files.
    part: i64,
}

/// What a work says of its place in its title.
#[derive(Debug, Clone, Copy, Default)]
struct WorkPlace<'a> {
    kind: &'a str,
    is_root: bool,
    parent: Option<Uuid>,
    season: Option<i64>,
    disc: Option<i64>,
    number: Option<i64>,
    part: i64,
}

impl Place {
    const TITLE: Self = Self { class: 0, season: 0, parent: Uuid::nil(), disc: 0, number: 0, part: 0 };

    fn of(w: WorkPlace<'_>) -> Self {
        // A missing number goes after those numbered.
        let number = w.number.unwrap_or(LAST);
        let disc = w.disc.unwrap_or(0);
        let part = w.part;
        match w.kind {
            "extra" => Self { class: 3, number, part, ..Self::TITLE },
            "episode" if w.season == Some(0) => {
                Self { class: 2, parent: w.parent.unwrap_or_default(), number, part, ..Self::TITLE }
            }
            _ if w.is_root => Self { part, ..Self::TITLE },
            _ => Self {
                class: 1,
                season: w.season.unwrap_or(LAST),
                parent: w.parent.unwrap_or_default(),
                disc,
                number,
                part,
            },
        }
    }
}

/// The largest number a key's season and number hold: ten digits.
const LAST: i64 = 9_999_999_999;
/// The largest disc and part: three digits.
const LAST_PART: i64 = 999;

/// The key that sorts as the order goes: the tier; for tier 4 the
/// title's newest file's date, the newest first, else zeros; the title as
/// it sorts, ended by `\u{1}` so a shorter title sorts before a longer one
/// it starts; the title's id; the file's place in it; the file's id. The
/// migration's key for a file not yet ranked has the same layout.
fn key(tier: u8, newest: Option<i64>, title: &str, root: Uuid, place: Place, file: Uuid) -> String {
    let when = newest.map_or(0, |at| i64::MAX - at.max(0));
    format!(
        "{tier}{when:016x}{title}\u{1}{root}{class}{season:010}{parent}{disc:03}{number:010}{part:03}{file}",
        root = root.simple(),
        class = place.class,
        season = place.season.clamp(0, LAST),
        parent = place.parent.simple(),
        disc = place.disc.clamp(0, LAST_PART),
        number = place.number.clamp(0, LAST),
        part = place.part.clamp(0, LAST_PART),
        file = file.simple(),
    )
}

/// A file's rank, as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Rank {
    location: Uuid,
    root: Option<Uuid>,
    tier: u8,
    key: String,
}

/// What ranks a batch of titles: which are in My List, played lately,
/// and the works Next up and Continue Watching offer.
#[derive(Debug, Default)]
struct Standing {
    listed: HashSet<Uuid>,
    played: HashSet<Uuid>,
    next_up: HashSet<Uuid>,
}

/// Each file's tier and key, from its title's files: the best when a file
/// is in more than one.
fn rank(files: &[TitleFile], standing: &Standing, recent_since: i64) -> HashMap<Uuid, Rank> {
    // Tier 4's time: each title's newest file among those that appeared
    // lately.
    let mut newest: HashMap<Uuid, i64> = HashMap::new();
    for f in files.iter().filter(|f| f.appeared >= recent_since) {
        let at = newest.entry(f.title_id()).or_insert(f.appeared);
        *at = (*at).max(f.appeared);
    }
    let mut ranked: HashMap<Uuid, Rank> = HashMap::new();
    for f in files {
        let title = f.title_id();
        let tier = if standing.next_up.contains(&f.work) {
            TIER_NEXT_UP
        } else if standing.listed.contains(&title) {
            TIER_MY_LIST
        } else if standing.played.contains(&title) {
            TIER_PLAYED
        } else if f.appeared >= recent_since {
            TIER_ADDED
        } else {
            TIER_REST
        };
        let when = (tier == TIER_ADDED).then(|| newest.get(&title).copied()).flatten();
        let key = key(tier, when, &f.title, title, f.place, f.file);
        if ranked.get(&f.file).is_none_or(|before| key < before.key) {
            ranked.insert(f.file, Rank { location: f.location, root: f.root, tier, key });
        }
    }
    ranked
}

impl Catalog {
    /// Up to `limit` of `location`'s files that `filter` takes, in the
    /// order (scanning.md#the-order), past `after`. A file whose rank
    /// changes while a job goes through may be passed over this time; it's
    /// found the next.
    pub async fn files_by_rank(
        &self,
        location: Uuid,
        filter: RankFilter,
        after: Option<&RankCursor>,
        limit: u32,
    ) -> Result<Vec<Ranked>, CatalogError> {
        let after = after.map_or("", |c| c.0.as_str());
        let limit = i64::from(limit);
        let rows: Vec<(Uuid, i64, String)> = match filter {
            RankFilter::Present => sqlx::query!(
                r#"SELECT r.file_id AS "file!: Uuid", r.tier, r.key FROM file_ranks r JOIN files f ON f.id = r.file_id
                   WHERE r.location_id = ?1 AND r.key > ?2 AND f.missing_since IS NULL
                   ORDER BY r.key LIMIT ?3"#,
                location,
                after,
                limit
            )
            .fetch_all(self.db.read())
            .await?
            .into_iter()
            .map(|r| (r.file, r.tier, r.key))
            .collect(),
            RankFilter::Previews { version } => {
                let version = i64::from(version);
                sqlx::query!(
                    r#"SELECT r.file_id AS "file!: Uuid", r.tier, r.key
                       FROM file_ranks r JOIN files f ON f.id = r.file_id JOIN locations l ON l.id = f.location_id
                           JOIN libraries lib ON lib.id = l.library_id
                       WHERE r.location_id = ?1 AND r.key > ?2 AND l.reachable = 1
                           AND lib.kind IN ('movies', 'shows', 'videos')
                           AND coalesce(json_extract(lib.settings, '$.background.previews'), 1) != 0
                           AND f.fingerprint IS NOT NULL AND f.missing_since IS NULL AND f.video_codec IS NOT NULL
                           AND f.duration > 0 AND f.strm_address IS NULL
                           AND NOT EXISTS (SELECT 1 FROM previews p
                               WHERE p.fingerprint = f.fingerprint AND p.size = f.size
                                   AND (p.error_code IS NOT NULL OR p.version >= ?3))
                           AND coalesce((SELECT MIN((SELECT COUNT(*) FROM copy_parts o WHERE o.copy_id = cp.copy_id))
                               FROM copy_parts cp WHERE cp.file_id = f.id), 1) = 1
                       ORDER BY r.key LIMIT ?4"#,
                    location,
                    after,
                    version,
                    limit
                )
                .fetch_all(self.db.read())
                .await?
                .into_iter()
                .map(|r| (r.file, r.tier, r.key))
                .collect()
            }
        };
        Ok(rows
            .into_iter()
            .map(|(file, tier, key)| Ranked {
                file,
                tier: u8::try_from(tier).unwrap_or(TIER_REST),
                cursor: RankCursor(key),
            })
            .collect())
    }

    /// Ranks again the titles marked as changed, those marked by now,
    /// till `stop` says to.
    pub async fn rank_changed(
        &self,
        access: &dyn ProfileAccess,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Result<Ranking, CatalogError> {
        let mut done = Ranking::default();
        let marked =
            sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!: i64" FROM ranks_changed"#).fetch_one(self.db.read()).await?;
        let batch = i64::try_from(BATCH).unwrap_or(i64::MAX);
        for _ in 0..usize::try_from(marked).unwrap_or(0).div_ceil(BATCH) {
            if stop() {
                done.stopped = true;
                break;
            }
            let roots = sqlx::query_scalar!(r#"SELECT root_id AS "root!: Uuid" FROM ranks_changed LIMIT ?1"#, batch)
                .fetch_all(self.db.read())
                .await?;
            if roots.is_empty() {
                break;
            }
            done.files += self.rank_titles(access, &roots).await?;
            done.titles += roots.len() as u64;
        }
        Ok(done)
    }

    /// Ranks every file again (the daily job, scanning.md#the-order), the
    /// titles from `from` on, till `stop` says to.
    pub async fn rank_all(
        &self,
        access: &dyn ProfileAccess,
        from: Option<Uuid>,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Result<Ranking, CatalogError> {
        let mut done = Ranking::default();
        let from = from.unwrap_or_default();
        let roots = sqlx::query_scalar!(
            r#"SELECT DISTINCT w.root_id AS "root!: Uuid" FROM copy_parts p JOIN copies c ON c.id = p.copy_id
                   JOIN works w ON w.id = c.work_id WHERE w.root_id >= ?1 ORDER BY w.root_id"#,
            from
        )
        .fetch_all(self.db.read())
        .await?;
        for batch in roots.chunks(BATCH) {
            if stop() {
                done.stopped = true;
                done.go_on_from = batch.first().copied();
                return Ok(done);
            }
            done.files += self.rank_titles(access, batch).await?;
            done.titles += batch.len() as u64;
        }
        // Files in no copy: by their path, last unless they're new.
        let since = self.context.now_ms().saturating_sub(RECENT_MS);
        let loose: Vec<TitleFile> = sqlx::query!(
            r#"SELECT f.id AS "file!: Uuid", f.location_id AS "location!: Uuid", f.path,
                      MIN(COALESCE(f.modified, f.added), f.added) AS "appeared!: i64"
               FROM files f WHERE NOT EXISTS (SELECT 1 FROM copy_parts p WHERE p.file_id = f.id)"#
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| TitleFile::loose(r.file, r.location, &r.path, r.appeared))
        .collect();
        for batch in loose.chunks(BATCH * 10) {
            done.files += self.write_ranks(&rank(batch, &Standing::default(), since)).await?;
        }
        Ok(done)
    }

    /// Ranks `roots`' files again, and clears their marks: how many files'
    /// ranks changed.
    async fn rank_titles(&self, access: &dyn ProfileAccess, roots: &[Uuid]) -> Result<u64, CatalogError> {
        // Cleared first: one marked again while they're ranked is ranked
        // again next time.
        let wanted = ids_json(roots);
        let mut tx = self.db.write().await?;
        sqlx::query!("DELETE FROM ranks_changed WHERE root_id IN (SELECT unhex(value) FROM json_each(?1))", wanted)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        let written = match self.title_ranks(access, &wanted).await {
            Ok(ranked) => self.write_ranks(&ranked).await,
            Err(err) => Err(err),
        };
        if written.is_err() {
            self.mark_again(&wanted).await;
        }
        written
    }

    /// Marks `wanted`'s titles again, after ranking them failed.
    async fn mark_again(&self, wanted: &str) {
        let marked = async {
            let mut tx = self.db.write().await?;
            sqlx::query!(
                "INSERT OR IGNORE INTO ranks_changed (root_id)
                 SELECT unhex(value) FROM json_each(?1)",
                wanted
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok::<_, CatalogError>(())
        };
        if let Err(err) = marked.await {
            tracing::warn!("titles to rank again can't be marked: {err}");
        }
    }

    /// The ranks of the files of the titles in `wanted` (their ids, as
    /// JSON).
    async fn title_ranks(&self, access: &dyn ProfileAccess, wanted: &str) -> Result<HashMap<Uuid, Rank>, CatalogError> {
        let since = self.context.now_ms().saturating_sub(RECENT_MS);
        // With the other titles their files are in (a file in copies of
        // two works), so each file gets the best of its titles' ranks.
        let titles = sqlx::query_scalar!(
            r#"SELECT DISTINCT o.root_id AS "root!: Uuid"
               FROM works w JOIN copies c ON c.work_id = w.id JOIN copy_parts cp ON cp.copy_id = c.id
                   JOIN copy_parts op ON op.file_id = cp.file_id JOIN copies oc ON oc.id = op.copy_id
                   JOIN works o ON o.id = oc.work_id
               WHERE w.root_id IN (SELECT unhex(value) FROM json_each(?1))"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?;
        let titles = ids_json(&titles);
        let mut files: Vec<TitleFile> = sqlx::query!(
            r#"SELECT f.id AS "file!: Uuid", f.location_id AS "location!: Uuid",
                      MIN(COALESCE(f.modified, f.added), f.added) AS "appeared!: i64",
                      w.id AS "work!: Uuid", w.kind, w."index" AS "number?: i64", w.disc AS "disc?: i64",
                      s.id AS "parent?: Uuid", s."index" AS "season?: i64",
                      cp.position AS "part!: i64", w.root_id AS "root!: Uuid", r.sort_title AS "title!"
               FROM works w JOIN works r ON r.id = w.root_id
                   JOIN copies c ON c.work_id = w.id JOIN copy_parts cp ON cp.copy_id = c.id
                   JOIN files f ON f.id = cp.file_id
                   LEFT JOIN works s ON s.id = w.parent_id AND w.parent_id != w.root_id
               WHERE w.root_id IN (SELECT unhex(value) FROM json_each(?1))"#,
            titles
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| TitleFile {
            file: r.file,
            location: r.location,
            appeared: r.appeared,
            work: r.work,
            root: Some(r.root),
            title: work_title(&r.title),
            place: Place::of(WorkPlace {
                kind: &r.kind,
                is_root: r.work == r.root,
                parent: r.parent,
                season: r.season,
                disc: r.disc,
                number: r.number,
                part: r.part,
            }),
        })
        .collect();
        // Files that were these titles' and are in no copy now, and loose
        // files marked themselves (renamed): their own titles. One in
        // another copy now is ranked with its new title.
        let loose = sqlx::query!(
            r#"SELECT f.id AS "file!: Uuid", f.location_id AS "location!: Uuid", f.path,
                      MIN(COALESCE(f.modified, f.added), f.added) AS "appeared!: i64"
               FROM file_ranks k JOIN files f ON f.id = k.file_id
               WHERE (k.root_id IN (SELECT unhex(value) FROM json_each(?1))
                      OR k.file_id IN (SELECT unhex(value) FROM json_each(?1)))
                 AND NOT EXISTS (SELECT 1 FROM copy_parts p WHERE p.file_id = f.id)"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?;
        files.extend(loose.into_iter().map(|r| TitleFile::loose(r.file, r.location, &r.path, r.appeared)));
        if files.is_empty() {
            return Ok(HashMap::new());
        }
        let standing = self.standing(access, &titles, since).await?;
        Ok(rank(&files, &standing, since))
    }

    /// What ranks the titles in `wanted`: My List, plays since `since`
    /// (History and places kept: a watched mark by hand isn't one), and
    /// what Next up and Continue Watching offer of them.
    async fn standing(&self, access: &dyn ProfileAccess, wanted: &str, since: i64) -> Result<Standing, CatalogError> {
        let listed = sqlx::query_scalar!(
            r#"SELECT DISTINCT work_id AS "id!: Uuid" FROM work_states
               WHERE listed IS NOT NULL AND work_id IN (SELECT unhex(value) FROM json_each(?1))"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?;
        let played = sqlx::query_scalar!(
            r#"SELECT DISTINCT w.root_id AS "id!: Uuid" FROM works w
               WHERE w.root_id IN (SELECT unhex(value) FROM json_each(?1))
                 AND (EXISTS (SELECT 1 FROM progress p WHERE p.work_id = w.id AND p.updated >= ?2)
                   OR EXISTS (SELECT 1 FROM history h WHERE h.work_id = w.id AND h.started >= ?2))"#,
            wanted,
            since
        )
        .fetch_all(self.db.read())
        .await?;
        // Part way through, but episodes: a show's place says which of its
        // episodes Continue Watching offers. As Continue Watching reads it,
        // one taken off it, or held by a watched mark since, isn't.
        let mut next_up: HashSet<Uuid> = sqlx::query_scalar!(
            r#"SELECT DISTINCT p.work_id AS "id!: Uuid" FROM works w JOIN progress p ON p.work_id = w.id
                   LEFT JOIN work_states s ON s.profile_id = p.profile_id AND s.work_id = p.work_id
               WHERE w.root_id IN (SELECT unhex(value) FROM json_each(?1)) AND w.kind <> 'episode'
                 AND COALESCE(s.hidden, 0) = 0
                 AND NOT (COALESCE(s.watched, 0) = 1 AND p.updated <= COALESCE(s.last_watched, p.updated))"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .collect();
        // Each profile's shows begun, but those it took off Continue
        // Watching.
        let shows = sqlx::query!(
            r#"SELECT s.profile_id AS "profile!: Uuid", w.root_id AS "show!: Uuid" FROM works w
                   JOIN work_states s ON s.work_id = w.id
               WHERE w.root_id IN (SELECT unhex(value) FROM json_each(?1)) AND w.kind = 'episode'
                 AND s.last_watched IS NOT NULL
                 AND COALESCE((SELECT h.hidden FROM work_states h
                               WHERE h.profile_id = s.profile_id AND h.work_id = w.root_id), 0) = 0
               UNION
               SELECT p.profile_id, w.root_id FROM works w JOIN progress p ON p.work_id = w.id
               WHERE w.root_id IN (SELECT unhex(value) FROM json_each(?1)) AND w.kind = 'episode'
                 AND COALESCE((SELECT h.hidden FROM work_states h
                               WHERE h.profile_id = p.profile_id AND h.work_id = w.root_id), 0) = 0"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?;
        // Each show's episodes read once for all its profiles, each seeing
        // them as its limits say, as its own Next up does.
        let mut profiles_of: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        for show in shows {
            profiles_of.entry(show.show).or_default().push(show.profile);
        }
        let mut accesses: HashMap<Uuid, Access> = HashMap::new();
        for profile in profiles_of.values().flatten() {
            if accesses.contains_key(profile) {
                continue;
            }
            let seen = access.access(*profile).await.unwrap_or_else(|err| {
                // Only the order work goes in hangs on it.
                tracing::warn!(%profile, "a profile's limits can't be read to rank its Next up: {err}");
                Access::everything()
            });
            accesses.insert(*profile, seen);
        }
        for (show, profiles) in profiles_of {
            let seen: Vec<(Uuid, &Access)> = profiles.iter().filter_map(|p| accesses.get(p).map(|a| (*p, a))).collect();
            for (_, episodes) in self.shows_episodes_for(show, &seen).await? {
                if let Some((place, _)) = show_place(&episodes) {
                    next_up.insert(episodes[place.at()].id);
                }
            }
        }
        Ok(Standing { listed: listed.into_iter().collect(), played: played.into_iter().collect(), next_up })
    }

    /// Keeps `ranked`, for the files still there: how many changed.
    async fn write_ranks(&self, ranked: &HashMap<Uuid, Rank>) -> Result<u64, CatalogError> {
        if ranked.is_empty() {
            return Ok(0);
        }
        let mut changed = 0;
        let mut tx = self.db.write().await?;
        for (file, rank) in ranked {
            let tier = i64::from(rank.tier);
            let done = sqlx::query!(
                "INSERT INTO file_ranks (file_id, location_id, root_id, tier, key)
                 SELECT ?1, ?2, ?3, ?4, ?5 WHERE EXISTS (SELECT 1 FROM files WHERE id = ?1)
                 ON CONFLICT (file_id) DO UPDATE SET location_id = excluded.location_id,
                     root_id = excluded.root_id, tier = excluded.tier, key = excluded.key
                 WHERE file_ranks.key IS NOT excluded.key OR file_ranks.tier IS NOT excluded.tier
                     OR file_ranks.location_id IS NOT excluded.location_id
                     OR file_ranks.root_id IS NOT excluded.root_id",
                file,
                rank.location,
                rank.root,
                tier,
                rank.key
            )
            .execute(&mut *tx)
            .await?;
            changed += done.rows_affected();
        }
        tx.commit().await?;
        Ok(changed)
    }
}

/// What each profile sees, for ranking its Next up: the `limits` part's
/// to work out, as the catalog only applies an [`Access`].
pub trait ProfileAccess: Send + Sync {
    fn access<'a>(&'a self, profile: Uuid) -> BoxFuture<'a, Result<Access, String>>;
}

/// Every profile sees everything: for a server without limits, and tests.
pub struct SeesEverything;

impl ProfileAccess for SeesEverything {
    fn access<'a>(&'a self, _profile: Uuid) -> BoxFuture<'a, Result<Access, String>> {
        Box::pin(std::future::ready(Ok(Access::everything())))
    }
}

/// Ranks files again ([`RANKS`]): the titles marked as changed, or every
/// file.
pub struct Ranks {
    catalog: Catalog,
    access: Arc<dyn ProfileAccess>,
}

impl Ranks {
    pub fn new(catalog: Catalog, access: Arc<dyn ProfileAccess>) -> Arc<Self> {
        Arc::new(Self { catalog, access })
    }

    /// Its schedules, in the Upkeep class: the titles marked as changed
    /// every quarter hour, every file once a day.
    pub fn schedules() -> [Schedule; 2] {
        [
            Schedule {
                name: format!("{RANKS}.{RANK_CHANGED}"),
                every: RANK_CHANGED_EVERY,
                kind: RANKS,
                subject: RANK_CHANGED.to_owned(),
                class: Class::Upkeep,
                check: true,
            },
            Schedule {
                name: format!("{RANKS}.{RANK_ALL}"),
                every: RANK_ALL_EVERY,
                kind: RANKS,
                subject: RANK_ALL.to_owned(),
                class: Class::Upkeep,
                check: false,
            },
        ]
    }
}

impl Handler for Ranks {
    fn kind(&self) -> &'static str {
        RANKS
    }

    /// One at a time, whichever its subject.
    fn claims(&self, _subject: &str) -> Vec<Claim> {
        vec![Claim::new(RANKS, 1)]
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let stop = || job.should_stop();
            let done = match job.subject.as_str() {
                RANK_CHANGED => self.catalog.rank_changed(self.access.as_ref(), &stop).await,
                RANK_ALL => {
                    let from = job.checkpoint.as_deref().and_then(|c| Uuid::from_slice(c).ok());
                    self.catalog.rank_all(self.access.as_ref(), from, &stop).await
                }
                _ => return Err(JobError::give_up("the subject isn't changed or all")),
            }
            .map_err(|err| JobError::retry(err.to_string()))?;
            job.done(done.files);
            if done.files > 0 {
                let files = jobs::counted(done.files, "file", "files");
                job.summary(format!("{files} of {} ranked", jobs::counted(done.titles, "title", "titles")));
                tracing::debug!(titles = done.titles, files = done.files, "files were ranked for background work");
            } else if job.checkpoint.as_deref().is_none_or(<[u8]>::is_empty) {
                // A pass that ranked nothing is a check, whichever its
                // schedule: History counts it, rather than listing it. One
                // that went on from where one stopped is listed, so the
                // pass is seen to end.
                job.nothing_to_do();
            }
            if done.stopped {
                // Every file's ranking goes on from the title it stopped at.
                job.checkpoint(done.go_on_from.as_ref().map_or(&[][..], |t| t.as_bytes())).await?;
                return Ok(Done::Stopped);
            }
            Ok(Done::Finished)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(n: u128, root: u128, title: &str, place: Place, appeared: i64) -> TitleFile {
        TitleFile {
            file: Uuid::from_u128(n),
            location: Uuid::nil(),
            appeared,
            work: Uuid::from_u128(n + 1000),
            root: Some(Uuid::from_u128(root)),
            title: work_title(title),
            place,
        }
    }

    fn place(kind: &str, parent: u128, season: Option<i64>, number: Option<i64>, part: i64) -> Place {
        Place::of(WorkPlace {
            kind,
            is_root: kind == "movie",
            parent: Some(Uuid::from_u128(parent)),
            season,
            number,
            part,
            ..WorkPlace::default()
        })
    }

    fn episode(season: i64, number: i64) -> Place {
        place("episode", 500 + season as u128, Some(season), Some(number), 0)
    }

    fn order(files: &[TitleFile], standing: &Standing, since: i64) -> Vec<u128> {
        let ranked = rank(files, standing, since);
        let mut keys: Vec<(String, u128)> = ranked.into_iter().map(|(f, r)| (r.key, f.as_u128())).collect();
        keys.sort();
        keys.into_iter().map(|(_, f)| f).collect()
    }

    #[test]
    fn a_shows_episodes_go_from_its_start_specials_and_extras_after() {
        let files = [
            file(1, 100, "Show", episode(2, 1), 0),
            file(2, 100, "Show", episode(0, 1), 0),
            file(3, 100, "Show", episode(1, 10), 0),
            file(4, 100, "Show", episode(1, 2), 0),
            file(5, 100, "Show", place("extra", 100, None, Some(1), 0), 0),
            file(6, 100, "Show", place("episode", 501, Some(1), None, 0), 0),
        ];
        assert_eq!(order(&files, &Standing::default(), 1), [4, 3, 6, 1, 2, 5]);
    }

    #[test]
    fn an_artists_albums_go_one_after_another_and_a_copys_parts_in_order() {
        // Albums without numbers: each whole, one after the other.
        let track = |album, number| place("track", album, None, Some(number), 0);
        let files = [
            file(1, 100, "Artist", track(602, 1), 0),
            file(2, 100, "Artist", track(601, 2), 0),
            file(3, 100, "Artist", track(601, 1), 0),
            file(6, 100, "Artist", track(602, 2), 0),
            file(4, 101, "Film", place("movie", 101, None, None, 1), 0),
            file(5, 101, "Film", place("movie", 101, None, None, 0), 0),
        ];
        assert_eq!(order(&files, &Standing::default(), 1), [3, 2, 1, 6, 5, 4]);
    }

    #[test]
    fn the_tiers_go_in_order_and_titles_by_name_within_one() {
        let since = 1_000;
        let mut standing = Standing::default();
        // Zodiac's file is part way through; Brazil is in My List; Alien
        // was played lately; Cars and Up arrived lately, Up the newest;
        // Amélie and Heat are older.
        standing.next_up.insert(Uuid::from_u128(1 + 1000));
        standing.listed.insert(Uuid::from_u128(102));
        standing.played.insert(Uuid::from_u128(103));
        let files = [
            file(7, 107, "Heat", Place::TITLE, 0),
            file(6, 106, "Amélie", Place::TITLE, 0),
            file(5, 105, "Up", Place::TITLE, 3_000),
            file(4, 104, "Cars", Place::TITLE, 2_000),
            file(3, 103, "Alien", Place::TITLE, 0),
            file(2, 102, "Brazil", Place::TITLE, 0),
            file(1, 101, "Zodiac", Place::TITLE, 0),
        ];
        assert_eq!(order(&files, &standing, since), [1, 2, 3, 5, 4, 6, 7]);
        let ranked = rank(&files, &standing, since);
        let tiers: Vec<u8> = (1..=7).map(|n| ranked[&Uuid::from_u128(n)].tier).collect();
        assert_eq!(tiers, [1, 2, 3, 4, 4, 5, 5]);
    }

    #[test]
    fn a_new_season_of_an_old_show_comes_in_order_and_alone() {
        let since = 1_000;
        let files = [
            file(1, 100, "Show", episode(1, 1), 0),
            file(2, 100, "Show", episode(2, 2), 5_000),
            file(3, 100, "Show", episode(2, 1), 4_000),
        ];
        let ranked = rank(&files, &Standing::default(), since);
        assert_eq!(order(&files, &Standing::default(), since), [3, 2, 1]);
        assert_eq!(ranked[&Uuid::from_u128(1)].tier, TIER_REST);
    }

    #[test]
    fn titles_that_start_alike_sort_shorter_first() {
        let files = [file(1, 101, "Sleepy Hollow", Place::TITLE, 0), file(2, 102, "Sleep", Place::TITLE, 0)];
        assert_eq!(order(&files, &Standing::default(), 1), [2, 1]);
    }

    #[test]
    fn a_cursor_survives_a_checkpoint_and_an_old_one_is_none() {
        let cursor = RankCursor(key(3, None, "heat", Uuid::from_u128(1), Place::TITLE, Uuid::from_u128(2)));
        assert_eq!(cursor.tier(), 3);
        assert_eq!(RankCursor::from_checkpoint(&cursor.to_checkpoint()), Some(cursor));
        assert_eq!(RankCursor::from_checkpoint(Uuid::from_u128(5).as_bytes()), None);
        assert_eq!(RankCursor::from_checkpoint(&[]), None);
    }

    #[test]
    fn a_file_not_yet_ranked_has_the_migrations_layout() {
        let id = Uuid::from_u128(0xabc);
        let k = key(5, None, &loose_title("Movies/Élan.mkv"), id, Place::TITLE, id);
        let hex = id.simple().to_string();
        let migration = format!("5{}movies/Élan.mkv\u{1}{hex}{}{hex}", "0".repeat(16), "0".repeat(59));
        assert_eq!(k, migration);
    }
}
