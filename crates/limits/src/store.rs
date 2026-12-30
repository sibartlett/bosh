//! Where profiles' limits are kept (`profile_limits`), and what a profile's
//! request may see, worked out from them each time it's asked, so a change
//! applies at once, and a birthday's limit goes up on the first of its
//! month without anything having to run.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use context::Context;
use db::Db;
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::{Doing, Effective, Invalid, Limits, Month};

/// Why limits can't be read or written.
#[derive(Debug, thiserror::Error)]
pub enum LimitsError {
    #[error("the limits can't be used: {} ({})", .0.field, .0.why)]
    Invalid(Invalid),
    #[error("the database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("the database: {0}")]
    Open(#[from] db::DbError),
    #[error("the household can't be read: {0}")]
    Household(String),
}

impl LimitsError {
    /// Whether limits couldn't be kept because their profile was deleted
    /// meanwhile (`profile_limits` references `profiles`).
    pub fn is_profile_gone(&self) -> bool {
        matches!(self, Self::Db(sqlx::Error::Database(db)) if db.is_foreign_key_violation())
    }
}

impl From<Invalid> for LimitsError {
    fn from(invalid: Invalid) -> Self {
        Self::Invalid(invalid)
    }
}

/// An account's main profile, as the accounts part knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MainProfile {
    pub id: Uuid,
    /// An administrator's (or the owner's) main profile caps nothing.
    pub admin: bool,
}

/// Who's asking, as far as limits go: the profile, whether it's an
/// administrator's, and its account's main profile, when the accounts part
/// knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Who {
    pub profile: Uuid,
    pub admin: bool,
    pub main: Option<MainProfile>,
}

impl Who {
    /// The profile whose limits cap this one's: its account's main
    /// profile, unless it is the main profile or an administrator's.
    pub fn ceiling(&self) -> Option<Uuid> {
        self.main.filter(|m| m.id != self.profile && !m.admin).map(|m| m.id)
    }

    /// Whether it's its account's main profile.
    pub fn is_main(&self) -> bool {
        self.main.is_some_and(|m| m.id == self.profile)
    }
}

/// Profiles' limits. Cheap to clone.
#[derive(Clone)]
pub struct ProfileLimits {
    context: Context,
    db: Db,
}

impl ProfileLimits {
    pub fn new(context: Context, db: Db) -> Self {
        Self { context, db }
    }

    /// This month, as limits read it: in the server's time zone, so a
    /// birthday's limit goes up as its month begins at home.
    pub fn now(&self) -> Month {
        Month::now(&self.context)
    }

    /// `profile`'s limits as set, if any were.
    pub async fn get(&self, profile: Uuid) -> Result<Option<Limits>, LimitsError> {
        let row = sqlx::query_scalar!("SELECT limits FROM profile_limits WHERE profile_id = ?1", profile)
            .fetch_optional(self.db.read())
            .await?;
        Ok(row.as_deref().map(parse))
    }

    /// `profile`'s limits: none if none were set.
    pub async fn of(&self, profile: Uuid) -> Result<Limits, LimitsError> {
        Ok(self.get(profile).await?.unwrap_or_default())
    }

