//! Activity's History ([web.md](../../../specs/web.md#activity)): each play,
//! who played what on which device, how it played and for how long, kept
//! for as long as Settings → Server → History says, and pruned by a daily
//! Upkeep job ([ops.md](../../../specs/ops.md#history-and-the-dashboards-numbers)).
//!
//! A play is written once its session first plays, kept up to date while it
//! plays, and closed as it ends. A session that replaces another on the same
//! work and device (a step in quality, another audio track, a retry) carries
//! its play on, so a play is what the person did, not each stream the
//! server made for it. Plays left open by a server that stopped without
//! ending them are closed at the next start ([`Playback::close_open_plays`]).
//!
//! Who sees whose plays is decided in the query, by the roles as they are
//! now ([accounts.md](../../../specs/accounts.md#sessions)): the owner sees
//! everyone's; another administrator sees members' accounts' and their own
//! account's, never the owner's or other administrators' accounts', and
//! nothing says any were left out.

use std::sync::Arc;
use std::time::Duration;

use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError, Schedule};
use uuid::Uuid;

use crate::Who;
use crate::sessions::{PlayState, Playback};

/// The pruning job's kind: plays older than the setting, and the
/// dashboard's minute averages older than 30 days.
pub const PRUNE: &str = "playback.prune_history";
/// How often it runs.
pub const PRUNE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// How long the dashboard's minute averages are kept: not a setting.
pub const MINUTES_KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// Plays a page of History holds.
pub const PAGE: u32 = 50;
/// The most a report's gap counts as played: a player that went quiet
/// while playing isn't counted as playing until its session ends.
const GAP_COUNTED_AT_MOST: Duration = Duration::from_secs(30);

/// What kind of device a play is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    /// The web client in a browser.
    Browser,
    /// A Jellyfin app.
    Jellyfin,
    /// A Google Cast device, cast to.
    Cast,
    /// An AirPlay device, cast to.
    Airplay,
    /// A play brought from Plex's history by moving in, on the device Plex
    /// named (catalog's `bring_plays` writes it).
    Plex,
}

impl DeviceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Browser => "browser",
            Self::Jellyfin => "jellyfin",
            Self::Cast => "cast",
            Self::Airplay => "airplay",
            Self::Plex => "plex",
        }
    }

    pub fn of(code: &str) -> Option<Self> {
        Some(match code {
            "browser" => Self::Browser,
            "jellyfin" => Self::Jellyfin,
            "cast" => Self::Cast,
            "airplay" => Self::Airplay,
            "plex" => Self::Plex,
            _ => return None,
        })
    }
}

/// A device as the app that plays on it names it, for History: written
/// as each play is asked for ([`Playback::describe_device`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceAbout {
    pub kind: DeviceKind,
    /// "Living Room Apple TV", "Firefox on Windows".
    pub name: String,
    /// "Swiftfin", "Bosh", "Google Cast".
    pub app: String,
    /// "1.3"; empty where there's none.
    pub version: String,
}

/// How long plays are kept (Settings → Server → History).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Keep {
    ThreeMonths,
    #[default]
    OneYear,
    TwoYears,
    Forever,
}

impl Keep {
    pub fn months(self) -> Option<i64> {
        match self {
            Self::ThreeMonths => Some(3),
            Self::OneYear => Some(12),
            Self::TwoYears => Some(24),
            Self::Forever => None,
        }
    }

    pub fn of_months(months: Option<i64>) -> Option<Self> {
        Some(match months {
            Some(3) => Self::ThreeMonths,
            Some(12) => Self::OneYear,
            Some(24) => Self::TwoYears,
            None => Self::Forever,
            Some(_) => return None,
        })
    }

    /// Whether it keeps less than `other`: changing to it removes plays.
    pub fn shorter_than(self, other: Keep) -> bool {
        match (self.months(), other.months()) {
            (Some(a), Some(b)) => a < b,
            (Some(_), None) => true,
            (None, _) => false,
        }
    }
}

