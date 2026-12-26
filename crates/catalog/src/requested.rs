//! Requests and the wants they make (automation.md#phase-7-requests-through-radarr-and-sonarr,
//! catalog.md#availability-and-wants): the catalog stores them, the
//! `automation` part decides them. A request is a profile's, for a movie or
//! a show (all of it, its coming episodes, or some seasons) into a library;
//! its wants are the movie's, or the show's episodes', each shared by
//! everyone who asked for that work into that library. While a request
//! asks for a work there, the work belongs to the library
//! (catalog.md#libraries): it has a row there, with no copies, so the
//! person who asked can open it.
//!
//! Wants Radarr's and Sonarr's monitored titles make (`reason: fulfiller`)
//! are kept here too, for works already here, never made for them: a
//! fulfiller's whole list would otherwise fill the catalog.

use std::collections::{BTreeSet, HashMap, HashSet};

use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::covers::DAY_MS;
use crate::{Catalog, CatalogError, Library, next_seq};

/// Where a library's requests go (catalog.md#libraries, its import target
/// for automation): a Radarr or Sonarr connection, and the root folder
/// there, as that service sees it; `None` for the connection's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportTarget {
    pub connection: Uuid,
    pub root_folder: Option<String>,
}

impl ImportTarget {
    /// As the library's settings keep it.
    fn to_json(&self) -> String {
        serde_json::json!({ "connection": self.connection.simple().to_string(), "root_folder": self.root_folder })
            .to_string()
    }

    fn from_json(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let connection = Uuid::parse_str(value.get("connection")?.as_str()?).ok()?;
        let root_folder = value.get("root_folder").and_then(serde_json::Value::as_str).map(str::to_owned);
        Some(Self { connection, root_folder })
    }
}

/// A movie or a show as a request needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requestable {
    pub id: Uuid,
    /// `movie`, `show`, `season` or another kind (which can't be asked for).
    pub kind: String,
    /// A season's show; the work itself otherwise.
    pub root: Uuid,
    /// A season's number.
    pub index: Option<i64>,
    pub title: String,
    pub year: Option<i64>,
    /// A show's: `continuing`, `ended`, `canceled`.
    pub status: Option<String>,
    /// The root's ids, as the providers give them.
    pub tmdb: Option<u64>,
    pub tvdb: Option<u64>,
    pub imdb: Option<String>,
}

impl Requestable {
    /// Whether a show may have more to come: it hasn't ended, as far as
    /// its provider says. The SQL here says it by the same statuses.
    pub fn running(&self) -> bool {
        !matches!(self.status.as_deref(), Some("ended" | "canceled"))
    }
}

/// An episode of a show, in the aired order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeOf {
    pub id: Uuid,
    pub season: u32,
    pub number: u32,
    /// `2026-12-17`; `None` while it has no date.
    pub date: Option<String>,
    /// It has a copy, in any library.
    pub here: bool,
    /// It isn't `here`, but a copy of it is still on record: its file is
    /// missing, for now at least.
    pub held: bool,
}

/// What of a show a request asks for; a movie's is always [`Asked::all`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// The whole show (every season but specials, and new ones), or the movie.
    pub all: bool,
    /// Its episodes still to air, and new seasons.
    pub coming: bool,
    /// These seasons; with the whole show, only its specials (0), which
    /// aren't part of it.
    pub seasons: BTreeSet<u32>,
}

impl Asked {
    pub fn all() -> Self {
        Self { all: true, ..Self::default() }
    }

    /// Only the coming episodes.
    pub fn coming() -> Self {
        Self { coming: true, ..Self::default() }
    }

    /// This and `other` together: asking again widens a request.
    pub fn with(&self, other: &Self) -> Self {
        let all = self.all || other.all;
        Self {
            all,
            coming: !all && (self.coming || other.coming),
            // The whole show has every season but specials.
            seasons: self.seasons.union(&other.seasons).copied().filter(|n| !all || *n == 0).collect(),
        }
    }

    /// What this asks for that `other` doesn't.
    pub(crate) fn beyond(&self, other: &Self) -> Self {
        Self {
            all: self.all && !other.all,
            coming: self.coming && !other.coming && !other.all,
            seasons: self.seasons.iter().copied().filter(|n| !other.asks_season(*n)).collect(),
        }
    }

    /// Whether it asks for nothing.
    pub fn is_empty(&self) -> bool {
        !self.all && !self.coming && self.seasons.is_empty()
    }

    /// Whether this asks for everything `other` does.
    pub fn covers(&self, other: &Self) -> bool {
        other.beyond(self).is_empty()
    }

    /// Whether it asks for all of `season`.
    pub fn asks_season(&self, season: u32) -> bool {
        (self.all && season > 0) || self.seasons.contains(&season)
    }

    /// Whether it asks for `episode`, airing after `today` (`2026-12-17`)
    /// when it isn't out yet.
    pub fn asks_for(&self, season: u32, date: Option<&str>, today: &str) -> bool {
        self.asks_season(season) || (self.coming && season > 0 && date.is_none_or(|d| d > today))
    }

    /// As stored: `episodes` (`all`, `coming` or `seasons`) and the
    /// seasons, as a JSON array, if any.
    pub(crate) fn stored(&self) -> (&'static str, Option<String>) {
        let seasons = (!self.seasons.is_empty())
            .then(|| serde_json::to_string(&self.seasons.iter().collect::<Vec<_>>()).unwrap_or_default());
        (self.episodes(), seasons)
    }

    /// What it asks for of the episodes: `all` (a movie, or the whole
    /// show), `coming` (besides any `seasons`), or `seasons`.
    pub fn episodes(&self) -> &'static str {
        match (self.all, self.coming) {
            (true, _) => "all",
            (false, true) => "coming",
            (false, false) => "seasons",
        }
    }

    pub(crate) fn read(episodes: &str, seasons: Option<&str>) -> Self {
        let seasons: BTreeSet<u32> = seasons.and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
        match episodes {
            "all" => Self { all: true, seasons, ..Self::default() },
            "coming" => Self { coming: true, seasons, ..Self::default() },
            _ => Self { seasons, ..Self::default() },
        }
    }
}

/// A request as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestRow {
    pub id: Uuid,
    pub profile: Uuid,
    /// The movie or show.
    pub work: Uuid,
    pub library: Uuid,
    /// The Radarr or Sonarr connection it was sent to.
    pub connection: Uuid,
    pub asked: Asked,
    pub made: i64,
    /// When it first asked for the show's coming episodes, or all of it:
    /// "coming" counts from then.
    pub coming_since: Option<i64>,
}

/// A request as stored, read by any query of them.
struct StoredRequest {
    id: Uuid,
    profile: Uuid,
    work: Uuid,
    library: Uuid,
    connection: Uuid,
    episodes: String,
    seasons: Option<String>,
    made: i64,
    coming_since: Option<i64>,
}

impl From<StoredRequest> for RequestRow {
    fn from(r: StoredRequest) -> Self {
        Self {
            id: r.id,
            profile: r.profile,
            work: r.work,
            library: r.library,
            connection: r.connection,
            asked: Asked::read(&r.episodes, r.seasons.as_deref()),
            made: r.made,
            coming_since: r.coming_since,
        }
    }
}

/// What a page of requests is narrowed to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RequestsFilter<'a> {
    /// Only those in this state, as their wants have it: `requested`,
    /// `searching`, `downloading`, `importing`, `available` or `failed`; or
    /// `gone`, as what they got has since.
    pub state: Option<&'a str>,
    /// Only those their profile hasn't watched all of
    /// ([`Catalog::requests_watched`], whose rule this is too).
    pub unwatched: bool,
}

/// How long a released request whose service answered something that
/// can't be read waits to be tried again, at first
/// ([`Catalog::retry_released`]).
pub const RELEASE_RETRY_FIRST_MS: i64 = 5 * 60 * 1000;
/// How many times such a request is tried before it's let go: about two
/// days of tries.
pub const RELEASE_TRIES_AT_MOST: i64 = 10;