    /// Those of `profiles` whose limits allow downloads only on chosen
    /// devices, with those devices: one read for them all.
    pub async fn chosen_devices(&self, profiles: &[Uuid]) -> Result<HashMap<Uuid, Vec<Uuid>>, LimitsError> {
        let wanted = serde_json::Value::Array(
            profiles.iter().map(|id| serde_json::Value::String(id.simple().to_string())).collect(),
        )
        .to_string();
        let rows = sqlx::query!(
            r#"SELECT profile_id AS "id!: Uuid", limits FROM profile_limits
               WHERE profile_id IN (SELECT unhex(value) FROM json_each(?1))"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                let limits = parse(&r.limits);
                let devices = limits.download_devices.filter(|_| limits.downloads)?;
                Some((r.id, devices))
            })
            .collect())
    }

    /// Sets `profile`'s limits, once they're checked.
    pub async fn set(&self, profile: Uuid, limits: Limits) -> Result<Limits, LimitsError> {
        let mut tx = self.db.write().await?;
        let limits = self.set_profile_limits(&mut tx, profile, limits).await?;
        tx.commit().await?;
        Ok(limits)
    }

    /// [`ProfileLimits::set`] within the transaction another part's change
    /// is in (`conn`); the caller commits it.
    pub async fn set_profile_limits(
        &self,
        conn: &mut SqliteConnection,
        profile: Uuid,
        limits: Limits,
    ) -> Result<Limits, LimitsError> {
        limits.check(self.now())?;
        let limits = limits.cleaned();
        self.write_in(conn, profile, &limits).await?;
        Ok(limits)
    }

    /// Gives `profile`, the main profile of the account an invitation just
    /// made, the limits the invitation carried, in that change's
    /// transaction. Kept even where they don't pass [`Limits::check`] now
    /// (a rating since dropped from its country's list, more labels than a
    /// profile's limits name): accepting the invitation still works, and
    /// what's kept never sees more than asked, as a rating Bosh doesn't
    /// know holds the profile to works for all ages.
    pub async fn give_invitation_in(
        &self,
        conn: &mut SqliteConnection,
        profile: Uuid,
        limits: Limits,
    ) -> Result<(), LimitsError> {
        let limits = match limits.check_for_invitation(self.now()) {
            Ok(()) => limits.cleaned(),
            Err(invalid) => {
                tracing::warn!(%profile, "an invitation's limits are kept as they were made: {} ({})", invalid.field, invalid.why);
                limits.kept()
            }
        };
        self.write_in(conn, profile, &limits).await
    }

    async fn write_in(&self, conn: &mut SqliteConnection, profile: Uuid, limits: &Limits) -> Result<(), LimitsError> {
        let json = serde_json::to_string(limits).unwrap_or_default();
        let now = self.context.now_ms();
        sqlx::query!(
            "INSERT INTO profile_limits (profile_id, limits, updated) VALUES (?1, ?2, ?3)
             ON CONFLICT (profile_id) DO UPDATE SET limits = excluded.limits, updated = excluded.updated",
            profile,
            json,
            now
        )
        .execute(&mut *conn)
        .await?;
        Ok(())
    }

    /// `profile`'s PIN was removed, in that transaction (`conn`): its
    /// offline limit goes, unless an age limit still holds it back
    /// (accounts.md#limits).
    pub async fn pin_removed_in(&self, conn: &mut SqliteConnection, profile: Uuid) -> Result<(), LimitsError> {
        let now = self.context.now_ms();
        sqlx::query!(
            "UPDATE profile_limits SET limits = json_set(limits, '$.offline_days', json('null')), updated = ?2
             WHERE profile_id = ?1 AND json_type(limits, '$.age') IS NOT 'object'
               AND json_type(limits, '$.offline_days') = 'integer'",
            profile,
            now
        )
        .execute(&mut *conn)
        .await?;
        Ok(())
    }

    /// A new profile starts at its main profile's limits (none, for an
    /// administrator's), but with a new profile's download permissions
    /// whatever the main profile's: it downloads on any device, and
    /// neither sends downloads nor manages them; and it doesn't request
    /// until an administrator lets it (accounts.md#limits).
    /// Called as the accounts part makes it, in its transaction (`conn`).
    /// A profile's limits go with it, as its row does (`ON DELETE CASCADE`).
    pub async fn start_profile_in(
        &self,
        conn: &mut SqliteConnection,
        profile: Uuid,
        main: MainProfile,
    ) -> Result<(), LimitsError> {
        if main.admin {
            sqlx::query!("DELETE FROM profile_limits WHERE profile_id = ?1", profile).execute(&mut *conn).await?;
            return Ok(());
        }
        let now = self.context.now_ms();
        sqlx::query!(
            "INSERT INTO profile_limits (profile_id, limits, updated)
             SELECT ?1, json_set(limits, '$.downloads', json('true'), '$.download_devices', json('null'),
                                 '$.send_downloads', json('false'), '$.manage_downloads', json('false'),
                                 '$.wanting', json('false')), ?3
             FROM profile_limits WHERE profile_id = ?2
             ON CONFLICT (profile_id) DO UPDATE SET limits = excluded.limits, updated = excluded.updated",
            profile,
            main.id,
            now
        )
        .execute(&mut *conn)
        .await?;
        Ok(())
    }

    /// What `who` sees and may do now: everything for an administrator;
    /// otherwise its own limits within its main profile's.
    pub async fn seeing_and_doing(&self, who: Who) -> Result<(Effective, Doing), LimitsError> {
        if who.admin {
            return Ok((Effective::none(), Doing::everything()));
        }
        let own = self.of(who.profile).await?;
        let ceiling = match who.ceiling() {
            Some(main) => Some(self.of(main).await?),
            None => None,
        };
        let (effective, doing) = (Effective::of(&own, ceiling.as_ref(), self.now()), Doing::of(&own, ceiling.as_ref()));
        Ok(if who.is_main() { (effective.as_main(&own), doing.as_main(&own)) } else { (effective, doing) })
    }

    /// What applies to `who` now: nothing for an administrator; otherwise
    /// its own limits within its main profile's.
    pub async fn effective(&self, who: Who) -> Result<Effective, LimitsError> {
        if who.admin {
            return Ok(Effective::none());
        }
        let own = self.of(who.profile).await?;
        let ceiling = match who.ceiling() {
            Some(main) => Some(self.of(main).await?),
            None => None,
        };
        let effective = Effective::of(&own, ceiling.as_ref(), self.now());
        Ok(if who.is_main() { effective.as_main(&own) } else { effective })
    }
}

/// Who a profile is in its household: the accounts part's answer.
pub trait Household: Send + Sync + 'static {
    /// `profile`'s role and its account's main profile; `None` if there's
    /// no such profile.
    fn who<'a>(&'a self, profile: Uuid) -> Pin<Box<dyn Future<Output = Result<Option<Who>, String>> + Send + 'a>>;
}

