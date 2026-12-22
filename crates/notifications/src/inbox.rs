//! A profile's history and choices. Incoming events survive a restart.
//! A delivery belongs to one story and subscription, never to the next
//! browser to subscribe in its place.

use context::Zone;
use db::{Db, DbError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;
use uuid::Uuid;

pub const DAY: i64 = 86_400_000;
pub const WINDOW: i64 = 600_000;
pub const ROUTINE: &[&str] = &["scan_problems", "invitation_used"];

/// A My List event whose request tells of it instead (`notification_inbox`).
/// Never shown or sent, but kept: the request's notice then tells of the
/// episodes the show came with, as the list's would have.
pub const SUPERSEDED: &str = "superseded";

pub fn work_kind(kind: &str) -> bool {
    matches!(kind, "list_available" | "requests" | "new_episodes" | SUPERSEDED)
}

const PERSONAL: &[&str] = &["new_episodes", "list_available", "requests", "download_ready"];
const ADMIN: &[&str] = &[
    "away_unreachable",
    "backup_failed",
    "disk_low",
    "location_offline",
    "scan_problems",
    "move_finished",
    "connection_unhealthy",
    "transcoder_down",
    "new_administrator",
    "invitation_used",
    "account_attacked",
    "update_available",
];

#[derive(Clone, Copy, Default, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Channels {
    pub bosh: bool,
    pub push: bool,
    #[serde(default)]
    pub email: bool,
    #[serde(default)]
    pub ntfy: bool,
    #[serde(default)]
    pub discord: bool,
}

impl Channels {
    pub fn enabled(self, name: &str) -> bool {
        match name {
            "bosh" => self.bosh,
            "push" => self.push,
            "ntfy" => self.ntfy,
            "discord" => self.discord,
            "email" => self.email,
            _ => false,
        }
    }
    pub fn defaults(kind: &str) -> Self {
        Self {
            bosh: true,
            push: true,
            email: matches!(
                kind,
                "security" | "test" | "backup_failed" | "disk_low" | "transcoder_down" | "connection_unhealthy"
            ),
            ntfy: kind == "test",
            discord: kind == "test",
        }
    }
}

#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct QuietHours {
    /// Minutes after local midnight.
    pub from: u32,
    pub until: u32,
}

#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub kinds: BTreeMap<String, Channels>,
    pub quiet: Option<QuietHours>,
    /// Minutes after local midnight.
    pub summary_at: u32,
    /// An IANA name. Without one, follow the server.
    pub time_zone: Option<String>,
}

pub struct Recipient {
    pub main: bool,
    pub admin: bool,
    pub disabled: bool,
    pub preferences: Preferences,
}

impl Recipient {
    pub fn may_send(&self, story: &Story, service: &str) -> bool {
        if (self.disabled && !(service == "email" && story.kind == "security")) || !self.allows(&story.kind) {
            return false;
        }
        if story.kind == "summary" {
            return ROUTINE
                .iter()
                .filter(|k| **k == story.detail || story.detail == "both")
                .all(|k| self.preferences.channels(k).enabled(service));
        }
        self.preferences.channels(&story.kind).enabled(service)
    }

    pub fn allows(&self, kind: &str) -> bool {
        match kind {
            "security" => self.main,
            "test" => true,
            "summary" => self.admin,
            _ => self.preferences.kinds.contains_key(kind),
        }
    }
}