/// The states a request may be in, by its wants and what's here
/// ([`RequestsFilter::state`]).
pub const REQUEST_STATES: [&str; 7] =
    ["requested", "searching", "downloading", "importing", "available", "gone", "failed"];

/// Where a page of requests ends: the last one's `made`, and its id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestsAfter {
    pub made: i64,
    pub id: Uuid,
}

/// A request to make, or widen.
#[derive(Debug, Clone)]
pub struct NewRequest {
    pub profile: Uuid,
    /// The movie or show.
    pub work: Uuid,
    pub library: Uuid,
    pub asked: Asked,
    /// The works wanted: the movie, or the show's episodes it asks for
    /// that aren't here.
    pub wants: Vec<Uuid>,
    /// The Radarr or Sonarr connection it goes through.
    pub connection: Uuid,
    /// The title there it was sent to.
    pub title: i64,
}

/// A request that went with its profile or library, still to be taken
/// back in Radarr or Sonarr as removing it would have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleasedRequest {
    pub id: i64,
    /// The title it was sent to, where that was kept.
    pub title: Option<i64>,
    /// Its work, which may be gone.
    pub work: Uuid,
    pub asked: Asked,
    /// The ids its work had.
    pub tmdb: Option<u64>,
    pub tvdb: Option<u64>,
    pub imdb: Option<String>,
    /// Waiting to be tried again ([`Catalog::retry_released`]): not
    /// released now, but still asking of its title.
    pub waiting: bool,
}

/// What a merge gave a request that its connection wasn't asked for yet
/// ([`Catalog::requests_to_send`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestParts {
    pub id: i64,
    /// The request's work and title, as they are now.
    pub work: Uuid,
    pub title: Option<i64>,
    /// What of the request to send, if any part of it is.
    pub asked: Asked,
    /// The open wants the merge gave it, which its parts may not cover.
    pub wants: Vec<Uuid>,
}

/// A request made or widened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedRequest {
    pub request: Uuid,
    /// Its wants that changed: made, joined, or failed and wanted again.
    pub changed: Vec<Uuid>,
    /// The `fulfiller` wants its wants took the place of, and their works.
    pub displaced: Vec<(Uuid, Uuid)>,
}

/// A want, as automation follows it.
#[derive(Debug, Clone, PartialEq)]
pub struct WantOn {
    pub id: Uuid,
    pub work: Uuid,
    /// `movie` or `episode`.
    pub kind: String,
    /// A movie itself; an episode's show.
    pub root: Uuid,
    /// An episode's season and number, in the aired order.
    pub episode: Option<(u32, u32)>,
    pub library: Uuid,
    pub reason: String,
    pub state: String,
    pub note: Option<String>,
    pub since: i64,
    pub progress: Option<f64>,
    pub done_at: Option<i64>,
}

/// A want's state as automation last read it.
#[derive(Debug, Clone, PartialEq)]
pub struct WantProgress {
    /// `wanted`, `searching`, `downloading`, `importing` or `failed`.
    pub state: &'static str,
    /// Why it failed: a key the client words.
    pub note: Option<String>,
    pub progress: Option<f64>,
    pub done_at: Option<i64>,
}

/// A want as listed (automation.md#the-api).
#[derive(Debug, Clone, PartialEq)]
pub struct WantListed {
    pub id: Uuid,
    pub work: Uuid,
    pub kind: String,
    /// A movie itself; an episode's show.
    pub root: Uuid,
    pub title: String,
    pub root_title: String,
    pub season: Option<i64>,
    pub number: Option<i64>,
    /// Whether it airs after today, or has no date yet, as `Asked::asks_for`
    /// tells what's still to come.
    pub to_air: bool,
    /// Whether a copy of its work is here, one whose file is only missing
    /// for now included.
    pub here: bool,
    pub library: Uuid,
    pub reason: String,
    pub state: String,
    pub note: Option<String>,
    pub progress: Option<f64>,
    pub done_at: Option<i64>,
    pub since: i64,
    pub until: Option<i64>,
    /// When it was met, missed or failed, in milliseconds since 1970.
    pub ended: Option<i64>,
    /// The profiles that asked: the recording rule's, or the requests'.
    pub by: Vec<Uuid>,
}

/// Which wants to list.
#[derive(Debug, Clone, Default)]
pub struct WantsFilter {
    /// Only those this profile is among `by` of.
    pub by: Option<Uuid>,
    /// Only those of this work: a movie, or a show's or season's episodes.
    pub work: Option<Uuid>,
    pub state: Option<String>,
    pub reason: Option<String>,
    pub library: Option<Uuid>,
    /// Only those whose work `access` sees.
    pub access: crate::Access,
    /// Of recordings' wants, only this profile's: a member sees no one
    /// else's recordings (automation.md#security).
    pub recordings_of: Option<Uuid>,
    pub limit: u32,
}

/// What a fulfiller's monitored titles want of the works here
/// ([`Catalog::mirror_fulfiller`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mirrored {
    pub made: Vec<Uuid>,
    pub gone: Vec<Uuid>,
}

impl Catalog {
    /// The work, as a request needs it; `None` when there's no such work.
    pub async fn requestable(&self, work: Uuid) -> Result<Option<Requestable>, CatalogError> {
        Ok(self.requestables(&[work]).await?.remove(&work))
    }