/// A session's play, as History keeps it.
#[derive(Debug, Clone)]
pub(crate) struct Record {
    /// The play's id: its row in `history`.
    pub(crate) id: Uuid,
    /// When it first started, in ms since 1970.
    pub(crate) started: i64,
    /// How long it has played, in ms, to its last report.
    pub(crate) played_ms: i64,
    /// A session replacing this one carries the play on: this one writes
    /// nothing more.
    pub(crate) handed: bool,
    /// Something changed since it was last written.
    pub(crate) dirty: bool,
    /// It has played: History shows it. A session asked for and never
    /// played isn't a play.
    pub(crate) shown: bool,
    /// The session it was carried on from, which may still play (one
    /// kept while its replacement gets ready, a cast while it's sent
    /// again): the play goes back to it should this one end unplayed.
    pub(crate) from: Option<Uuid>,
    /// This session has played it, not only the one it came from.
    pub(crate) played_here: bool,
    /// The session it came from ended before this one played and wrote
    /// the play's end itself: this one writes it only once it plays.
    pub(crate) waits: bool,
    /// Its viewing's end was reached in it, whatever it went back to.
    pub(crate) finished: bool,
}

impl Record {
    pub(crate) fn new(id: Uuid, started: i64) -> Self {
        Self {
            id,
            started,
            played_ms: 0,
            handed: false,
            dirty: false,
            shown: false,
            from: None,
            played_here: false,
            waits: false,
            finished: false,
        }
    }

    /// Counts the time since the last report as played, if it was playing,
    /// up to [`GAP_COUNTED_AT_MOST`].
    pub(crate) fn note(&mut self, was: PlayState, since: Duration) {
        self.played_ms = self.played_at(was, since);
    }

    /// How long it has played, counting `since` the last report when it was
    /// playing.
    pub(crate) fn played_at(&self, state: PlayState, since: Duration) -> i64 {
        if state != PlayState::Playing {
            return self.played_ms;
        }
        let gap = context::ms(since.min(GAP_COUNTED_AT_MOST));
        self.played_ms.saturating_add(gap)
    }

    /// The play carried on from session `from` by one that replaces it:
    /// the same play, with what it played, written by that one from now on.
    pub(crate) fn carried(&self, from: Uuid, state: PlayState, since: Duration) -> Self {
        Self {
            id: self.id,
            started: self.started,
            played_ms: self.played_at(state, since),
            handed: false,
            dirty: true,
            shown: self.shown,
            from: Some(from),
            played_here: false,
            waits: self.waits,
            finished: self.finished,
        }
    }
}

/// What a play's row is written with: taken from its session.
#[derive(Debug, Clone)]
pub(crate) struct PlayRow {
    pub(crate) id: Uuid,
    pub(crate) profile: Uuid,
    pub(crate) work: Uuid,
    pub(crate) copy: Uuid,
    pub(crate) device: Uuid,
    pub(crate) method: &'static str,
    pub(crate) started: i64,
    pub(crate) played: i64,
    pub(crate) position: i64,
    pub(crate) duration: Option<i64>,
    pub(crate) finished: bool,
    pub(crate) ended: Option<i64>,
    pub(crate) updated: i64,
}

/// A play as History lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Play {
    pub id: Uuid,
    pub profile: Uuid,
    pub profile_name: String,
    /// When the profile's picture last changed; none without one.
    pub profile_picture: Option<i64>,
    pub work: Uuid,
    /// `movie`, `episode`…
    pub kind: String,
    pub title: String,
    pub year: Option<i64>,
    /// An episode's show.
    pub show: Option<(Uuid, String)>,
    /// An episode's season and number.
    pub season: Option<i64>,
    pub episode: Option<f64>,
    pub library: Option<(Uuid, String)>,
    pub device_name: String,
    pub device_kind: String,
    pub app: String,
    pub app_version: String,
    pub method: String,
    pub started: i64,
    /// `None` while it plays.
    pub ended: Option<i64>,
    pub played_ms: i64,
    pub position_ms: Option<i64>,
    pub duration_ms: Option<i64>,
    pub finished: bool,
}