impl Preferences {
    pub fn valid(&self, current: &Self) -> bool {
        self.kinds.keys().eq(current.kinds.keys())
            && self.kinds.iter().all(|(k, v)| v.bosh || !matches!(k.as_str(), "backup_failed" | "disk_low"))
            && self.summary_at < 1440
            && self.quiet.as_ref().is_none_or(|q| q.from < 1440 && q.until < 1440 && q.from != q.until)
            && self.time_zone.as_ref().is_none_or(|z| Zone::named(z).is_some())
    }
    pub fn channels(&self, kind: &str) -> Channels {
        self.kinds.get(kind).copied().unwrap_or(Channels::defaults(kind))
    }
    pub fn zone(&self, server: Zone) -> Zone {
        self.time_zone.as_deref().and_then(Zone::named).unwrap_or(server)
    }
    pub fn quiet(&self, now: i64, server: Zone) -> bool {
        let Some(q) = &self.quiet else { return false };
        let zone = self.zone(server);
        let day = zone.date_at(now);
        let after = now >= zone.at(day, q.from);
        let before = now < zone.at(day, q.until);
        if q.from < q.until { after && before } else { after || before }
    }
    pub fn summary_due(&self, since: i64, now: i64, server: Zone) -> bool {
        let zone = self.zone(server);
        let day = zone.day_at(now);
        let today = zone.at(zone.date_at(now), self.summary_at);
        since <= if now >= today { today } else { zone.at(context::time::date_of(day - 1), self.summary_at) }
    }
}

pub async fn recipient(db: &Db, profile: Uuid) -> Result<Option<Recipient>, DbError> {
    let row=sqlx::query!(
        r#"SELECT p.main AS "main!: bool",p.role,a.disabled AS "disabled!: bool",s.choices AS "choices?"
        FROM profiles p JOIN accounts a ON a.id=p.account_id LEFT JOIN notification_settings s ON s.profile=p.id WHERE p.id=?1"#,
        profile
    ).fetch_optional(db.read()).await?;
    let Some(row) = row else { return Ok(None) };
    let admin = row.main && matches!(row.role, 1 | 2);
    let mut preferences = row
        .choices
        .and_then(|s| serde_json::from_str::<Preferences>(&s).ok())
        .unwrap_or(Preferences { kinds: BTreeMap::new(), quiet: None, summary_at: 540, time_zone: None });
    preferences.kinds.retain(|k, _| PERSONAL.contains(&k.as_str()) || admin && ADMIN.contains(&k.as_str()));
    for &kind in PERSONAL.iter().chain(ADMIN.iter().filter(|_| admin)) {
        preferences.kinds.entry(kind.to_owned()).or_insert(Channels::defaults(kind));
    }
    Ok(Some(Recipient { main: row.main, admin, disabled: row.disabled, preferences }))
}