    /// Each of `works` still here, as a request needs it
    /// ([`Self::requestable`]), in two queries.
    pub async fn requestables(&self, works: &[Uuid]) -> Result<HashMap<Uuid, Requestable>, CatalogError> {
        if works.is_empty() {
            return Ok(HashMap::new());
        }
        let ids = crate::ids_json(works);
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.root_id AS "root!: Uuid", w."index" AS "index?: i64",
                      r.title, r.year AS "year?: i64", r.status, r.kind AS root_kind
               FROM works w JOIN works r ON r.id = w.root_id
               WHERE w.id IN (SELECT unhex(value) FROM json_each(?1))"#,
            ids
        )
        .fetch_all(self.db.read())
        .await?;
        let roots = crate::ids_json(rows.iter().map(|r| &r.root));
        let provided = sqlx::query!(
            r#"SELECT i.work_id AS "work!: Uuid", i.provider, i.value FROM work_ids i JOIN works r ON r.id = i.work_id
               WHERE i.work_id IN (SELECT unhex(value) FROM json_each(?1)) AND i.kind = r.kind
               ORDER BY i.provider"#,
            roots
        )
        .fetch_all(self.db.read())
        .await?;
        let id_of = |root: Uuid, provider: &str| {
            provided.iter().find(|i| i.work == root && i.provider == provider).map(|i| i.value.clone())
        };
        Ok(rows
            .into_iter()
            .map(|row| {
                let requestable = Requestable {
                    id: row.id,
                    kind: row.kind,
                    root: row.root,
                    index: row.index,
                    title: row.title,
                    year: row.year,
                    status: row.status,
                    tmdb: id_of(row.root, "tmdb").and_then(|v| v.parse().ok()),
                    tvdb: id_of(row.root, "tvdb").and_then(|v| v.parse().ok()),
                    imdb: id_of(row.root, "imdb"),
                };
                (row.id, requestable)
            })
            .collect())
    }

    /// The work of `kind` (`movie`, `show`) a provider's id names, if it's here.
    pub async fn work_by_provider_id(
        &self,
        kind: &str,
        provider: &str,
        value: &str,
    ) -> Result<Option<Uuid>, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT work_id AS "w!: Uuid" FROM work_ids WHERE provider = ?1 AND kind = ?2 AND value = ?3"#,
            provider,
            kind,
            value
        )
        .fetch_optional(self.db.read())
        .await?)
    }

    /// Whether `work` has a copy, in any library: not one hidden as its
    /// file is missing (scanning.md#finding-changes).
    pub async fn has_copy(&self, work: Uuid) -> Result<bool, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT 1 AS "one!: i64" FROM visible_copies c WHERE c.work_id = ?1
               LIMIT 1"#,
            work
        )
        .fetch_optional(self.db.read())
        .await?
        .is_some())
    }

    /// The libraries `work` has a row in: a copy there, or a request's.
    pub async fn libraries_of_work(&self, work: Uuid) -> Result<Vec<Uuid>, CatalogError> {
        Ok(sqlx::query_scalar!(r#"SELECT library_id AS "l!: Uuid" FROM library_works WHERE work_id = ?1"#, work)
            .fetch_all(self.db.read())
            .await?)
    }

    /// A show's episodes, in the aired order (or by their seasons' and
    /// their own numbers, without one), with whether each has a copy.
    pub async fn episodes_to_request(&self, show: Uuid) -> Result<Vec<EpisodeOf>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT e.id AS "id!: Uuid", COALESCE(n.season, s."index") AS "season?: i64",
                      COALESCE(n.number, e."index") AS "number?: f64", e.date,
                      EXISTS (SELECT 1 FROM visible_copies c WHERE c.work_id = e.id)
                        AS "here!: bool",
                      EXISTS (SELECT 1 FROM copies c WHERE c.work_id = e.id) AS "copied!: bool"
               FROM works e
               LEFT JOIN episode_numbers n ON n.work_id = e.id AND n."order" = 'aired'
               LEFT JOIN works s ON s.id = e.parent_id AND s.kind = 'season'
               WHERE e.root_id = ?1 AND e.kind = 'episode'"#,
            show
        )
        .fetch_all(self.db.read())
        .await?;
        let mut episodes: Vec<EpisodeOf> = rows
            .into_iter()
            .filter_map(|r| {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "checked whole and in range"
                )]
                let number = r.number.filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX))? as u32;
                Some(EpisodeOf {
                    id: r.id,
                    season: u32::try_from(r.season?).ok()?,
                    number,
                    date: r.date,
                    here: r.here,
                    held: r.copied && !r.here,
                })
            })
            .collect();
        episodes.sort_by_key(|e| (e.season, e.number));
        Ok(episodes)
    }

    /// A library's import target for automation, if one is set.
    pub async fn import_target(&self, library: Uuid) -> Result<Option<ImportTarget>, CatalogError> {
        let settings = sqlx::query_scalar!(
            r#"SELECT json_extract(settings, '$.import_target') AS "t?: String" FROM libraries WHERE id = ?1"#,
            library
        )
        .fetch_optional(self.db.read())
        .await?
        .flatten();
        Ok(settings.as_deref().and_then(ImportTarget::from_json))
    }

    /// Every library with an import target, and the target.
    pub async fn import_targets(&self) -> Result<Vec<(Library, ImportTarget)>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", name, kind, json_extract(settings, '$.import_target') AS "t?: String"
               FROM libraries WHERE json_extract(settings, '$.import_target') IS NOT NULL ORDER BY position"#
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                let target = ImportTarget::from_json(r.t.as_deref()?)?;
                Some((Library { id: r.id, name: r.name, kind: r.kind }, target))
            })
            .collect())
    }

    /// Sets a library's import target, or clears it (`None`). `false` when
    /// there's no such library. Its requests stay, and follow the new one.
    pub async fn set_import_target(&self, library: Uuid, target: Option<&ImportTarget>) -> Result<bool, CatalogError> {
        let json = target.map(ImportTarget::to_json);
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let done = sqlx::query!(
            "UPDATE libraries SET settings = CASE WHEN ?2 IS NULL THEN json_remove(settings, '$.import_target')
                                                  ELSE json_set(settings, '$.import_target', json(?2)) END,
                                  seq = ?3
             WHERE id = ?1",
            library,
            json,
            seq
        )
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() == 0 {
            return Ok(false);
        }
        tx.commit().await?;
        Ok(true)
    }

    /// A request by its id.
    pub async fn request(&self, id: Uuid) -> Result<Option<RequestRow>, CatalogError> {
        let row = sqlx::query_as!(
            StoredRequest,
            r#"SELECT id AS "id!: Uuid", profile_id AS "profile!: Uuid", work_id AS "work!: Uuid",
                      library_id AS "library!: Uuid", connection_id AS "connection!: Uuid", episodes, seasons, made,
                      coming_since
               FROM requests WHERE id = ?1"#,
            id
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(RequestRow::from))
    }

    /// What merges gave requests sent through `connection` that it wasn't
    /// asked for yet, the first first; not those waiting to be tried again
    /// ([`Self::retry_request_parts`]).
    pub async fn requests_to_send(&self, connection: Uuid) -> Result<Vec<RequestParts>, CatalogError> {
        let now = self.context.now_ms();
        let rows = sqlx::query!(
            r#"SELECT p.id AS "id!: i64", r.work_id AS "work!: Uuid", r.title_id,
                      p.episodes, p.seasons, p.wants
               FROM requests_to_send p JOIN requests r ON r.id = p.request_id
               WHERE r.connection_id = ?1 AND (p.retry_at IS NULL OR p.retry_at <= ?2) ORDER BY p.id"#,
            connection,
            now
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| RequestParts {
                id: r.id,
                work: r.work,
                title: r.title_id,
                asked: Asked::read(&r.episodes, Some(&r.seasons)),
                wants: serde_json::from_str(&r.wants).unwrap_or_default(),
            })
            .collect())
    }

    /// Parts to send whose service answered something that can't be read:
    /// tried again later, as a released request is
    /// ([`Self::retry_released`]). Whether they are.
    pub async fn retry_request_parts(&self, id: i64) -> Result<bool, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        // `tries` on the right is the count before this one.
        let tries = sqlx::query_scalar!(
            r#"UPDATE requests_to_send
               SET tries = tries + 1, retry_at = ?2 + min(?3 << tries, ?4)
               WHERE id = ?1 RETURNING tries AS "tries!: i64""#,
            id,
            now,
            RELEASE_RETRY_FIRST_MS,
            DAY_MS,
        )
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(tries.is_some_and(|tries| tries < RELEASE_TRIES_AT_MOST))
    }

    /// The requests of `work` sent to `before` at `connection` are for its
    /// `title` now: one put back there has another id.
    pub async fn set_requests_title(
        &self,
        connection: Uuid,
        work: Uuid,
        before: Option<i64>,
        title: i64,
    ) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "UPDATE requests SET title_id = ?4 WHERE connection_id = ?1 AND work_id = ?2 AND title_id IS ?3",
            connection,
            work,
            before,
            title
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// What one merge brought has been sent. The open wants of it that
    /// another connection is getting, for someone else, are kept: they're
    /// this one's to be asked for if they come to it
    /// (`wants_follow_requests`).
    pub async fn sent_request_parts(&self, id: i64) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "UPDATE requests_to_send SET episodes = 'seasons', seasons = '[]', tries = 0, retry_at = NULL, wants = (
                 SELECT json_group_array(j.value) FROM json_each(requests_to_send.wants) j
                 JOIN wants w ON w.id = unhex(j.value)
                 JOIN want_requests v ON v.want_id = w.id AND v.request_id = requests_to_send.request_id
                 JOIN requests r ON r.id = v.request_id
                 WHERE w.state NOT IN ('met', 'missed') AND w.rule_id != r.connection_id)
             WHERE id = ?1",
            id
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!("DELETE FROM requests_to_send WHERE id = ?1 AND wants = '[]'", id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// A profile's request for a work into a library, if it made one.
    pub async fn request_of(
        &self,
        profile: Uuid,
        work: Uuid,
        library: Uuid,
    ) -> Result<Option<RequestRow>, CatalogError> {
        let id = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM requests WHERE profile_id = ?1 AND work_id = ?2 AND library_id = ?3"#,
            profile,
            work,
            library
        )
        .fetch_optional(self.db.read())
        .await?;
        match id {
            Some(id) => self.request(id).await,
            None => Ok(None),
        }
    }

    /// Requests: a profile's, or everyone's (`None`), newest first.
    pub async fn requests(&self, profile: Option<Uuid>) -> Result<Vec<RequestRow>, CatalogError> {
        let rows = sqlx::query_as!(
            StoredRequest,
            r#"SELECT id AS "id!: Uuid", profile_id AS "profile!: Uuid", work_id AS "work!: Uuid",
                      library_id AS "library!: Uuid", connection_id AS "connection!: Uuid", episodes, seasons, made,
                      coming_since
               FROM requests WHERE ?1 IS NULL OR profile_id = ?1
               ORDER BY made DESC, id"#,
            profile
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(RequestRow::from).collect())
    }

    /// The requests sent through `connection` for its `title`, or (made
    /// before titles were kept) for `work`: those one removed counts as
    /// still asking, two works of one title among them.
    pub async fn requests_of_title(
        &self,
        connection: Uuid,
        title: i64,
        work: Uuid,
    ) -> Result<Vec<RequestRow>, CatalogError> {
        let rows = sqlx::query_as!(
            StoredRequest,
            r#"SELECT id AS "id!: Uuid", profile_id AS "profile!: Uuid", work_id AS "work!: Uuid",
                      library_id AS "library!: Uuid", connection_id AS "connection!: Uuid", episodes, seasons, made,
                      coming_since
               FROM requests WHERE connection_id = ?1 AND (title_id = ?2 OR work_id = ?3)
               ORDER BY made DESC, id"#,
            connection,
            title,
            work
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(RequestRow::from).collect())
    }

    /// [`Self::requests_page`], by the requests' wants alone: `available`
    /// is every one whose wants are all met, gone since or not.
    pub(crate) async fn requests_by_wants(
        &self,
        profile: Option<Uuid>,
        access: &crate::Access,
        after: Option<RequestsAfter>,
        limit: u32,
        filter: RequestsFilter<'_>,
    ) -> Result<Vec<RequestRow>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let (after_made, after_id) = after.map_or((None, None), |a| (Some(a.made), Some(a.id)));
        let limit = i64::from(limit.max(1));
        let rows = sqlx::query_as!(
            StoredRequest,
            r#"SELECT q.id AS "id!: Uuid", q.profile_id AS "profile!: Uuid", q.work_id AS "work!: Uuid",
                      q.library_id AS "library!: Uuid", q.connection_id AS "connection!: Uuid", q.episodes,
                      q.seasons, q.made, q.coming_since
               FROM requests q JOIN works w ON w.id = q.work_id
               WHERE (?1 IS NULL OR q.profile_id = ?1)
                 AND (?2 IS NULL OR q.made < ?2 OR (q.made = ?2 AND q.id > ?3))
                 AND (?4 IS NULL OR q.library_id IN (SELECT unhex(value) FROM json_each(?4)))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
                 -- A request's state as the API's `going` has it: keep the two alike.
                 AND (?7 IS NULL OR (SELECT CASE WHEN count(*) = 0 THEN 'requested'
                                                 WHEN sum(d.state <> 'met') = 0 THEN 'available'
                                                 WHEN sum(d.state = 'failed') > 0 THEN 'failed'
                                                 WHEN sum(d.state = 'importing') > 0 THEN 'importing'
                                                 WHEN sum(d.state = 'downloading') > 0 THEN 'downloading'
                                                 WHEN sum(d.state = 'searching') > 0 THEN 'searching'
                                                 ELSE 'requested' END
                                     FROM want_requests wr JOIN wants d ON d.id = wr.want_id
                                                           JOIN works w ON w.id = d.work_id
                                     WHERE wr.request_id = q.id AND (?5 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))) = ?7)
                 -- NULL, so not watched, where it asks for nothing that can be.
                 AND (NOT ?8 OR (
                      SELECT min(EXISTS (SELECT 1 FROM work_states s
                                         WHERE s.profile_id = q.profile_id AND s.work_id = w.id AND s.watched))
                      FROM works w
                      WHERE w.id IN (SELECT a.work_id FROM request_works a WHERE a.request_id = q.id) AND (?5 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))) IS NOT 1)
               ORDER BY q.made DESC, q.id LIMIT ?6"#,
            profile,
            after_made,
            after_id,
            libraries,
            rules,
            limit,
            filter.state,
            filter.unwatched
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(RequestRow::from).collect())
    }

    /// Makes a request, or widens the profile's for the work into the
    /// library, and wants `new.wants` for it: joining the want of each that
    /// another request has there (a failed one is wanted again: the same
    /// want, sent again), else making one. The work joins the library.
    pub async fn save_request(&self, new: &NewRequest) -> Result<SavedRequest, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let kept = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", connection_id AS "connection!: Uuid", episodes, seasons, coming_since
               FROM requests WHERE profile_id = ?1 AND work_id = ?2 AND library_id = ?3"#,
            new.profile,
            new.work,
            new.library
        )
        .fetch_optional(&mut *tx)
        .await?;
        let (request, asked, before, coming_since) = match kept {
            Some(row) => (
                row.id,
                Asked::read(&row.episodes, row.seasons.as_deref()).with(&new.asked),
                row.connection,
                row.coming_since,
            ),
            None => (self.context.new_id(), new.asked.clone(), new.connection, None),
        };
        // "Coming" counts from when it was first asked for, widened or not.
        let coming_since = if asked.all || asked.coming { coming_since.or(Some(now)) } else { None };
        let (episodes, seasons) = asked.stored();
        sqlx::query!(
            "INSERT INTO requests (id, profile_id, work_id, library_id, connection_id, episodes, seasons, made, seq,
                                   coming_since, title_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT (id) DO UPDATE SET connection_id = excluded.connection_id, episodes = excluded.episodes,
                                            seasons = excluded.seasons, seq = excluded.seq,
                                            coming_since = excluded.coming_since, title_id = excluded.title_id",
            request,
            new.profile,
            new.work,
            new.library,
            new.connection,
            episodes,
            seasons,
            now,
            seq,
            coming_since,
            new.title
        )
        .execute(&mut *tx)
        .await?;
        // Sent elsewhere now (its connection gone), its open wants that
        // went through the old one follow.
        if before != new.connection {
            sqlx::query!(
                "UPDATE wants SET rule_id = ?2, seq = ?3
                 WHERE id IN (SELECT want_id FROM want_requests WHERE request_id = ?1)
                   AND rule_id = ?4 AND state NOT IN ('met', 'missed')",
                request,
                new.connection,
                seq,
                before
            )
            .execute(&mut *tx)
            .await?;
        }
        let (changed, displaced) =
            want_for(&mut tx, &self.context, request, new.library, &new.wants, new.connection, now, seq).await?;
        place(&mut tx, new.work, new.library).await?;
        tx.commit().await?;
        Ok(SavedRequest { request, changed, displaced })
    }

    /// Wants `works` for a request already made: its show's episodes that
    /// came since. The wants made or joined, and those they displaced.
    pub async fn add_request_wants(
        &self,
        request: Uuid,
        works: &[Uuid],
        connection: Uuid,
    ) -> Result<SavedRequest, CatalogError> {
        let none = SavedRequest { request, changed: Vec::new(), displaced: Vec::new() };
        if works.is_empty() {
            return Ok(none);
        }
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let Some(library) =
            sqlx::query_scalar!(r#"SELECT library_id AS "l!: Uuid" FROM requests WHERE id = ?1"#, request)
                .fetch_optional(&mut *tx)
                .await?
        else {
            return Ok(none);
        };
        let seq = next_seq(&mut tx).await?;
        let (changed, displaced) =
            want_for(&mut tx, &self.context, request, library, works, connection, now, seq).await?;
        tx.commit().await?;
        Ok(SavedRequest { request, changed, displaced })
    }

    /// The works a request wants: those of its wants, met ones included.
    pub async fn request_wanted_works(&self, request: Uuid) -> Result<Vec<Uuid>, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT w.work_id AS "w!: Uuid" FROM want_requests wr JOIN wants w ON w.id = wr.want_id
               WHERE wr.request_id = ?1"#,
            request
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// The works that arrived for `request` since it was made, by the wants
    /// met in its library: those forgotten since too
    /// ([`Self::forget_wants`]), though their copies may have gone.
    pub async fn arrived_for(&self, request: &RequestRow) -> Result<Vec<Uuid>, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT d.work_id AS "w!: Uuid" FROM wants d JOIN works w ON w.id = d.work_id
               WHERE w.root_id = ?1 AND d.library_id = ?2 AND d.reason = 'request' AND d.state = 'met'
                 AND d.ended >= ?3"#,
            request.work,
            request.library,
            request.made
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// Removes a request: its profile leaves each of its wants, and those
    /// no other request is for go, unless met (kept for the work's
    /// history). The work leaves the library if nothing else keeps it
    /// there. The wants that went, and those that stay with fewer who
    /// asked; `None` when there's no such request.
    pub async fn remove_request(
        &self,
        id: Uuid,
    ) -> Result<Option<(Vec<(Uuid, Uuid)>, Vec<(Uuid, Uuid)>)>, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let Some(row) = sqlx::query!(
            r#"SELECT work_id AS "work!: Uuid", library_id AS "library!: Uuid" FROM requests WHERE id = ?1"#,
            id
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(None);
        };
        // Those no other request has, and not met, go with it
        // (`requests_wants_go`); the others stay, for whoever else asked.
        let wants = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.work_id AS "work!: Uuid",
                      (w.state NOT IN ('met', 'missed') AND NOT EXISTS (
                          SELECT 1 FROM want_requests o WHERE o.want_id = w.id AND o.request_id != ?1)) AS "goes!: bool"
               FROM want_requests wr JOIN wants w ON w.id = wr.want_id WHERE wr.request_id = ?1"#,
            id
        )
        .fetch_all(&mut *tx)
        .await?;
        let seq = next_seq(&mut tx).await?;
        sqlx::query!("DELETE FROM requests WHERE id = ?1", id).execute(&mut *tx).await?;
        let (mut gone, mut kept) = (Vec::new(), Vec::new());
        for want in wants {
            if want.goes {
                gone.push((want.id, want.work));
            } else {
                sqlx::query!("UPDATE wants SET seq = ?2 WHERE id = ?1", want.id, seq).execute(&mut *tx).await?;
                kept.push((want.id, want.work));
            }
        }
        // Its row there goes, unless a copy or another request keeps it.
        crate::scanned::availability(&mut tx, row.work, now).await?;
        tx.commit().await?;
        Ok(Some((gone, kept)))
    }

    /// The requests that went with their profile or library (or into
    /// another's, through another connection) and are to be released
    /// through `connection`, the first first; those waiting to be tried
    /// again ([`Self::retry_released`]) said so.
    pub async fn released_requests(&self, connection: Uuid) -> Result<Vec<ReleasedRequest>, CatalogError> {
        let now = self.context.now_ms();
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: i64", title_id, work_id AS "work!: Uuid", episodes, seasons, tmdb, tvdb, imdb,
                      coalesce(retry_at > ?2, 0) AS "waiting!: bool"
               FROM requests_released WHERE connection_id = ?1
               ORDER BY id"#,
            connection,
            now
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| ReleasedRequest {
                id: r.id,
                title: r.title_id,
                work: r.work,
                asked: Asked::read(&r.episodes, r.seasons.as_deref()),
                tmdb: r.tmdb.and_then(|v| v.parse().ok()),
                tvdb: r.tvdb.and_then(|v| v.parse().ok()),
                imdb: r.imdb,
                waiting: r.waiting,
            })
            .collect())
    }

    /// The connections with requests to release through them now.
    pub async fn released_connections(&self) -> Result<Vec<Uuid>, CatalogError> {
        let now = self.context.now_ms();
        Ok(sqlx::query_scalar!(
            r#"SELECT DISTINCT connection_id AS "c!: Uuid" FROM requests_released
               WHERE retry_at IS NULL OR retry_at <= ?1"#,
            now
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// A request released whose service answered something that can't be
    /// read: tried again [`RELEASE_RETRY_FIRST_MS`] later, twice as long
    /// after each try (a day at most), until its [`RELEASE_TRIES_AT_MOST`]th,
    /// when it's forgotten. Whether it's tried again.
    pub async fn retry_released(&self, id: i64) -> Result<bool, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        // `tries` on the right is the count before this one.
        let tries = sqlx::query_scalar!(
            r#"UPDATE requests_released
               SET tries = tries + 1, retry_at = ?2 + min(?3 << tries, ?4)
               WHERE id = ?1 RETURNING tries AS "tries!: i64""#,
            id,
            now,
            RELEASE_RETRY_FIRST_MS,
            DAY_MS,
        )
        .fetch_optional(&mut *tx)
        .await?;
        let again = tries.is_some_and(|tries| tries < RELEASE_TRIES_AT_MOST);
        if tries.is_some() && !again {
            sqlx::query!("DELETE FROM requests_released WHERE id = ?1", id).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(again)
    }

    /// Forgets a request released ([`Self::released_requests`]).
    pub async fn forget_released(&self, id: i64) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        sqlx::query!("DELETE FROM requests_released WHERE id = ?1", id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The requests for a whole show, or its coming episodes, made before
    /// `before`, whose show has ended ([`Requestable::running`]).
    pub async fn requests_of_ended_shows(&self, before: i64) -> Result<Vec<RequestRow>, CatalogError> {
        let rows = sqlx::query_as!(
            StoredRequest,
            r#"SELECT q.id AS "id!: Uuid", q.profile_id AS "profile!: Uuid", q.work_id AS "work!: Uuid",
                      q.library_id AS "library!: Uuid", q.connection_id AS "connection!: Uuid", q.episodes, q.seasons,
                      q.made, q.coming_since
               FROM requests q JOIN works w ON w.id = q.work_id
               WHERE q.episodes != 'seasons' AND w.kind = 'show' AND w.status IN ('ended', 'canceled')
                 AND q.made < ?1
               ORDER BY q.made, q.id"#,
            before
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(RequestRow::from).collect())
    }

    /// Gives `request` a met want of each of `works` that arrived in its
    /// library since it was made, met when it did: its own was forgotten
    /// while its show was running ([`Self::forget_wants`]). One its copy
    /// met, this request's or another's, is shared. Says which, for open
    /// pages: it's no news to notify anyone of.
    pub async fn keep_arrived(&self, request: &RequestRow, works: &[Uuid]) -> Result<Vec<Uuid>, CatalogError> {
        let ids = crate::ids_json(works);
        let arrived = sqlx::query!(
            r#"SELECT l.work_id AS "work!: Uuid", l.added AS "added!: i64",
                      (SELECT id FROM wants WHERE work_id = l.work_id AND library_id = ?1 AND reason = 'request'
                         AND state = 'met' AND ended >= max(?3, l.added) ORDER BY ended LIMIT 1) AS "met?: Uuid"
               FROM library_works l
               WHERE l.library_id = ?1 AND l.work_id IN (SELECT unhex(value) FROM json_each(?2)) AND l.copies > 0
                 AND l.added >= ?3"#,
            request.library,
            ids,
            request.made
        )
        .fetch_all(self.db.read())
        .await?;
        if arrived.is_empty() {
            return Ok(Vec::new());
        }
        let mut kept = Vec::with_capacity(arrived.len());
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        for episode in arrived {
            let want = match episode.met {
                Some(want) => want,
                None => {
                    let want = self.context.new_id();
                    sqlx::query!(
                        "INSERT INTO wants (id, work_id, reason, rule_id, library_id, state, since, ended, seq)
                         SELECT ?1, id, 'request', ?3, ?4, 'met', ?5, ?5, ?6 FROM works WHERE id = ?2",
                        want,
                        episode.work,
                        request.connection,
                        request.library,
                        episode.added,
                        seq
                    )
                    .execute(&mut *tx)
                    .await?;
                    want
                }
            };
            sqlx::query!(
                "INSERT OR IGNORE INTO want_requests (want_id, request_id)
                 SELECT w.id, r.id FROM wants w, requests r WHERE w.id = ?1 AND r.id = ?2",
                want,
                request.id
            )
            .execute(&mut *tx)
            .await?;
            kept.push(want);
        }
        tx.commit().await?;
        Ok(kept)
    }

    /// Requests with nothing left to follow, made before `before`: a
    /// movie's, some seasons', or one of `complete` (an ended show's, with
    /// nothing more to want), whose wants were all met before then, or have
    /// gone. A running show's stays for the episodes still to come. The
    /// requests that went, as they were.
    pub async fn forget_requests(&self, before: i64, complete: &[Uuid]) -> Result<Vec<RequestRow>, CatalogError> {
        let now = self.context.now_ms();
        let complete = crate::ids_json(complete);
        let mut tx = self.db.write().await?;
        let gone = sqlx::query_as!(
            StoredRequest,
            r#"DELETE FROM requests WHERE made < ?1
                 AND (episodes = 'seasons'
                      OR (episodes = 'all' AND (SELECT kind FROM works WHERE id = requests.work_id) = 'movie')
                      -- Its show may go on since.
                      OR (id IN (SELECT unhex(value) FROM json_each(?2))
                          AND (SELECT status FROM works WHERE id = requests.work_id) IN ('ended', 'canceled')))
                 AND NOT EXISTS (SELECT 1 FROM want_requests wr JOIN wants w ON w.id = wr.want_id
                                 WHERE wr.request_id = requests.id
                                   AND (w.ended IS NULL OR w.ended >= ?1 OR w.state = 'failed'))
               RETURNING id AS "id!: Uuid", profile_id AS "profile!: Uuid", work_id AS "work!: Uuid",
                         library_id AS "library!: Uuid", connection_id AS "connection!: Uuid", episodes, seasons, made,
                         coming_since"#,
            before,
            complete
        )
        .fetch_all(&mut *tx)
        .await?;
        for request in &gone {
            crate::scanned::availability(&mut tx, request.work, now).await?;
        }
        tx.commit().await?;
        Ok(gone.into_iter().map(RequestRow::from).collect())
    }

    /// Requests with a want that failed, and every one done, before
    /// `before`: to remove, as their wants have been kept 30 days. A
    /// movie's, some seasons', or one of `complete`, as
    /// [`Self::forget_requests`] has it; a running show's stays with its
    /// failed wants.
    pub async fn requests_failed_before(&self, before: i64, complete: &[Uuid]) -> Result<Vec<Uuid>, CatalogError> {
        let complete = crate::ids_json(complete);
        Ok(sqlx::query_scalar!(
            r#"SELECT r.id AS "id!: Uuid" FROM requests r
               WHERE (r.episodes = 'seasons' OR (SELECT kind FROM works WHERE id = r.work_id) = 'movie'
                      OR (r.id IN (SELECT unhex(value) FROM json_each(?2))
                          AND (SELECT status FROM works WHERE id = r.work_id) IN ('ended', 'canceled')))
                 AND EXISTS (SELECT 1 FROM want_requests wr JOIN wants w ON w.id = wr.want_id
                             WHERE wr.request_id = r.id AND w.state = 'failed')
                 AND NOT EXISTS (SELECT 1 FROM want_requests wr JOIN wants w ON w.id = wr.want_id
                                 WHERE wr.request_id = r.id AND (w.ended IS NULL OR w.ended >= ?1))"#,
            before,
            complete
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// The open wants Radarr or Sonarr `connection` is getting: requests'
    /// and its own monitored titles', failed ones included.
    pub async fn wants_on(&self, connection: Uuid) -> Result<Vec<WantOn>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.work_id AS "work!: Uuid", x.kind, x.root_id AS "root!: Uuid",
                      COALESCE(n.season, s."index") AS "season?: i64", COALESCE(n.number, x."index") AS "number?: f64",
                      w.library_id AS "library!: Uuid", w.reason, w.state, w.note, w.since,
                      w.progress, w.done_at
               FROM wants w JOIN works x ON x.id = w.work_id
               LEFT JOIN episode_numbers n ON n.work_id = x.id AND n."order" = 'aired'
               LEFT JOIN works s ON s.id = x.parent_id AND s.kind = 'season'
               WHERE w.rule_id = ?1 AND w.reason IN ('request', 'fulfiller') AND w.state NOT IN ('met', 'missed')"#,
            connection
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let season = r.season.and_then(|s| u32::try_from(s).ok());
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "checked whole and in range"
                )]
                let number =
                    r.number.filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX)).map(|n| n as u32);
                let episode = if r.kind == "episode" { season.zip(number) } else { None };
                WantOn {
                    id: r.id,
                    work: r.work,
                    kind: r.kind,
                    root: r.root,
                    episode,
                    library: r.library,
                    reason: r.reason,
                    state: r.state,
                    note: r.note,
                    since: r.since,
                    progress: r.progress,
                    done_at: r.done_at,
                }
            })
            .collect())
    }

    /// Writes a want's state as automation read it. A failed want ends
    /// now, to be kept 30 days; one leaving `failed` is open again. One met
    /// meanwhile, gone, asked for again or moved to another connection
    /// is left alone. Whether it changed.
    pub async fn set_want_progress(
        &self,
        connection: Uuid,
        want: Uuid,
        since: i64,
        progress: &WantProgress,
    ) -> Result<bool, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let done = sqlx::query!(
            r#"UPDATE wants SET state = ?2, note = ?3, progress = ?4, done_at = ?5,
                                ended = CASE WHEN ?2 = 'failed' THEN COALESCE(CASE WHEN state = 'failed' THEN ended END, ?6)
                                        END,
                                seq = ?7
               WHERE id = ?1 AND since = ?8 AND rule_id = ?9 AND state NOT IN ('met', 'missed')
                 AND (state IS NOT ?2 OR note IS NOT ?3 OR progress IS NOT ?4 OR done_at IS NOT ?5)"#,
            want,
            progress.state,
            progress.note,
            progress.progress,
            progress.done_at,
            now,
            seq,
            since,
            connection
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if done == 0 {
            return Ok(false);
        }
        tx.commit().await?;
        Ok(true)
    }

    /// Makes `connection`'s monitored titles' wants match `wanted` (each a
    /// work here and the library it goes to): those missing made, those no
    /// longer wanted gone. A work a request wants isn't wanted for the
    /// fulfiller too, and one with a copy isn't wanted at all.
    pub async fn mirror_fulfiller(&self, connection: Uuid, wanted: &[(Uuid, Uuid)]) -> Result<Mirrored, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let kept: Vec<(Uuid, Uuid, Uuid)> = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", work_id AS "work!: Uuid", library_id AS "library!: Uuid" FROM wants
               WHERE rule_id = ?1 AND reason = 'fulfiller' AND state NOT IN ('met', 'missed')"#,
            connection
        )
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(|r| (r.id, r.work, r.library))
        .collect();
        let wanting: std::collections::HashSet<(Uuid, Uuid)> = wanted.iter().copied().collect();
        let mut gone = Vec::new();
        for (id, work, library) in &kept {
            if !wanting.contains(&(*work, *library)) {
                sqlx::query!("DELETE FROM wants WHERE id = ?1", id).execute(&mut *tx).await?;
                gone.push(*id);
            }
        }
        let had: std::collections::HashSet<(Uuid, Uuid)> = kept.iter().map(|(_, w, l)| (*w, *l)).collect();
        let mut made = Vec::new();
        for (work, library) in wanted.iter().filter(|w| !had.contains(w)) {
            let id = self.context.new_id();
            let done = sqlx::query!(
                "INSERT INTO wants (id, work_id, reason, rule_id, library_id, state, since, seq)
                 SELECT ?1, ?2, 'fulfiller', ?3, ?4, 'wanted', ?5, ?6
                 WHERE EXISTS (SELECT 1 FROM works WHERE id = ?2)
                   AND NOT EXISTS (SELECT 1 FROM visible_copies c WHERE c.work_id = ?2)
                   AND NOT EXISTS (SELECT 1 FROM wants WHERE work_id = ?2 AND reason = 'request'
                                   AND state NOT IN ('met', 'missed'))",
                id,
                work,
                connection,
                library,
                now,
                seq
            )
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if done > 0 {
                made.push(id);
            }
        }
        tx.commit().await?;
        Ok(Mirrored { made, gone })
    }

    /// The profiles who asked for each of `wants`: a request's, or a
    /// recording rule's.
    async fn wants_by(&self, wants: &[Uuid]) -> Result<HashMap<Uuid, Vec<Uuid>>, CatalogError> {
        let ids = crate::ids_json(wants);
        let rows = sqlx::query!(
            r#"SELECT wr.want_id AS "want!: Uuid", r.profile_id AS "profile!: Uuid"
               FROM want_requests wr JOIN requests r ON r.id = wr.request_id
               WHERE wr.want_id IN (SELECT unhex(value) FROM json_each(?1))
               UNION
               SELECT id AS "want!: Uuid", by_profile AS "profile!: Uuid" FROM wants
               WHERE id IN (SELECT unhex(value) FROM json_each(?1)) AND by_profile IS NOT NULL"#,
            ids
        )
        .fetch_all(self.db.read())
        .await?;
        let mut by: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        for row in rows {
            by.entry(row.want).or_default().push(row.profile);
        }
        for profiles in by.values_mut() {
            profiles.sort();
            profiles.dedup();
        }
        Ok(by)
    }

    /// The wants of each of `requests`, as listed: those whose work
    /// `access`'s rules allow. A want is in its request's library, so only
    /// the rules are checked.
    pub async fn requests_wants(
        &self,
        requests: &[Uuid],
        access: &crate::Access,
    ) -> Result<HashMap<Uuid, Vec<WantListed>>, CatalogError> {
        let (ids, rules) = (crate::ids_json(requests), access.rules_json());
        let pairs = sqlx::query!(
            r#"SELECT wr.request_id AS "request!: Uuid", wr.want_id AS "want!: Uuid"
               FROM want_requests wr JOIN wants d ON d.id = wr.want_id JOIN works w ON w.id = d.work_id
               WHERE wr.request_id IN (SELECT unhex(value) FROM json_each(?1))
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
            ids,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        let wants: Vec<Uuid> = pairs.iter().map(|p| p.want).collect();
        let listed = self.wants_seen(&wants, access.libraries_json()).await?;
        let mut out: HashMap<Uuid, Vec<WantListed>> = HashMap::new();
        for pair in pairs {
            if let Some(want) = listed.get(&pair.want) {
                out.entry(pair.request).or_default().push(want.clone());
            }
        }
        Ok(out)
    }

    /// Of `asked`, each a request and a profile, those where the profile
    /// has watched all the request asks for that can be watched
    /// (`request_works`): its film, or every episode of the seasons it asks
    /// for, of those `access`'s rules allow. Never a whole show or its
    /// coming episodes, which have nothing to watch all of. The same rule as
    /// [`RequestsFilter::unwatched`].
    pub async fn requests_watched(
        &self,
        asked: &[(Uuid, Uuid)],
        access: &crate::Access,
    ) -> Result<HashSet<(Uuid, Uuid)>, CatalogError> {
        if asked.is_empty() {
            return Ok(HashSet::new());
        }
        let pairs = serde_json::Value::Array(
            asked
                .iter()
                .map(|(request, profile)| {
                    serde_json::json!([request.simple().to_string(), profile.simple().to_string()])
                })
                .collect(),
        )
        .to_string();
        let rules = access.rules_json();
        let watched = sqlx::query!(
            r#"WITH asked AS (SELECT unhex(json_extract(value, '$[0]')) AS request,
                                     unhex(json_extract(value, '$[1]')) AS profile FROM json_each(?1))
               SELECT a.request AS "request!: Uuid", a.profile AS "profile!: Uuid"
               -- The view alone in its own query: joined, it's read for every request there is.
               FROM asked a CROSS JOIN works w
                 ON w.id IN (SELECT rw.work_id FROM request_works rw WHERE rw.request_id = a.request)
               WHERE (?2 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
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
               GROUP BY a.request, a.profile
               HAVING min(EXISTS (SELECT 1 FROM work_states s
                                  WHERE s.profile_id = a.profile AND s.work_id = w.id AND s.watched))"#,
            pairs,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(watched.into_iter().map(|w| (w.request, w.profile)).collect())
    }

    /// Wants, newest first, as `filter` says; at most `filter.limit`. Those
    /// kept past their time, for [`Self::arrived_for`] alone, aren't listed.
    pub async fn wants(&self, filter: &WantsFilter) -> Result<Vec<WantListed>, CatalogError> {
        let (libraries, rules) = (filter.access.libraries_json(), filter.access.rules_json());
        let limit = i64::from(filter.limit.max(1));
        let kept_since = self.context.now_ms() - crate::wants::WANTS_KEPT_MS;
        let ids = sqlx::query_scalar!(
            r#"SELECT d.id AS "id!: Uuid" FROM wants d JOIN works w ON w.id = d.work_id
               WHERE (?1 IS NULL OR d.by_profile = ?1 OR EXISTS (
                        SELECT 1 FROM want_requests wr JOIN requests r ON r.id = wr.request_id
                        WHERE wr.want_id = d.id AND r.profile_id = ?1))
                 AND (?2 IS NULL OR w.id = ?2 OR w.parent_id = ?2 OR w.root_id = ?2)
                 AND (?3 IS NULL OR d.state = ?3)
                 AND (?4 IS NULL OR d.reason = ?4)
                 AND (?5 IS NULL OR d.library_id = ?5)
                 AND (?9 IS NULL OR d.reason != 'recording' OR d.by_profile = ?9)
                 AND NOT (d.reason = 'request' AND d.state = 'met' AND d.ended < ?10
                          AND NOT EXISTS (SELECT 1 FROM want_requests WHERE want_id = d.id))
                 AND (?6 IS NULL OR d.library_id IN (SELECT unhex(value) FROM json_each(?6)))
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
               ORDER BY d.since DESC, d.id LIMIT ?8"#,
            filter.by,
            filter.work,
            filter.state,
            filter.reason,
            filter.library,
            libraries,
            rules,
            limit,
            filter.recordings_of,
            kept_since
        )
        .fetch_all(self.db.read())
        .await?;
        let listed = self.wants_of(&ids).await?;
        Ok(ids.iter().filter_map(|id| listed.get(id).cloned()).collect())
    }

    /// Each of `wants` still kept, as listed.
    pub async fn wants_of(&self, wants: &[Uuid]) -> Result<HashMap<Uuid, WantListed>, CatalogError> {
        self.wants_seen(wants, None).await
    }

    /// The same, `here` being in one of `libraries` alone (`None`: any).
    async fn wants_seen(
        &self,
        wants: &[Uuid],
        libraries: Option<String>,
    ) -> Result<HashMap<Uuid, WantListed>, CatalogError> {
        if wants.is_empty() {
            return Ok(HashMap::new());
        }
        let ids = crate::ids_json(wants);
        let today = self.context.today();
        let rows = sqlx::query!(
            r#"SELECT d.id AS "id!: Uuid", d.work_id AS "work!: Uuid", w.kind, w.root_id AS "root!: Uuid",
                      w.title, r.title AS "root_title!: String",
                      COALESCE(n.season, s."index") AS "season?: i64", COALESCE(n.number, w."index") AS "number?: f64",
                      coalesce(w.date > ?2, 1) AS "to_air!: bool",
                      EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                                AND (?3 IS NULL OR EXISTS (
                                    SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                                    JOIN locations l ON l.id = f.location_id
                                    WHERE p.copy_id = c.id
                                      AND l.library_id IN (SELECT unhex(value) FROM json_each(?3))))) AS "here!: bool",
                      d.library_id AS "library!: Uuid", d.reason, d.state, d.note, d.progress, d.done_at,
                      d.since, d."until" AS "until?: i64", d.ended
               FROM wants d JOIN works w ON w.id = d.work_id JOIN works r ON r.id = w.root_id
               LEFT JOIN episode_numbers n ON n.work_id = w.id AND n."order" = 'aired'
               LEFT JOIN works s ON s.id = w.parent_id AND s.kind = 'season'
               WHERE d.id IN (SELECT unhex(value) FROM json_each(?1))"#,
            ids,
            today,
            libraries
        )
        .fetch_all(self.db.read())
        .await?;
        let mut by = self.wants_by(wants).await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                #[expect(clippy::cast_possible_truncation, reason = "an episode's number, checked whole")]
                let number = r.number.filter(|n| n.fract() == 0.0).map(|n| n as i64);
                let want = WantListed {
                    id: r.id,
                    work: r.work,
                    kind: r.kind,
                    root: r.root,
                    title: r.title,
                    root_title: r.root_title,
                    season: r.season,
                    number,
                    to_air: r.to_air,
                    here: r.here,
                    library: r.library,
                    reason: r.reason,
                    state: r.state,
                    note: r.note,
                    progress: r.progress,
                    done_at: r.done_at,
                    since: r.since,
                    until: r.until,
                    ended: r.ended,
                    by: by.remove(&r.id).unwrap_or_default(),
                };
                (want.id, want)
            })
            .collect())
    }
}