/// What a shorter time would remove now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeptOut {
    /// How many plays, for the owner; none for another administrator.
    pub plays: Option<u64>,
    /// Whether any plays go; always, for another administrator, who isn't
    /// told.
    pub any: bool,
    /// Those that ended before this; none for forever.
    pub before: Option<i64>,
}

/// What History is filtered by: a profile, a library and a device (by its
/// name), each left out for all; and where the page starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryFilter {
    pub profile: Option<Uuid>,
    pub library: Option<Uuid>,
    pub device: Option<String>,
    /// The page after this play: its start and id.
    pub before: Option<(i64, Uuid)>,
    /// How many plays a page has: [`PAGE`] unless given.
    pub limit: Option<u32>,
}

/// A page of plays, newest first.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryPage {
    pub plays: Vec<Play>,
    /// Where the next page starts, if there's one.
    pub next: Option<(i64, Uuid)>,
}

/// What History's filters offer: what's in the history the viewer sees.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryChoices {
    pub profiles: Vec<(Uuid, String)>,
    pub libraries: Vec<(Uuid, String)>,
    pub devices: Vec<String>,
}

/// What pruning removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pruned {
    pub plays: u64,
    pub minutes: u64,
}

impl Playback {
    /// Says what the device `who` plays on is, as the app playing on it
    /// names it: History's rows of the profile's plays name it so. Written
    /// as each play is asked for, before it.
    pub async fn describe_device(&self, who: Who, about: &DeviceAbout) -> Result<(), db::DbError> {
        let now = self.wall_ms();
        let kind = about.kind.as_str();
        let (name, app, version) = (bounded(&about.name), bounded(&about.app), bounded(&about.version));
        let mut tx = self.db().write().await?;
        sqlx::query!(
            "INSERT INTO play_devices (profile_id, id, kind, name, app, app_version, seen)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (profile_id, id) DO UPDATE SET kind = excluded.kind, name = excluded.name, app = excluded.app,
                 app_version = excluded.app_version, seen = excluded.seen",
            who.profile,
            who.device,
            kind,
            name,
            app,
            version,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Writes a play's row: made the first time, with its device as named
    /// then and its copy's library; brought up to date after. A row made
    /// is updated by its id alone: a scan may have moved it to the work
    /// its own was merged into, or taken its copy away, while it played.
    pub(crate) async fn write_play(&self, row: &PlayRow) -> Result<(), db::DbError> {
        let finished = i64::from(row.finished);
        let mut tx = self.db().write().await?;
        let updated = sqlx::query!(
            r#"UPDATE history SET copy_id = COALESCE((SELECT id FROM copies WHERE id = ?2), copy_id),
                   played = MAX(played, ?3), position = ?4, finished = MAX(finished, ?5), method = ?6,
                   duration = ?7, ended = ?8, updated = ?9
               WHERE id = ?1"#,
            row.id,
            row.copy,
            row.played,
            row.position,
            finished,
            row.method,
            row.duration,
            row.ended,
            row.updated
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if updated == 0 {
            // Made only while its work is there; its copy, if that's
            // still there too.
            sqlx::query!(
                r#"INSERT INTO history (id, profile_id, work_id, copy_id, device, device_id, device_kind, app, app_version,
                                        library_id, started, played, position, finished, method, duration, ended, updated)
                   SELECT ?1, ?2, ?3, (SELECT id FROM copies WHERE id = ?4), IFNULL(d.name, ''), ?5,
                          IFNULL(d.kind, 'browser'), IFNULL(d.app, ''), IFNULL(d.app_version, ''),
                          (SELECT l.library_id FROM copy_parts p JOIN files f ON f.id = p.file_id
                             JOIN locations l ON l.id = f.location_id WHERE p.copy_id = ?4 ORDER BY p.position LIMIT 1),
                          ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13
                   FROM (SELECT 1) LEFT JOIN play_devices d ON d.profile_id = ?2 AND d.id = ?5
                   WHERE EXISTS (SELECT 1 FROM works WHERE id = ?3)"#,
                row.id,
                row.profile,
                row.work,
                row.copy,
                row.device,
                row.started,
                row.played,
                row.position,
                finished,
                row.method,
                row.duration,
                row.ended,
                row.updated
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Closes the plays a server left open when it stopped without ending
    /// them (sessions live in memory, so none is still playing at start):
    /// each ends when it was last written. How many.
    pub async fn close_open_plays(&self) -> Result<u64, db::DbError> {
        let mut tx = self.db().write().await?;
        let closed = sqlx::query!("UPDATE history SET ended = MAX(updated, started) WHERE ended IS NULL")
            .execute(&mut *tx)
            .await?
            .rows_affected();
        tx.commit().await?;
        Ok(closed)
    }

    /// A page of the plays `viewer` (a profile) sees, newest first,
    /// filtered: as many as the filter's limit, [`PAGE`] unless it says.
    pub async fn history(&self, viewer: Uuid, filter: &HistoryFilter) -> Result<HistoryPage, db::DbError> {
        let (before_at, before_id) = filter.before.map_or((None, None), |(at, id)| (Some(at), Some(id)));
        let page = filter.limit.unwrap_or(PAGE);
        let limit = i64::from(page) + 1;
        let now = self.wall_ms();
        let rows = sqlx::query!(
            r#"WITH me AS (
                   -- A provider's group makes a main profile an administrator
                   -- while its grant lasts (accounts.md#single-sign-on).
                   SELECT account_id,
                          CASE WHEN role != 1 AND main = 1 AND EXISTS (SELECT 1 FROM admin_grants g
                               WHERE g.account_id = profiles.account_id AND g.admin_until > ?8)
                          THEN 2 ELSE role END AS role
                   FROM profiles WHERE id = ?1)
               SELECT h.id AS "id!: Uuid", h.profile_id AS "profile!: Uuid", p.name AS profile_name,
                      (SELECT pp.updated FROM profile_pictures pp WHERE pp.profile_id = p.id) AS "profile_picture?: i64",
                      w.id AS "work!: Uuid", w.kind, w.title, w.year,
                      s.id AS "show_id?: Uuid", s.title AS "show_title?",
                      (SELECT n.season FROM episode_numbers n WHERE n.work_id = w.id ORDER BY n."order" = 'aired' DESC, n."order" LIMIT 1) AS "season?: i64",
                      (SELECT n.number FROM episode_numbers n WHERE n.work_id = w.id ORDER BY n."order" = 'aired' DESC, n."order" LIMIT 1) AS "episode?: f64",
                      b.id AS "library_id?: Uuid", b.name AS "library_name?",
                      h.device, h.device_kind, h.app, h.app_version, h.method, h.started, h.ended, h.played,
                      h.position, h.duration, h.finished AS "finished!: bool"
               FROM history h
               JOIN profiles p ON p.id = h.profile_id
               JOIN works w ON w.id = h.work_id
               LEFT JOIN works s ON w.kind = 'episode' AND s.id = w.root_id AND s.id != w.id
               LEFT JOIN libraries b ON b.id = h.library_id
               WHERE ((SELECT role FROM me) = 1 OR p.account_id = (SELECT account_id FROM me)
                      OR NOT (EXISTS (SELECT 1 FROM profiles q WHERE q.account_id = p.account_id AND q.role IN (1, 2))
                              OR EXISTS (SELECT 1 FROM admin_grants g WHERE g.account_id = p.account_id
                                         AND g.admin_until > ?8)))
                 AND (SELECT role FROM me) IN (1, 2)
                 AND (?2 IS NULL OR h.profile_id = ?2)
                 AND (?3 IS NULL OR h.library_id = ?3)
                 AND (?4 IS NULL OR h.device = ?4)
                 AND (?5 IS NULL OR h.started < ?5 OR (h.started = ?5 AND h.id < ?6))
               ORDER BY h.started DESC, h.id DESC
               LIMIT ?7"#,
            viewer,
            filter.profile,
            filter.library,
            filter.device,
            before_at,
            before_id,
            limit,
            now
        )
        .fetch_all(self.db().read())
        .await?;
        let mut plays: Vec<Play> = rows
            .into_iter()
            .map(|r| Play {
                id: r.id,
                profile: r.profile,
                profile_name: r.profile_name,
                profile_picture: r.profile_picture,
                work: r.work,
                kind: r.kind,
                title: r.title,
                year: r.year,
                show: r.show_id.zip(r.show_title),
                season: r.season,
                episode: r.episode,
                library: r.library_id.zip(r.library_name),
                device_name: r.device.unwrap_or_default(),
                device_kind: r.device_kind,
                app: r.app,
                app_version: r.app_version,
                method: r.method,
                started: r.started,
                ended: r.ended,
                played_ms: r.played,
                position_ms: r.position,
                duration_ms: r.duration,
                finished: r.finished,
            })
            .collect();
        let next = if plays.len() > page as usize {
            plays.truncate(page as usize);
            plays.last().map(|p| (p.started, p.id))
        } else {
            None
        };
        Ok(HistoryPage { plays, next })
    }

    /// What History's filters offer `viewer`: the profiles, libraries and
    /// devices in the plays it sees.
    pub async fn history_choices(&self, viewer: Uuid) -> Result<HistoryChoices, db::DbError> {
        let now = self.wall_ms();
        let rows = sqlx::query!(
            r#"WITH me AS (
                   -- A provider's group makes a main profile an administrator
                   -- while its grant lasts (accounts.md#single-sign-on).
                   SELECT account_id,
                          CASE WHEN role != 1 AND main = 1 AND EXISTS (SELECT 1 FROM admin_grants g
                               WHERE g.account_id = profiles.account_id AND g.admin_until > ?2)
                          THEN 2 ELSE role END AS role
                   FROM profiles WHERE id = ?1),
               seen AS (
                   SELECT h.profile_id, h.library_id, h.device FROM history h JOIN profiles p ON p.id = h.profile_id
                   WHERE (SELECT role FROM me) IN (1, 2)
                     AND ((SELECT role FROM me) = 1 OR p.account_id = (SELECT account_id FROM me)
                          OR NOT (EXISTS (SELECT 1 FROM profiles q WHERE q.account_id = p.account_id AND q.role IN (1, 2))
                              OR EXISTS (SELECT 1 FROM admin_grants g WHERE g.account_id = p.account_id
                                         AND g.admin_until > ?2))))
               SELECT 'profile' AS "what!: String", p.id AS "id?: Uuid", p.name AS "name!: String"
                 FROM profiles p WHERE p.id IN (SELECT profile_id FROM seen)
               UNION ALL
               SELECT 'library', b.id, b.name FROM libraries b WHERE b.id IN (SELECT library_id FROM seen)
               UNION ALL
               SELECT DISTINCT 'device', NULL, device FROM seen WHERE device IS NOT NULL AND device != ''"#,
            viewer,
            now
        )
        .fetch_all(self.db().read())
        .await?;
        let mut choices = HistoryChoices::default();
        for row in rows {
            match (row.what.as_str(), row.id) {
                ("profile", Some(id)) => choices.profiles.push((id, row.name)),
                ("library", Some(id)) => choices.libraries.push((id, row.name)),
                ("device", _) => choices.devices.push(row.name),
                _ => {}
            }
        }
        for list in [&mut choices.profiles, &mut choices.libraries] {
            list.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then(a.0.cmp(&b.0)));
        }
        choices.devices.sort_by_key(|d| d.to_lowercase());
        Ok(choices)
    }

    /// How long plays are kept.
    pub async fn history_kept(&self) -> Result<Keep, db::DbError> {
        history_kept(self.db()).await
    }

    /// Sets how long plays are kept. A shorter time has the pruning job
    /// queued to run within the hour.
    pub async fn set_history_kept(&self, keep: Keep, jobs: Option<&jobs::Jobs>) -> Result<(), db::DbError> {
        let was = self.history_kept().await?;
        let months = keep.months();
        let mut tx = self.db().write().await?;
        sqlx::query!(
            "INSERT INTO history_settings (id, keep_months) VALUES (1, ?1)
             ON CONFLICT (id) DO UPDATE SET keep_months = excluded.keep_months",
            months
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if keep.shorter_than(was)
            && let Some(jobs) = jobs
        {
            jobs.queue(PRUNE, "", Class::New, false).await?;
        }
        Ok(())
    }

    /// When plays end before which `keep` removes them, from now: `None`
    /// for Forever.
    pub fn history_cutoff(&self, keep: Keep) -> Option<i64> {
        history_cutoff(self.context(), keep)
    }

    /// What `keep` would remove now, for the question before shortening
    /// it: how many plays and whether any go, said only to the owner, who
    /// sees them all in History (another administrator is asked all the
    /// same, told nothing of plays History leaves out of theirs); and from
    /// before when.
    pub async fn plays_kept_out(&self, viewer: Uuid, keep: Keep) -> Result<KeptOut, db::DbError> {
        let Some(cutoff) = self.history_cutoff(keep) else { return Ok(KeptOut::default()) };
        // One statement, so the count and who's asking are of one moment;
        // the plays History shows, whose profiles are there.
        let row = sqlx::query!(
            r#"SELECT (SELECT COUNT(*) FROM history h JOIN profiles p ON p.id = h.profile_id
                       WHERE h.ended IS NOT NULL AND h.ended < ?1) AS "count!: i64",
                      (SELECT role FROM profiles WHERE id = ?2) AS "role?: i64""#,
            cutoff,
            viewer
        )
        .fetch_one(self.db().read())
        .await?;
        let count = u64::try_from(row.count).unwrap_or(0);
        if row.role != Some(1) {
            // Another administrator is always asked, and never told whether
            // any plays go: whether hidden accounts have old plays is theirs.
            return Ok(KeptOut { plays: None, any: true, before: Some(cutoff) });
        }
        Ok(KeptOut { plays: Some(count), any: count > 0, before: Some(cutoff) })
    }

    /// Removes plays older than the setting, and minute averages and
    /// devices' names older than 30 days. A play still going is never removed, nor anything else: a
    /// profile's watched marks, resume points and ratings are its own.
    pub async fn prune_history(&self) -> Result<Pruned, db::DbError> {
        let keep = self.history_kept().await?;
        let cutoff = self.history_cutoff(keep);
        let minutes_before = self.wall_ms() - context::ms(MINUTES_KEPT);
        let mut tx = self.db().write().await?;
        let plays = match cutoff {
            Some(cutoff) => sqlx::query!("DELETE FROM history WHERE ended IS NOT NULL AND ended < ?1", cutoff)
                .execute(&mut *tx)
                .await?
                .rows_affected(),
            None => 0,
        };
        let minutes = sqlx::query!("DELETE FROM server_minutes WHERE minute < ?1", minutes_before)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        // Devices not played on for as long: a play keeps its device's
        // name as it was, and a cast names a device of its own each time.
        sqlx::query!("DELETE FROM play_devices WHERE seen < ?1", minutes_before).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(Pruned { plays, minutes })
    }

    /// The pruning job's daily schedule, the first run a minute after start.
    pub fn prune_schedule() -> Schedule {
        Schedule {
            name: PRUNE.into(),
            every: PRUNE_EVERY,
            kind: PRUNE,
            subject: String::new(),
            class: Class::Upkeep,
            check: false,
        }
    }

    /// The pruning job's handler.
    pub fn prune_handler(&self) -> Arc<dyn Handler> {
        Arc::new(Prune(self.clone()))
    }
}

/// How long plays are kept, as Settings → Server → History says: for
/// what else writes plays (moving in from Plex brings none older).
pub async fn history_kept(db: &db::Db) -> Result<Keep, db::DbError> {
    let months =
        sqlx::query_scalar!("SELECT keep_months FROM history_settings WHERE id = 1").fetch_optional(db.read()).await?;
    Ok(match months {
        None => Keep::default(),
        Some(months) => Keep::of_months(months).unwrap_or_default(),
    })
}

/// When plays end before which `keep` removes them, from now: `None` for
/// Forever.
pub fn history_cutoff(context: &context::Context, keep: Keep) -> Option<i64> {
    let months = keep.months()?;
    let zone = context.zone();
    let now = context.now_ms();
    let today = zone.date_at(now);
    let then = today.checked_sub(context::jiff::Span::new().months(months)).unwrap_or(today);
    // As late in that day as it is now in this one.
    let into_day = now - zone.at(today, 0);
    Some(zone.at(then, 0) + into_day)
}

/// A name as kept: 200 characters at most, without control characters.
fn bounded(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(200).collect::<String>().trim().to_owned()
}

struct Prune(Playback);

impl Handler for Prune {
    fn kind(&self) -> &'static str {
        PRUNE
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let pruned = self.0.prune_history().await.map_err(|err| JobError::retry(err.to_string()))?;
            // Background work's runs, kept as long as the minutes.
            let runs = job.jobs().prune_runs().await.map_err(|err| JobError::retry(err.to_string()))?;
            job.done(pruned.plays);
            job.summary(format!(
                "Removed {}, {} and {}",
                jobs::counted(pruned.plays, "play", "plays"),
                jobs::counted(pruned.minutes, "minute of numbers", "minutes of numbers"),
                jobs::counted(runs, "run of background work", "runs of background work"),
            ));
            if pruned.plays > 0 || pruned.minutes > 0 {
                tracing::info!(
                    plays = pruned.plays,
                    minutes = pruned.minutes,
                    "pruned History and the dashboard's minutes"
                );
            }
            Ok(Done::Finished)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn played_time_counts_only_playing_and_caps_a_quiet_gap() {
        let mut record = Record::new(Uuid::nil(), 0);
        record.note(PlayState::Buffering, Duration::from_secs(5));
        assert_eq!(record.played_ms, 0);
        record.note(PlayState::Playing, Duration::from_secs(10));
        assert_eq!(record.played_ms, 10_000);
        record.note(PlayState::Paused, Duration::from_secs(600));
        assert_eq!(record.played_ms, 10_000);
        // A player that went quiet while playing counts 30 s at most.
        assert_eq!(record.played_at(PlayState::Playing, Duration::from_secs(90)), 40_000);
    }

    #[test]
    fn a_play_carried_on_keeps_its_id_start_and_time() {
        let mut record = Record::new(Uuid::from_u128(7), 1_000);
        record.played_ms = 60_000;
        let carried = record.carried(Uuid::from_u128(9), PlayState::Playing, Duration::from_secs(4));
        assert_eq!((carried.id, carried.started, carried.played_ms), (Uuid::from_u128(7), 1_000, 64_000));
        assert!(carried.dirty && !carried.handed);
    }

    #[test]
    fn keeping_less_is_shorter() {
        assert!(Keep::ThreeMonths.shorter_than(Keep::OneYear));
        assert!(Keep::TwoYears.shorter_than(Keep::Forever));
        assert!(!Keep::Forever.shorter_than(Keep::TwoYears));
        assert!(!Keep::OneYear.shorter_than(Keep::OneYear));
        assert_eq!(Keep::of_months(Some(12)), Some(Keep::OneYear));
        assert_eq!(Keep::of_months(Some(5)), None);
    }

    #[test]
    fn names_are_kept_short_and_without_controls() {
        assert_eq!(bounded(" Kitchen\u{7} TV "), "Kitchen TV");
        assert_eq!(bounded(&"x".repeat(500)).len(), 200);
    }
}