pub async fn save(db: &Db, profile: Uuid, settings: &Preferences) -> Result<(), DbError> {
    let choices = serde_json::to_string(settings).map_err(|e| sqlx::Error::Encode(Box::new(e)))?;
    let mut tx = db.write().await?;
    sqlx::query!(
        "INSERT INTO notification_settings(profile,choices) VALUES(?1,?2)
        ON CONFLICT(profile) DO UPDATE SET choices=excluded.choices",
        profile,
        choices
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

#[derive(Clone)]
pub struct Story {
    pub id: i64,
    pub kind: String,
    pub subject: Option<Uuid>,
    pub detail: String,
    pub created: i64,
    pub amount: i64,
    pub seen: bool,
    /// One bit for each failed channel, with the original push flag first.
    pub failed: i64,
}
impl Story {
    pub fn work(&self) -> Option<Uuid> {
        self.subject.filter(|_| work_kind(&self.kind))
    }
}

pub async fn history(db: &Db, profile: Uuid, now: i64) -> Result<Vec<Story>, DbError> {
    let earliest = now - 30 * DAY;
    Ok(sqlx::query_as!(
        Story,
        r#"SELECT id AS "id!",kind,subject AS "subject?: Uuid",detail,created,amount,
               seen AS "seen!: bool",failed AS "failed!: i64"
        FROM notifications WHERE profile=?1 AND created>?2 AND bell ORDER BY created DESC,id DESC LIMIT 500"#,
        profile,
        earliest
    )
    .fetch_all(db.read())
    .await?)
}

pub async fn mark(db: &Db, profile: Uuid, ids: &[i64], read: bool) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    let ids = serde_json::to_string(ids).map_err(|e| sqlx::Error::Encode(Box::new(e)))?;
    sqlx::query!(
        "UPDATE notifications SET seen=?3 WHERE profile=?1 AND id IN (SELECT value FROM json_each(?2))",
        profile,
        ids,
        read
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Reserve one send, counting a fan-out to all browsers once. Tests
/// use a separate budget even when only the bell is connected.
pub async fn reserve(db: &Db, profile: Uuid, now: i64, test: bool) -> Result<bool, DbError> {
    let mut tx = db.write().await?;
    let since = now - if test { WINDOW } else { 3_600_000 };
    let counts = sqlx::query!(
        r#"SELECT count(*) AS "total!: i64", count(*) FILTER (WHERE profile=?1) AS "own!: i64"
        FROM notification_sends WHERE sent>?2 AND test=?3"#,
        profile,
        since,
        test
    )
    .fetch_one(&mut *tx)
    .await?;
    let exhausted = if test { counts.total >= 30 || counts.own >= 5 } else { counts.own >= 20 };
    if exhausted {
        return Ok(false);
    }
    sqlx::query!("INSERT INTO notification_sends VALUES(?1,?2,?3)", profile, now, test).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(true)
}

/// Gives back what [`reserve`] took at `now` for a real story that a limit
/// kept back on every channel.
pub async fn give_back(db: &Db, profile: Uuid, now: i64) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!(
        "DELETE FROM notification_sends WHERE rowid=
         (SELECT rowid FROM notification_sends WHERE profile=?1 AND sent=?2 AND test=0 LIMIT 1)",
        profile,
        now
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Whether a file or folder has a problem now: those of a share that slept
/// for a minute have gone by the daily summary.
pub async fn scan_problems(db: &Db) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM files WHERE missing_since IS NULL AND (probe_error IS NOT NULL OR probe_tries > 0))
               OR EXISTS (SELECT 1 FROM locations WHERE json_array_length(unreadable) > 0) AS "any!: bool""#
    )
    .fetch_one(db.read())
    .await?)
}

/// Whether the profile was told that a show in its list is here to watch,
/// by the list's notice or by its request's, no more than [`WINDOW`] before
/// `from`, when the first of some new episodes came: that tells of them too.
pub async fn told_available(db: &Db, profile: Uuid, show: Uuid, from: i64) -> Result<bool, DbError> {
    let from = from - WINDOW;
    Ok(sqlx::query_scalar!(
        r#"SELECT coalesce(max(kind='list_available') OR max(kind='superseded') AND max(kind='requests'),0) AS "told!: bool"
           FROM notifications WHERE profile=?1 AND subject=?2 AND changed>=?3"#,
        profile,
        show,
        from
    )
    .fetch_one(db.read())
    .await?)
}

pub struct Incoming {
    pub seq: i64,
    pub profile: Uuid,
    pub kind: String,
    pub subject: Option<Uuid>,
    pub detail: String,
    /// When the first of its events came, and the last for new episodes.
    pub first: i64,
    pub since: i64,
    pub amount: i64,
    /// Waiting for a daily summary when the backup this server was restored
    /// from was made: what's older than the restore is no news.
    pub restored: bool,
}

