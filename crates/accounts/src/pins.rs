//! PINs and switching profile ([accounts.md](../../../specs/accounts.md#pins),
//! [switching profile](../../../specs/accounts.md#switching-profile)).
//!
//! A PIN is set only by its own profile or its account's main profile, and
//! the main profile is never asked for one, so a PIN on a child's profile
//! can't lock a parent out. An administrator may remove one. Switching asks
//! for the PIN only to a profile that sees or does more than the one
//! switching from.

use uuid::Uuid;

use crate::household::{Profile, Reach};
use crate::{Accounts, AccountsError, Forbid, Me, Refused, SessionViewer};

/// Wrong PINs for a profile allowed in 15 minutes.
pub const WRONG_PINS: usize = 5;
/// Wrong PINs in a row after which the PIN stops working until it's set
/// again.
pub const WRONG_IN_A_ROW: i64 = 100;

/// A PIN: 4 to 6 digits.
fn check_pin(pin: &str) -> Result<(), AccountsError> {
    if (4..=6).contains(&pin.len()) && pin.bytes().all(|b| b.is_ascii_digit()) {
        Ok(())
    } else {
        Err(AccountsError::Invalid { field: "pin", why: Refused::Pin })
    }
}

impl Accounts {
    /// Sets or changes a profile's PIN: by the profile itself or its
    /// account's main profile.
    pub async fn set_pin(&self, viewer: &SessionViewer, id: Uuid, pin: &str) -> Result<(), AccountsError> {
        let (_, reach) = self.reached(viewer, id).await?;
        if reach == Reach::Administrator {
            return Err(AccountsError::Forbidden(Forbid::PinNotYours));
        }
        check_pin(pin)?;
        let hash = self.inner.passwords.hash(pin, self.random()).await?;
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("UPDATE profiles SET pin_hash = ?2, pin_wrong = 0 WHERE id = ?1", id, hash)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.attempts().pins.forget(&id);
        Ok(())
    }

    /// Removes a profile's PIN: by the profile itself, its account's main
    /// profile, or an administrator.
    pub async fn remove_pin(&self, viewer: &SessionViewer, id: Uuid) -> Result<(), AccountsError> {
        self.reached_to_change(viewer, id).await?;
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("UPDATE profiles SET pin_hash = NULL, pin_wrong = 0 WHERE id = ?1", id).execute(&mut *tx).await?;
        tx.commit().await?;
        self.attempts().pins.forget(&id);
        Ok(())
    }

    /// Whether switching from `viewer`'s profile to `to`, of the same
    /// account, asks for `to`'s PIN: never from the main profile, never to
    /// a profile without one; always to the main profile; else when `to`
    /// sees or does more.
    pub(crate) async fn asks_pin(&self, viewer: &SessionViewer, to: &Profile) -> Result<bool, AccountsError> {
        if to.id == viewer.profile || viewer.main || !to.has_pin {
            return Ok(false);
        }
        // The main profile looks after the others (their PINs, sessions and
        // profiles): it always does more than they do.
        if to.main || (to.role.is_admin() && !viewer.role.is_admin()) {
            return Ok(true);
        }
        let mut conn = self.inner.db.read().acquire().await?;
        Ok(self.limits().sees_more(&mut conn, viewer.profile, to.id).await?)
    }

    /// Switches `viewer`'s session to `to`, another profile of its account,
    /// with `to`'s PIN where the switch asks for it. Administration
    /// confirmed in the session ends.
    pub async fn switch_profile(
        &self,
        viewer: &SessionViewer,
        to: Uuid,
        pin: Option<&str>,
    ) -> Result<Me, AccountsError> {
        let target =
            self.profile_row(to).await?.filter(|p| p.account == viewer.account).ok_or(AccountsError::NotFound)?;
        if to == viewer.profile {
            // Already on it: nothing switches, nor ends.
            return self.me(viewer.account, to).await?.ok_or(AccountsError::NotFound);
        }
        if self.asks_pin(viewer, &target).await? {
            self.right_pin(to, pin).await?;
        }
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("UPDATE sessions SET profile_id = ?2, confirmed_until = 0 WHERE id = ?1", viewer.session, to)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.me(viewer.account, to).await?.ok_or(AccountsError::NotFound)
    }

    /// Checks `pin` is `profile`'s, by the PIN limits.
    async fn right_pin(&self, profile: Uuid, pin: Option<&str>) -> Result<(), AccountsError> {
        let row = sqlx::query!("SELECT pin_hash, pin_wrong FROM profiles WHERE id = ?1", profile)
            .fetch_optional(self.inner.db.read())
            .await?
            .ok_or(AccountsError::NotFound)?;
        if row.pin_wrong >= WRONG_IN_A_ROW {
            return Err(AccountsError::PinLocked);
        }
        let Some(pin) = pin.filter(|p| !p.is_empty()) else { return Err(AccountsError::PinNeeded) };
        // Counted before it's checked, so many at once can't all pass
        // before the first fails; taken back if it was right or couldn't be
        // checked.
        let at = self.elapsed();
        {
            let mut attempts = self.attempts();
            if let Some(retry_after) = attempts.pins.wait(&profile, at) {
                return Err(AccountsError::TooManyAttempts { retry_after });
            }
            attempts.pins.count(profile, at);
        }
        let matches = match self.inner.passwords.verify(pin, row.pin_hash.as_deref()).await {
            Ok(matches) => matches,
            Err(err) => {
                self.attempts().pins.uncount(&profile, at);
                return Err(err.into());
            }
        };
        let mut tx = self.inner.db.write().await?;
        if matches {
            sqlx::query!("UPDATE profiles SET pin_wrong = 0 WHERE id = ?1", profile).execute(&mut *tx).await?;
        } else {
            sqlx::query!("UPDATE profiles SET pin_wrong = pin_wrong + 1 WHERE id = ?1", profile)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        if !matches {
            return Err(AccountsError::WrongPin);
        }
        let mut attempts = self.attempts();
        attempts.pins.uncount(&profile, at);
        attempts.pins.forget(&profile);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_is_four_to_six_digits() {
        assert!(check_pin("1234").is_ok());
        assert!(check_pin("123456").is_ok());
        assert!(check_pin("123").is_err());
        assert!(check_pin("1234567").is_err());
        assert!(check_pin("12a4").is_err());
        assert!(check_pin("١٢٣٤").is_err(), "other digits aren't typed on a PIN pad");
    }
}
