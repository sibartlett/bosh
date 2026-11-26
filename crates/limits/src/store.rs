//! Where profiles' limits are kept (`profile_limits`), and what a profile's
//! request may see, worked out from them each time it's asked, so a change
//! applies at once, and a birthday's limit goes up on the first of its
//! month without anything having to run.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use context::Context;
use db::Db;
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::{Effective, Invalid, Limits, Month};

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

    /// This month, as limits read it.
    pub fn now(&self) -> Month {
        let since = self.context.clock().now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        Month::of_ms(i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
    }

    /// `profile`'s limits as set, if any were.
    pub async fn get(&self, profile: Uuid) -> Result<Option<Limits>, LimitsError> {
        let row = sqlx::query_scalar!("SELECT limits FROM profile_limits WHERE profile_id = ?1", profile)
            .fetch_optional(self.db.read())
            .await?;
        // Limits that can't be read are the tightest: nothing at all, so a
        // damaged row hides rather than shows.
        Ok(row.map(|json| serde_json::from_str(&json).unwrap_or_else(|_| nothing())))
    }

    /// `profile`'s limits: none if none were set.
    pub async fn of(&self, profile: Uuid) -> Result<Limits, LimitsError> {
        Ok(self.get(profile).await?.unwrap_or_default())
    }

    /// Sets `profile`'s limits, once they're checked.
    pub async fn set(&self, profile: Uuid, limits: Limits) -> Result<Limits, LimitsError> {
        let mut tx = self.db.write().await?;
        let limits = self.set_profile_limits(&mut tx, profile, limits).await?;
        tx.commit().await?;
        Ok(limits)
    }

    /// [`ProfileLimits::set`] within a transaction another part's change is
    /// in (an invitation accepted); the caller commits it.
    pub async fn set_profile_limits(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        profile: Uuid,
        limits: Limits,
    ) -> Result<Limits, LimitsError> {
        limits.check(self.now())?;
        let limits = limits.cleaned();
        let json = serde_json::to_string(&limits).unwrap_or_default();
        let now = self.context.clock().now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let now = i64::try_from(now.as_millis()).unwrap_or(i64::MAX);
        sqlx::query!(
            "INSERT INTO profile_limits (profile_id, limits, updated) VALUES (?1, ?2, ?3)
             ON CONFLICT (profile_id) DO UPDATE SET limits = excluded.limits, updated = excluded.updated",
            profile,
            json,
            now
        )
        .execute(&mut **tx)
        .await?;
        Ok(limits)
    }

    /// A new profile starts at its main profile's limits (none, for an
    /// administrator's): called as the accounts part makes it, in its
    /// transaction.
    pub async fn start_profile_in(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        profile: Uuid,
        main: MainProfile,
    ) -> Result<(), LimitsError> {
        if main.admin {
            sqlx::query!("DELETE FROM profile_limits WHERE profile_id = ?1", profile).execute(&mut **tx).await?;
            return Ok(());
        }
        let now = self.context.clock().now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let now = i64::try_from(now.as_millis()).unwrap_or(i64::MAX);
        sqlx::query!(
            "INSERT INTO profile_limits (profile_id, limits, updated)
             SELECT ?1, limits, ?3 FROM profile_limits WHERE profile_id = ?2
             ON CONFLICT (profile_id) DO UPDATE SET limits = excluded.limits, updated = excluded.updated",
            profile,
            main.id,
            now
        )
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    /// Forgets a profile's limits, as it's deleted.
    pub async fn forget_in(&self, tx: &mut Transaction<'static, Sqlite>, profile: Uuid) -> Result<(), LimitsError> {
        sqlx::query!("DELETE FROM profile_limits WHERE profile_id = ?1", profile).execute(&mut **tx).await?;
        Ok(())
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
        Ok(Effective::of(&own, ceiling.as_ref(), self.now()))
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

/// Limits that let nothing through: no library.
fn nothing() -> Limits {
    Limits { libraries: Some(Vec::new()), streams: 1, conversion: false, ..Limits::default() }
}