/// New episodes last: whether their show was told of as here is known by then.
pub async fn pending(db: &Db, now: i64) -> Result<Vec<Incoming>, DbError> {
    // Give events from parts without a timestamp the worker's clock once.
    let mut tx = db.write().await?;
    sqlx::query!("UPDATE notification_events SET since=?1 WHERE since IS NULL", now).execute(&mut *tx).await?;
    let earliest = now - 30 * DAY;
    sqlx::query!("DELETE FROM notifications WHERE created<=?1", earliest).execute(&mut *tx).await?;
    let expired = now - 3_600_000;
    sqlx::query!("DELETE FROM notification_sends WHERE sent<=?1", expired).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(sqlx::query_as!(
        Incoming,
        r#"SELECT max(seq) AS "seq!",profile AS "profile!: Uuid",category AS "kind!: String",
        subject AS "subject?: Uuid",
        CASE WHEN category='new_episodes' THEN json_group_array(json(detail)) FILTER (WHERE category='new_episodes')
             ELSE detail END AS "detail!: String",min(since) AS "first!: i64",
        CASE WHEN category='new_episodes' THEN max(since) ELSE min(since) END AS "since!: i64",count(*) AS "amount!: i64",
        category IN ('scan_problems','invitation_used')
            AND since<=coalesce((SELECT max(made) FROM restored_backups),-1) AS "restored!: bool"
        FROM notification_inbox WHERE since IS NOT NULL GROUP BY profile,category,subject,"restored!: bool",
        CASE WHEN category<>'new_episodes' THEN detail END,
        CASE WHEN kind='security' THEN seq ELSE 0 END ORDER BY category='new_episodes',seq"#
    )
    .fetch_all(db.read())
    .await?)
}

