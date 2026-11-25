//! The quality a profile chose on each device (playback.md#quality): a
//! play request that names none plays at it, and Automatic until one is
//! chosen. Kept for the profile's most recent devices only, since a device
//! id is whatever the player says.

use std::time::{SystemTime, UNIX_EPOCH};

use uuid::Uuid;

use crate::quality::Quality;

/// Devices whose choice a profile keeps.
const DEVICES_AT_MOST: i64 = 64;

/// The quality `profile` last chose on `device`.
pub async fn chosen(db: &db::Db, profile: Uuid, device: Uuid) -> Result<Option<Quality>, db::DbError> {
    let quality = sqlx::query_scalar!(
        "SELECT quality FROM playback_qualities WHERE profile_id = ?1 AND device_id = ?2",
        profile,
        device
    )
    .fetch_optional(db.read())
    .await?;
    Ok(quality.as_deref().and_then(Quality::named))
}

/// Keeps `quality` as what `profile` chose on `device`.
pub async fn choose(
    db: &db::Db,
    now: SystemTime,
    profile: Uuid,
    device: Uuid,
    quality: Quality,
) -> Result<(), db::DbError> {
    let at = now.duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    let name = quality.as_str();
    let mut tx = db.write().await?;
    sqlx::query!(
        "INSERT INTO playback_qualities (profile_id, device_id, quality, chosen) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (profile_id, device_id) DO UPDATE SET quality = excluded.quality, chosen = excluded.chosen",
        profile,
        device,
        name,
        at
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "DELETE FROM playback_qualities WHERE profile_id = ?1 AND device_id IN (
             SELECT device_id FROM playback_qualities WHERE profile_id = ?1 ORDER BY chosen DESC, device_id DESC
             LIMIT -1 OFFSET ?2)",
        profile,
        DEVICES_AT_MOST
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
