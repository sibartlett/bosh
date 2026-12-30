//! Saved device groups (playback.md#saved-device-groups). Only the account's
//! selection survives. Reachability, pairing and permissions are read afresh.

use db::Db;
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use uuid::Uuid;

/// As for playlists, keep the whole list small enough to read at once.
pub const GROUPS_AT_MOST: i64 = 500;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no such group")]
    NotFound,
    #[error("the group changed")]
    Changed,
    #[error("too many groups")]
    TooMany,
    #[error("that group name is taken")]
    Taken,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Members(#[from] serde_json::Error),
}

/// A stable remote target, never a tab or a cast's address. Keep the name
/// for when the device is offline and no longer has a record.
#[derive(Serialize, Deserialize)]
pub struct Member {
    pub id: Uuid,
    pub name: String,
    pub apple_tv: bool,
}

pub struct Group {
    pub id: Uuid,
    pub name: String,
    pub version: i64,
    pub members: Vec<Member>,
}

/// All of the account's groups by name.
pub async fn list(db: &Db, account: Uuid) -> Result<Vec<Group>, Error> {
    let rows = sqlx::query!(
        r#"SELECT id AS "id!: Uuid", name, version, members FROM playback_device_groups
           WHERE account_id = ?1 ORDER BY name_key"#,
        account
    )
    .fetch_all(db.read())
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(Group { id: row.id, name: row.name, version: row.version, members: serde_json::from_str(&row.members)? })
        })
        .collect()
}

/// Read on the writer so a concurrent edit can't slip past the check.
pub async fn existing(conn: &mut SqliteConnection, account: Uuid, id: Uuid, version: i64) -> Result<Group, Error> {
    let row = sqlx::query!(
        "SELECT name, version, members FROM playback_device_groups WHERE account_id = ?1 AND id = ?2",
        account,
        id
    )
    .fetch_optional(conn)
    .await?
    .ok_or(Error::NotFound)?;
    if row.version != version {
        return Err(Error::Changed);
    }
    Ok(Group { id, name: row.name, version, members: serde_json::from_str(&row.members)? })
}

/// The caller holds the writer from checking permissions and reading the
/// previous version through saving. A new group starts at version one.
pub async fn save(conn: &mut SqliteConnection, account: Uuid, group: &mut Group) -> Result<(), Error> {
    let key = group.name.to_lowercase();
    let members = serde_json::to_string(&group.members)?;
    let version = group.version + 1;
    let result = if group.version == 0 {
        let count = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM playback_device_groups WHERE account_id = ?1"#,
            account
        )
        .fetch_one(&mut *conn)
        .await?;
        if count >= GROUPS_AT_MOST {
            return Err(Error::TooMany);
        }
        sqlx::query!(
            "INSERT INTO playback_device_groups (account_id, id, name, name_key, members, version)
             VALUES (?1, ?2, ?3, ?4, ?5, 1)",
            account,
            group.id,
            group.name,
            key,
            members
        )
        .execute(conn)
        .await
    } else {
        sqlx::query!(
            "UPDATE playback_device_groups SET name = ?3, name_key = ?4, members = ?5, version = ?6
             WHERE account_id = ?1 AND id = ?2",
            account,
            group.id,
            group.name,
            key,
            members,
            version
        )
        .execute(conn)
        .await
    };
    match result {
        Err(sqlx::Error::Database(err)) if err.is_unique_violation() => Err(Error::Taken),
        other => {
            other?;
            group.version = version;
            Ok(())
        }
    }
}

pub async fn delete(conn: &mut SqliteConnection, account: Uuid, id: Uuid) -> Result<(), Error> {
    sqlx::query!("DELETE FROM playback_device_groups WHERE account_id = ?1 AND id = ?2", account, id)
        .execute(conn)
        .await?;
    Ok(())
}

/// A saved destination as seen by a remote. The running session is
/// separate from the saved selection and may outlive it.
pub struct Player {
    pub group: Group,
    pub can_play: bool,
    pub current: Option<Current>,
}

pub struct Current {
    pub session: Uuid,
    pub epoch: u64,
    pub work: Uuid,
    pub title: String,
    pub position_ms: i64,
    pub duration_ms: Option<i64>,
    pub paused: bool,
}

pub enum Transport {
    Pause,
    Resume,
    Seek(i64),
    Next,
    Stop,
}

pub enum Refusal {
    NotFound,
    Forbidden,
    Unavailable,
    Internal,
}

/// The server's coordinator, shared by protocols without giving either
/// access to the other's authentication or HTTP routes.
pub trait Players: Send + Sync {
    fn list(&self, account: Uuid, profile: Uuid) -> futures_util::future::BoxFuture<'_, Result<Vec<Player>, Refusal>>;

    fn play(
        &self,
        account: Uuid,
        profile: Uuid,
        group: Group,
        work: Uuid,
        start_ms: Option<i64>,
    ) -> futures_util::future::BoxFuture<'_, Result<Uuid, Refusal>>;

    fn control(
        &self,
        account: Uuid,
        profile: Uuid,
        current: Current,
        command: Transport,
    ) -> futures_util::future::BoxFuture<'_, Result<(), Refusal>>;
}