impl Incoming {
    /// Consumed with nothing said, to a shared destination either.
    pub async fn discard(&self, db: &Db) -> Result<(), DbError> {
        let mut tx = db.write().await?;
        self.take(&mut tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Told by another story, or about to be: kept where no one sees it, so what
    /// asks whether these were told finds that they were.
    pub async fn told_already(&self, db: &Db, now: i64) -> Result<(), DbError> {
        let mut tx = db.write().await?;
        if self.take(&mut tx).await? {
            self.store(&mut tx, now, Channels::default(), None, false).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Whether its events were still there to take.
    async fn take(&self, tx: &mut sqlx::SqliteConnection) -> Result<bool, DbError> {
        let Self { seq, profile, kind, subject, detail, .. } = self;
        let removed = sqlx::query!(
            "DELETE FROM notification_events WHERE seq IN (
              SELECT seq FROM notification_inbox WHERE profile=?1 AND category=?2
              AND subject IS ?3 AND (category='new_episodes' OR detail=?4) AND seq<=?5 AND (kind<>'security' OR seq=?5) AND since IS NOT NULL)",
            profile,
            kind,
            subject,
            detail,
            seq
        )
        .execute(tx)
        .await?;
        Ok(removed.rows_affected() > 0)
    }

    /// A disabled kind is consumed too. Later changes to preferences
    /// apply to future events only. What a restore brought back goes to
    /// Bosh's own list alone.
    pub async fn record(&self, db: &Db, now: i64, channels: Channels) -> Result<bool, DbError> {
        let channels = if self.restored { Channels { bosh: channels.bosh, ..Channels::default() } } else { channels };
        let mut tx = db.write().await?;
        let Self { seq, profile, kind, .. } = self;
        if *seq != 0 && !self.take(&mut tx).await? {
            return Ok(false);
        }
        let shared = !self.restored
            && ADMIN.contains(&kind.as_str())
            && sqlx::query_scalar!(r#"SELECT id AS "id!: Uuid" FROM notification_admins ORDER BY id LIMIT 1"#)
                .fetch_optional(&mut *tx)
                .await?
                == Some(*profile);
        if ROUTINE.contains(&kind.as_str()) {
            for channel in ["bosh", "push", "email", "ntfy", "discord", "shared"] {
                if channels.enabled(channel) || (channel == "shared" && shared) {
                    self.store(&mut tx, now, channels, Some(channel), channel == "shared").await?;
                }
            }
        } else if shared || channels.bosh || channels.push || channels.email || channels.ntfy || channels.discord {
            self.store(&mut tx, now, channels, None, shared).await?;
        }
        if channels.bosh {
            sqlx::query!(
                "DELETE FROM notifications WHERE id IN (SELECT id FROM notifications WHERE profile=?1 AND bell
            ORDER BY created DESC,id DESC LIMIT -1 OFFSET 500)",
                profile
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(channels.bosh)
    }

    async fn store(
        &self,
        tx: &mut sqlx::SqliteConnection,
        now: i64,
        channels: Channels,
        channel: Option<&str>,
        shared: bool,
    ) -> Result<(), DbError> {
        let bell = channels.bosh && channel.is_none_or(|c| c == "bosh");
        let Self { profile, kind, subject, detail, since, amount, .. } = self;
        // Previous library ids only matter when checking a new arrival.
        let detail = if matches!(kind.as_str(), "list_available" | SUPERSEDED) { "" } else { detail.as_str() };
        let routine = ROUTINE.contains(&kind.as_str());
        let urgent = kind == "security"
            || kind == "test"
            || matches!(kind.as_str(), "backup_failed" | "disk_low") && now - since >= 2 * DAY;
        let group = if routine { "summary" } else { kind.as_str() };
        let boundary = now - WINDOW;
        let previous = if matches!(group, "security" | "test") {
            None
        } else {
            sqlx::query!(
                r#"SELECT id AS "id!",amount,detail FROM notifications WHERE profile=?1 AND kind=?2 AND subject IS ?3
                AND (detail=?4 OR ?2='summary') AND changed>?5
                AND channel IS ?6 ORDER BY id DESC LIMIT 1"#,
                profile,
                group,
                subject,
                detail,
                boundary,
                channel
            )
            .fetch_optional(&mut *tx)
            .await?
        };
        let amount = if matches!(group, "list_available" | "requests") {
            1
        } else {
            previous.as_ref().map_or(0, |old| old.amount) + amount
        };
        let new_story = previous.is_none();
        let id = if let Some(old) = previous {
            let combined = if routine && old.detail != *kind { "both" } else { &old.detail };
            sqlx::query!(
                "UPDATE notifications SET changed=?2,amount=?3,detail=?4,seen=0,bell=bell OR ?5 WHERE id=?1",
                old.id,
                now,
                amount,
                combined,
                bell
            )
            .execute(&mut *tx)
            .await?;
            old.id
        } else {
            let detail = if routine { kind } else { detail };
            sqlx::query!(
                "INSERT INTO notifications(profile,kind,subject,detail,created,changed,amount,bell,urgent,channel)
                VALUES(?1,?2,?3,?4,?5,?5,?6,?7,?8,?9)",
                profile,
                group,
                subject,
                detail,
                now,
                amount,
                bell,
                urgent,
                channel
            )
            .execute(&mut *tx)
            .await?
            .last_insert_rowid()
        };
        let external = match channel {
            None => channels.email || channels.ntfy || channels.discord,
            Some(name) => matches!(name, "email" | "ntfy" | "discord"),
        };
        if new_story && (shared || external) {
            sqlx::query!(
                "INSERT INTO notification_outbox(story,service,shared,due)
        SELECT ?1,service,profile IS NULL,?3 FROM notification_routes
        WHERE (profile IS NULL AND ?4 OR profile=?2 AND (?5 IS NULL OR ?5=service)
        AND CASE service WHEN 'email' THEN ?6 WHEN 'ntfy' THEN ?7 WHEN 'discord' THEN ?8 END)
        AND (?9!='security' OR service='email')",
                id,
                profile,
                now,
                shared,
                channel,
                channels.email,
                channels.ntfy,
                channels.discord,
                kind
            )
            .execute(&mut *tx)
            .await?;
        }
        if new_story && channel.is_none_or(|c| c == "push") && channels.push && kind != "download_ready" {
            sqlx::query!(
                "INSERT OR IGNORE INTO notification_push(story,profile,device,due)
                SELECT ?1,profile_id,device_id,?3 FROM push_subscriptions WHERE profile_id=?2",
                id,
                profile,
                now
            )
            .execute(&mut *tx)
            .await?;
        }
        Ok(())
    }
}