/// Wants each of `works` into `library` for `request`: joining an open
/// request want there (a failed one wanted again), else making one. The
/// wants made, joined or wanted again.
#[expect(clippy::too_many_arguments, reason = "one transaction's parts")]
async fn want_for(
    tx: &mut Transaction<'static, Sqlite>,
    context: &context::Context,
    request: Uuid,
    library: Uuid,
    works: &[Uuid],
    connection: Uuid,
    now: i64,
    seq: i64,
) -> Result<(Vec<Uuid>, Vec<(Uuid, Uuid)>), CatalogError> {
    let (mut changed, mut displaced) = (Vec::new(), Vec::new());
    for work in works {
        let open = sqlx::query!(
            // Its own first: two people's requests merged may each have one.
            r#"SELECT id AS "id!: Uuid", state FROM wants
               WHERE work_id = ?1 AND library_id = ?2 AND reason = 'request' AND state NOT IN ('met', 'missed')
               ORDER BY EXISTS (SELECT 1 FROM want_requests v WHERE v.want_id = wants.id AND v.request_id = ?3) DESC,
                        since LIMIT 1"#,
            work,
            library,
            request
        )
        .fetch_optional(&mut **tx)
        .await?;
        let want = match open {
            Some(row) => {
                if row.state == "failed" {
                    sqlx::query!(
                        "UPDATE wants SET state = 'wanted', note = NULL, progress = NULL, done_at = NULL, ended = NULL,
                                rule_id = ?2, since = ?3, seq = ?4
                         WHERE id = ?1",
                        row.id,
                        connection,
                        now,
                        seq
                    )
                    .execute(&mut **tx)
                    .await?;
                }
                row.id
            }
            None => {
                let id = context.new_id();
                sqlx::query!(
                    "INSERT INTO wants (id, work_id, reason, rule_id, library_id, state, since, seq)
                     VALUES (?1, ?2, 'request', ?3, ?4, 'wanted', ?5, ?6)",
                    id,
                    work,
                    connection,
                    library,
                    now,
                    seq
                )
                .execute(&mut **tx)
                .await?;
                // A fulfiller's want of the work steps aside for it.
                let gone = sqlx::query_scalar!(
                    r#"DELETE FROM wants WHERE work_id = ?1 AND reason = 'fulfiller' AND state NOT IN ('met', 'missed')
                       RETURNING id AS "id!: Uuid""#,
                    work
                )
                .fetch_all(&mut **tx)
                .await?;
                displaced.extend(gone.into_iter().map(|id| (id, *work)));
                id
            }
        };
        sqlx::query!("INSERT OR IGNORE INTO want_requests (want_id, request_id) VALUES (?1, ?2)", want, request)
            .execute(&mut **tx)
            .await?;
        // One it met before of the work, whose copy has gone, no longer counts.
        sqlx::query!(
            "DELETE FROM want_requests WHERE request_id = ?2 AND want_id <> ?1
               AND want_id IN (SELECT id FROM wants WHERE work_id = ?3 AND state = 'met')",
            want,
            request,
            work
        )
        .execute(&mut **tx)
        .await?;
        sqlx::query!("UPDATE wants SET seq = ?2 WHERE id = ?1", want, seq).execute(&mut **tx).await?;
        // Its copy came as it was being asked for, before there was a want to meet.
        // As a scan meets it: into its own library, its files not missing.
        sqlx::query!(
            "UPDATE wants SET state = 'met', note = NULL, progress = NULL, done_at = NULL, ended = ?3
             WHERE id = ?1 AND EXISTS (
                 SELECT 1 FROM visible_copies c
                 WHERE c.work_id = ?2
                   AND EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                               JOIN locations l ON l.id = f.location_id
                               WHERE p.copy_id = c.id AND l.library_id = ?4)
                   AND NOT EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                                   WHERE p.copy_id = c.id AND f.missing_since IS NOT NULL))",
            want,
            work,
            now,
            library
        )
        .execute(&mut **tx)
        .await?;
        if !changed.contains(&want) {
            changed.push(want);
        }
    }
    Ok((changed, displaced))
}

