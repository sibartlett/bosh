//! Cancelling a download, removing one from its device and clearing a
//! failed one (playback.md#converted-downloads).

use uuid::Uuid;

use super::{DownloadError, Downloads, State, forget_keys};

impl Downloads {
    /// Cancels one of `profile`'s downloads, or with `manage` any of
    /// `account`'s; one on a device is removed from it at its next check-in,
    /// listed as `removing` until then, one that failed there included.
    pub async fn cancel(
        &self,
        account: Uuid,
        profile: Uuid,
        manage: bool,
        download: Uuid,
    ) -> Result<(), DownloadError> {
        let mut tx = self.db().write().await?;
        let row = sqlx::query!(
            r#"SELECT d.profile_id AS "profile!: Uuid", d.state, d.file_id AS "file?: Uuid", d.remove AS "remove!: bool",
                      -- Its device may yet check in, and be told to remove it.
                      EXISTS (SELECT 1 FROM account_devices v
                          WHERE v.account_id = d.account_id AND v.id = d.device_id)
                          AS "live!: bool"
               FROM downloads d WHERE d.id = ?1 AND d.account_id = ?2 AND (d.profile_id = ?3 OR ?4)"#,
            download,
            account,
            profile,
            manage
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DownloadError::NotFound)?;
        // On its device, or failed with its device still to remove what it
        // has: the failure is done with, the copy only to be removed.
        let there = match State::of(&row.state) {
            Some(State::OnDevice) => true,
            Some(State::Failed) => row.remove,
            _ => false,
        };
        if there && row.live {
            sqlx::query!(
                "UPDATE downloads SET state = 'on_device', remove = 1, error = NULL, ended = NULL WHERE id = ?1",
                download
            )
            .execute(&mut *tx)
            .await?;
            forget_keys(&mut tx, download).await?;
        } else if !row.remove {
            // One being collected simply goes: its device drops what it
            // fetched of one its check-in no longer names. One to be removed
            // from a device removed stays until that checks in again or is
            // forgotten.
            sqlx::query!("DELETE FROM downloads WHERE id = ?1", download).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        if let Some(file) = row.file {
            self.release(file).await?;
        }
        self.changed(row.profile, vec![download]);
        Ok(())
    }
}