/// No household: each profile its own, with no main profile over it.
pub struct NoHousehold;

impl Household for NoHousehold {
    fn who<'a>(&'a self, _: Uuid) -> Pin<Box<dyn Future<Output = Result<Option<Who>, String>> + Send + 'a>> {
        Box::pin(std::future::ready(Ok(None)))
    }
}

/// What applies to a profile, from its limits and its household: what the
/// API, the Jellyfin-compatible API, playback and casting ask. Cheap to
/// clone.
#[derive(Clone)]
pub struct Seer {
    limits: ProfileLimits,
    household: Arc<dyn Household>,
}

impl Seer {
    pub fn new(limits: ProfileLimits, household: Arc<dyn Household>) -> Self {
        Self { limits, household }
    }

    pub fn limits(&self) -> &ProfileLimits {
        &self.limits
    }

    /// `profile` in its household; a profile the household doesn't know
    /// is its own, with no main profile and no role.
    pub async fn who(&self, profile: Uuid) -> Result<Who, LimitsError> {
        Ok(self.household.who(profile).await.map_err(LimitsError::Household)?.unwrap_or(Who {
            profile,
            admin: false,
            main: None,
        }))
    }

    /// Whether viewing limits prevent changes shared by the household.
    /// Even a limit with no effect on today's catalog counts.
    pub async fn limits_seeing(&self, profile: Uuid) -> Result<bool, LimitsError> {
        let Some(who) = self.household.who(profile).await.map_err(LimitsError::Household)? else {
            return Ok(true);
        };
        if who.admin {
            return Ok(false);
        }
        if self.limits.of(profile).await?.limits_seeing() {
            return Ok(true);
        }
        match who.ceiling() {
            Some(main) => Ok(self.limits.of(main).await?.limits_seeing()),
            None => Ok(false),
        }
    }

    /// What applies to `profile` now; nothing for an administrator's
    /// (`admin`, as the request's sign-in says, or as the household does).
    pub async fn effective(&self, profile: Uuid, admin: bool) -> Result<Effective, LimitsError> {
        if admin {
            return Ok(Effective::none());
        }
        let who = self.who(profile).await?;
        self.limits.effective(who).await
    }
}

impl Seer {
    /// [`ProfileLimits::start_profile_in`] for `to`, a profile just added
    /// to the account whose main profile is `from`.
    pub async fn start_profile_in(&self, conn: &mut SqliteConnection, from: Uuid, to: Uuid) -> Result<(), LimitsError> {
        let main = self.who(from).await?;
        self.limits.start_profile_in(conn, to, MainProfile { id: from, admin: main.admin }).await
    }

    /// Whether `to` may see or do something `from` may not: another
    /// library, a work past `from`'s age limit or with a label `from`
    /// hides, Live TV, downloads, more streams, conversion
    /// (accounts.md#switching-profile). Each as its limits apply now, its
    /// main profile's included; roles are the household's to compare.
    /// `true` when it can't be told.
    pub async fn sees_more(&self, from: Uuid, to: Uuid) -> bool {
        let both = async {
            let from = self.limits.seeing_and_doing(self.who(from).await?).await?;
            let to = self.limits.seeing_and_doing(self.who(to).await?).await?;
            Ok::<_, LimitsError>((from, to))
        };
        match both.await {
            Ok(((from_sees, from_does), (to_sees, to_does))) => {
                !to_sees.access.within(&from_sees.access) || to_does.more_than(&from_does)
            }
            Err(err) => {
                tracing::warn!("whether a profile sees more than another can't be told: {err}");
                true
            }
        }
    }
}

/// Limits as kept. Limits that can't be read are the tightest: nothing
/// at all, so a damaged row hides rather than shows.
fn parse(json: &str) -> Limits {
    serde_json::from_str(json).unwrap_or_else(|_| nothing())
}

/// Limits that let nothing through: no library.
fn nothing() -> Limits {
    Limits { libraries: Some(Vec::new()), streams: 1, conversion: false, ..Limits::default() }
}

#[cfg(test)]
mod zone_tests {
    use std::sync::Arc;

    use context::{ManualClock, SeededRandom, Zone};

    use super::*;

    #[tokio::test]
    async fn this_month_is_read_in_the_servers_time_zone() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("bosh.db")).await.unwrap();
        // 2026-11-30T20:00:00Z: still November in London, December in Tokyo.
        let clock = ManualClock::at_unix_secs(1_796_068_800);
        let context = Context::new(Arc::new(clock), Arc::new(SeededRandom::new(1)));
        let limits = ProfileLimits::new(context.clone(), db);
        assert_eq!(limits.now(), Month { year: 2026, month: 11 });
        context.set_zone(Zone::named("Asia/Tokyo").unwrap());
        assert_eq!(limits.now(), Month { year: 2026, month: 12 });
    }
}