/// Puts `work` (a movie or a show) in `library`, if it isn't there: a row
/// with no copies, kept while a request asks for it there.
pub(crate) async fn place(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    library: Uuid,
) -> Result<(), CatalogError> {
    sqlx::query!(
        "INSERT OR IGNORE INTO library_works (library_id, work_id, parent_id, root_id, kind)
         SELECT ?2, id, parent_id, root_id, kind FROM works WHERE id = ?1",
        work,
        library
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seasons(numbers: &[u32]) -> Asked {
        Asked { seasons: numbers.iter().copied().collect(), ..Asked::default() }
    }

    #[test]
    fn asking_again_widens_a_request() {
        assert_eq!(seasons(&[1]).with(&seasons(&[2])), seasons(&[1, 2]));
        assert_eq!(seasons(&[1]).with(&Asked::all()), Asked::all());
        let coming = Asked { coming: true, ..Asked::default() };
        assert_eq!(coming.with(&seasons(&[3])), Asked { coming: true, seasons: [3].into(), all: false });
        assert!(Asked::all().covers(&seasons(&[4])));
        assert!(seasons(&[1, 2]).covers(&seasons(&[2])));
        assert!(!seasons(&[1]).covers(&seasons(&[1, 2])));
        assert!(!seasons(&[1]).covers(&coming));
        assert!(!coming.covers(&Asked::all()));
    }

    #[test]
    fn specials_are_asked_for_besides_the_whole_show() {
        let both = Asked { all: true, seasons: [0].into(), ..Asked::default() };
        assert!(!Asked::all().covers(&seasons(&[0])));
        assert_eq!(Asked::all().with(&seasons(&[0, 2])), both);
        assert_eq!(both.with(&Asked::coming()), both);
        assert!(both.covers(&seasons(&[0, 2])) && both.covers(&Asked::all()));
        assert_eq!(seasons(&[0, 2]).beyond(&Asked::all()), seasons(&[0]));
        assert!(both.asks_for(0, None, "2026-12-17"));
    }

    #[test]
    fn a_request_asks_for_its_episodes() {
        let today = "2026-12-17";
        assert!(Asked::all().asks_for(1, Some("2020-01-01"), today));
        assert!(!Asked::all().asks_for(0, None, today), "specials aren't the whole show");
        assert!(seasons(&[0]).asks_for(0, None, today), "unless asked for");
        let coming = Asked { coming: true, ..Asked::default() };
        assert!(coming.asks_for(3, Some("2026-12-18"), today));
        assert!(coming.asks_for(3, None, today), "no date yet: still to come");
        assert!(!coming.asks_for(3, Some("2026-12-17"), today));
    }

    #[test]
    fn requests_are_stored_as_asked() {
        for asked in [
            Asked::all(),
            Asked::all().with(&seasons(&[0])),
            seasons(&[2, 1]),
            Asked { coming: true, seasons: [4].into(), all: false },
        ] {
            let (episodes, stored) = asked.stored();
            assert_eq!(Asked::read(episodes, stored.as_deref()), asked);
        }
    }
}
