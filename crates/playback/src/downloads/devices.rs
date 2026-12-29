//! An account's devices (playback.md#an-accounts-devices): one record of
//! each browser signed in to it and each Jellyfin app's device, with the
//! name the person gave it.
//!
//! - **Recorded** as a browser connects ([`Downloads::browser_connected`]),
//!   says it keeps downloads ([`Downloads::set_device`]), or an app is
//!   heard from ([`Downloads::app_device`]).
//! - **Making room**: past [`DEVICES_AT_MOST`], and once long unseen,
//!   records go, but never one of a device connected: a browser with a tab
//!   open, an app with its socket open ([`Downloads::device_open`]). One
//!   connecting as records go ([`Forgetting`]) either stays or finds its
//!   record gone, and is recorded again.
//! - **Names** carry a version ([`Naming`]), which goes up with every
//!   naming and removal and never back, so whoever shows a name while its
//!   device is connected (`targets`) keeps the latest, in whatever order
//!   they arrive. A device recorded starts at the latest there is: its
//!   having no name is newer than any it had before it was removed.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use db::DbError;
use uuid::Uuid;

use super::{DAY_MS, Decodes, DownloadError, Downloads, forget_keys};

/// How long a device unseen, with nothing waiting for it on the server, is
/// kept: then it's forgotten, with what it held.
pub const FORGET_DEVICE_MS: i64 = 365 * DAY_MS;
/// How long a device unseen with no download at all is kept: browsers come
/// and go (site data cleared, a private window), each a new device, and
/// these mustn't fill the account's [`DEVICES_AT_MOST`]. One the person
/// named, or set to remove downloads once watched, is kept the full year.
pub const FORGET_EMPTY_DEVICE_MS: i64 = 30 * DAY_MS;
/// Browsers an account keeps at most, and Jellyfin apps' devices as many
/// again: past it, the browsers longest unseen only connected (never
/// keeping downloads) that hold none, weren't named and don't remove
/// downloads once watched make way, and with too few, a new one isn't
/// recorded.
pub const DEVICES_AT_MOST: i64 = 64;
/// A device's name, as it says it, in characters, at most.
pub const NAME_AT_MOST: usize = 80;
/// A name the person gives a device, in characters, at most.
pub const CHOSEN_NAME_AT_MOST: usize = 40;

/// A device of the account's (playback.md#an-accounts-devices): a
/// browser, which may keep downloads, or a Jellyfin app's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: Uuid,
    /// The app, as it names itself, for a Jellyfin app's device: one a
    /// profile's downloads may be limited to, which never collects
    /// converted downloads. `None` for a browser.
    pub app: Option<String>,
    /// As the person sees it: the name chosen for it, else its own.
    pub name: String,
    /// As it says it: "iPhone, Safari"; empty for a browser named before
    /// it was recorded, until it next connects.
    pub own_name: String,
    /// When it was last used: a tab of it in use, its last check-in, or
    /// when it last said what it is.
    pub seen: i64,
    /// It says it keeps downloads: a target for them.
    pub keeps: bool,
    /// It removes a download once it's watched there.
    pub remove_watched: bool,
}

/// A browser of the account's as it connects: the name the person gave
/// it, and when it was last used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connected {
    pub naming: Naming,
    pub seen: i64,
}

/// The name the person gave a device, as of a version: of two, the one with
/// the higher version is the latest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Naming {
    /// None where they gave none, or took it back, or the device isn't
    /// recorded.
    pub chosen: Option<String>,
    pub version: i64,
}

/// How many connections each device has open (a browser's tabs, an app's
/// sockets), by its account and id.
pub(super) type OpenDevices = Arc<Mutex<HashMap<(Uuid, Uuid), usize>>>;

/// A connection of a device, open while this is held
/// ([`Downloads::device_open`]).
#[derive(Debug)]
pub struct OpenDevice {
    open: OpenDevices,
    device: (Uuid, Uuid),
}

impl Drop for OpenDevice {
    fn drop(&mut self) {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(connections) = open.get_mut(&self.device) {
            *connections -= 1;
            if *connections == 0 {
                open.remove(&self.device);
            }
        }
    }
}

/// Held while devices unseen or past the most are forgotten, from before
/// it's read which are connected until the write commits: a browser
/// connecting reads its record before, when it was already open to be
/// kept, or after, when it's seen to be gone.
pub(super) struct Forgetting<'a> {
    /// The devices connected, by their account and id: their records stay.
    pub(super) stay: HashSet<(Uuid, Uuid)>,
    _alone: tokio::sync::RwLockWriteGuard<'a, ()>,
}

/// How many of one profile's downloads are on a device or coming to it:
/// those that end when it's removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnDevice {
    pub device: Uuid,
    pub profile: Uuid,
    /// The profile's name, as the household knows it.
    pub name: String,
    pub count: u32,
    pub bytes: u64,
}

/// A change to a device, as the person makes it: each field left out
/// stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceChange {
    /// A name of its own; `Some(None)` (or an empty name, or the device's
    /// own) goes back to the device's own.
    pub name: Option<Option<String>>,
    pub remove_watched: Option<bool>,
}

/// A device removed.
#[derive(Debug)]
#[must_use = "a removal committed is finished with `device_removed`"]
pub struct DeviceRemoved {
    /// A Jellyfin app's own `DeviceId`, for an app's device: to be signed
    /// out there (jellyfin.md#downloads).
    pub app_device_id: Option<String>,
    /// Its name, gone with it.
    pub naming: Naming,
    /// Its downloads that ended, each with its profile, and the files those
    /// waited on.
    ended: Vec<(Uuid, Uuid)>,
    files: HashSet<Uuid>,
}

impl Downloads {
    /// Browser records include those that don't keep downloads. An app with
    /// the same device id never supplies a browser's name.
    pub async fn browser_names(db: &db::Db, account: Uuid) -> Result<Vec<(Uuid, String)>, DbError> {
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", coalesce(chosen, name) AS "name!: String"
           FROM account_devices WHERE account_id = ?1 AND app IS NULL"#,
            account
        )
        .fetch_all(db.read())
        .await?;
        Ok(rows.into_iter().map(|r| (r.id, r.name)).collect())
    }

    /// Says what a device of `account` is called, whether it keeps
    /// downloads (playback.md#converted-downloads), a target only while it
    /// does, and the video it plays from them.
    pub async fn set_device(
        &self,
        account: Uuid,
        device: Uuid,
        name: &str,
        keeps: bool,
        decodes: Decodes,
    ) -> Result<(), DownloadError> {
        let name = own_name(name);
        if name.is_empty() {
            return Err(DownloadError::DeviceName);
        }
        let now = self.now();
        let mut tx = self.db().write().await?;
        // Browsers come and go (site data cleared, a private window), and
        // each is a new device: those long unseen make room.
        let forgetting = self.forgetting(Some((account, device))).await;
        let (_, forgotten) = forget_devices(&mut tx, Some(account), &forgetting, now).await?;
        if !room_for_browser(&mut tx, account, device, &forgetting).await? {
            return Err(DownloadError::TooManyDevices);
        }
        let decodes = decodes.to_keep();
        // An app's device is the app's to say: a browser never takes it.
        let set = sqlx::query!(
            "INSERT INTO account_devices (account_id, id, name, keeps, seen, version, decodes)
             VALUES (?1, ?2, ?3, ?4, ?5, (SELECT version FROM account_device_names), ?6)
             ON CONFLICT (account_id, id) DO UPDATE SET name = excluded.name, keeps = excluded.keeps,
                 seen = excluded.seen, decodes = excluded.decodes
             WHERE account_devices.app IS NULL",
            account,
            device,
            name,
            keeps,
            now,
            decodes
        )
        .execute(&mut *tx)
        .await?;
        if set.rows_affected() == 0 {
            return Err(DownloadError::NotFound);
        }
        tx.commit().await?;
        drop(forgetting);
        self.tell(forgotten);
        Ok(())
    }

    /// Says a Jellyfin app on a device of `account` was heard from
    /// (jellyfin.md#downloads): `device` is the app's device's id, `app`
    /// and `name` as it names itself and the device ("Swiftfin", "iPad"),
    /// `device_id` its own `DeviceId`, by which removing it signs it out.
    /// Up to [`DEVICES_AT_MOST`] an account, apart from browsers'; past
    /// it, the longest unseen neither renamed nor connected makes way (an app
    /// reinstalled, or jellyfin-web in a cleared browser, is a new device
    /// each time), and with none a new one isn't kept. Written in `tx`, which
    /// it commits.
    pub async fn app_device(
        &self,
        mut tx: sqlx::Transaction<'static, sqlx::Sqlite>,
        account: Uuid,
        device: Uuid,
        app: &str,
        name: &str,
        device_id: &str,
    ) -> Result<(), DownloadError> {
        let (app, name) = (own_name(app), own_name(name));
        let app = if app.is_empty() { "App".to_owned() } else { app };
        let shown: String = if name.is_empty() { app.clone() } else { format!("{app} · {name}") };
        let shown: String = shown.chars().take(NAME_AT_MOST).collect();
        let now = self.now();
        let forgetting = self.forgetting(Some((account, device))).await;
        let known = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM account_devices
               WHERE account_id = ?1 AND id <> ?2 AND app IS NOT NULL"#,
            account,
            device
        )
        .fetch_one(&mut *tx)
        .await?;
        if known >= DEVICES_AT_MOST {
            let spare = sqlx::query_scalar!(
                r#"SELECT id AS "id!: Uuid" FROM account_devices
                   WHERE account_id = ?1 AND app IS NOT NULL AND chosen IS NULL
                   ORDER BY seen, id"#,
                account
            )
            .fetch_all(&mut *tx)
            .await?;
            if !make_way(&mut tx, account, spare, 1, &forgetting).await? {
                return Err(DownloadError::TooManyDevices);
            }
        }
        sqlx::query!(
            "INSERT INTO account_devices (account_id, id, name, keeps, seen, app, app_device_id, version)
             VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, (SELECT version FROM account_device_names))
             ON CONFLICT (account_id, id) DO UPDATE SET name = excluded.name, seen = excluded.seen,
                 app = excluded.app, app_device_id = excluded.app_device_id
             WHERE account_devices.app IS NOT NULL",
            account,
            device,
            shown,
            now,
            app,
            device_id
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The account's Jellyfin apps' devices' ids: a profile whose chosen
    /// devices are only these makes no converted downloads
    /// (accounts.md#downloads).
    pub async fn app_ids(&self, account: Uuid) -> Result<HashSet<Uuid>, DbError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM account_devices WHERE account_id = ?1 AND app IS NOT NULL"#,
            account
        )
        .fetch_all(self.db().read())
        .await?
        .into_iter()
        .collect())
    }

    /// The account's devices that keep downloads, and its Jellyfin apps'
    /// devices, the last seen first.
    pub async fn devices(&self, account: Uuid) -> Result<Vec<Device>, DbError> {
        Ok(sqlx::query_as!(
            Device,
            r#"SELECT id AS "id!: Uuid", app, IFNULL(chosen, name) AS "name!: String", name AS own_name, seen,
                      keeps AS "keeps!: bool", remove_watched AS "remove_watched!: bool"
               FROM account_devices
               WHERE account_id = ?1 AND (keeps = 1 OR app IS NOT NULL) ORDER BY seen DESC, id"#,
            account
        )
        .fetch_all(self.db().read())
        .await?)
    }

    /// One of `account`'s devices, whether or not it keeps downloads.
    pub async fn device(&self, account: Uuid, device: Uuid) -> Result<Option<Device>, DbError> {
        Ok(sqlx::query_as!(
            Device,
            r#"SELECT id AS "id!: Uuid", app, IFNULL(chosen, name) AS "name!: String", name AS own_name, seen,
                      keeps AS "keeps!: bool", remove_watched AS "remove_watched!: bool"
               FROM account_devices WHERE account_id = ?1 AND id = ?2"#,
            account,
            device
        )
        .fetch_optional(self.db().read())
        .await?)
    }

    /// Whether `account`'s `device` is recorded, once any records going now
    /// have gone: that of a device open already
    /// ([`Downloads::device_open`]) then stays.
    pub async fn recorded(&self, account: Uuid, device: Uuid) -> Result<bool, DbError> {
        let _settled = self.inner.forgetting.read().await;
        Ok(self.device(account, device).await?.is_some())
    }

    /// The name the person gave `account`'s device `device`, as it is now:
    /// a Jellyfin app's, for `app`, else a browser's. One that's the other
    /// has none here: a browser never goes by an app's.
    pub async fn naming(&self, account: Uuid, device: Uuid, app: bool) -> Result<Naming, DbError> {
        // Of one not recorded, as of the latest naming there was.
        Ok(sqlx::query_as!(
            Naming,
            r#"SELECT d.chosen, IFNULL(d.version, n.version) AS "version!: i64"
               FROM account_device_names n
                    LEFT JOIN account_devices d ON d.account_id = ?1 AND d.id = ?2 AND (d.app IS NOT NULL) = ?3"#,
            account,
            device,
            app
        )
        .fetch_one(self.db().read())
        .await?)
    }

    /// The names the person gave `account`'s devices, by the device's id and
    /// whether it's a Jellyfin app's: what Activity calls them.
    pub async fn chosen_names(&self, account: Uuid) -> Result<HashMap<(Uuid, bool), String>, DbError> {
        Ok(sqlx::query!(
            r#"SELECT id AS "id!: Uuid", app IS NOT NULL AS "app!: bool", chosen AS "chosen!: String"
               FROM account_devices
               WHERE account_id = ?1 AND chosen IS NOT NULL"#,
            account
        )
        .fetch_all(self.db().read())
        .await?
        .into_iter()
        .map(|r| ((r.id, r.app), r.chosen))
        .collect())
    }

    /// `account`'s `device` has a connection open (a browser's tab, an app's
    /// socket) until what's given back is dropped: its record stays, however
    /// long it's idle.
    pub fn device_open(&self, account: Uuid, device: Uuid) -> OpenDevice {
        let open = self.inner.open.clone();
        *open.lock().unwrap_or_else(PoisonError::into_inner).entry((account, device)).or_default() += 1;
        OpenDevice { open, device: (account, device) }
    }

    /// Records are about to go: those of the devices connected stay, and
    /// that of `also`. Asked for once the write is held, and let go of once
    /// it commits.
    pub(super) async fn forgetting(&self, also: Option<(Uuid, Uuid)>) -> Forgetting<'_> {
        let alone = self.inner.forgetting.write().await;
        let open = self.inner.open.lock().unwrap_or_else(PoisonError::into_inner);
        Forgetting { stay: open.keys().copied().chain(also).collect(), _alone: alone }
    }

    /// A browser of `account` connected (its remote socket's `hello`):
    /// recorded, as `said` names it ("Chrome on Mac"), if it isn't yet, but
    /// neither its own name nor when it was last used changes for one that
    /// is. It's open already ([`Downloads::device_open`]), so its record
    /// isn't forgotten meanwhile. Its record, or `None` where it isn't
    /// recorded: the account has no room for it ([`DEVICES_AT_MOST`]), or
    /// the id is an app's.
    pub async fn browser_connected(
        &self,
        account: Uuid,
        device: Uuid,
        said: &str,
    ) -> Result<Option<Connected>, DbError> {
        let own = own_name(said);
        let settled = self.inner.forgetting.read().await;
        let found = sqlx::query!(
            r#"SELECT chosen, version, seen, name, app IS NOT NULL AS "app!: bool" FROM account_devices
               WHERE account_id = ?1 AND id = ?2"#,
            account,
            device
        )
        .fetch_optional(self.db().read())
        .await?;
        // Let go of before the write is waited for, which who forgets holds.
        drop(settled);
        match found {
            Some(row) if row.app => return Ok(None),
            // One kept without a name takes its own now.
            Some(row) if !row.name.is_empty() || own.is_empty() => {
                return Ok(Some(Connected {
                    naming: Naming { chosen: row.chosen, version: row.version },
                    seen: row.seen,
                }));
            }
            _ => {}
        }
        let now = self.now();
        let mut tx = self.db().write().await?;
        let forgetting = self.forgetting(Some((account, device))).await;
        let (_, forgotten) = forget_devices(&mut tx, Some(account), &forgetting, now).await?;
        let room = room_for_browser(&mut tx, account, device, &forgetting).await?;
        let row = sqlx::query!(
            r#"INSERT INTO account_devices (account_id, id, name, keeps, seen, version)
               SELECT ?1, ?2, ?3, 0, ?4, (SELECT version FROM account_device_names)
               WHERE ?5 OR EXISTS (SELECT 1 FROM account_devices WHERE account_id = ?1 AND id = ?2)
               ON CONFLICT (account_id, id) DO UPDATE SET name = IIF(name = '', excluded.name, name)
               WHERE account_devices.app IS NULL
               RETURNING chosen, version, seen"#,
            account,
            device,
            own,
            now,
            room
        )
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        drop(forgetting);
        self.tell(forgotten);
        Ok(row.map(|r| Connected { naming: Naming { chosen: r.chosen, version: r.version }, seen: r.seen }))
    }

    /// A browser of `account` was used at `at` (a tab of it focused, shown
    /// or playing): when it was last seen moves on.
    pub async fn browser_used(&self, account: Uuid, device: Uuid, at: i64) -> Result<(), DbError> {
        let mut tx = self.db().write().await?;
        sqlx::query!(
            "UPDATE account_devices SET seen = ?3 WHERE account_id = ?1 AND id = ?2 AND app IS NULL AND seen < ?3",
            account,
            device,
            at
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// How many downloads each of `account`'s profiles (only `profile`'s,
    /// given one) has on each device or coming to it, and their bytes,
    /// `first`'s first, then by name: what ends with a device removed, and
    /// the space each takes there. Those still to be removed are there
    /// until they are.
    pub async fn on_devices(
        &self,
        account: Uuid,
        profile: Option<Uuid>,
        first: Uuid,
    ) -> Result<Vec<OnDevice>, DbError> {
        Ok(sqlx::query!(
            r#"SELECT d.device_id AS "device!: Uuid", d.profile_id AS "profile!: Uuid", p.name AS "name!: String",
                      COUNT(*) AS "count!: i64", IFNULL(SUM(IFNULL(d.bytes, f.bytes)), 0) AS "bytes!: i64"
               FROM downloads d JOIN profiles p ON p.id = d.profile_id
               LEFT JOIN download_files f ON f.id = d.file_id
               WHERE d.account_id = ?1 AND (?2 IS NULL OR d.profile_id = ?2) AND d.device_id IS NOT NULL
                 AND (d.holds OR d.state = 'on_device'
                      OR (d.state = 'failed' AND d.remove = 1))
               GROUP BY d.device_id, d.profile_id
               ORDER BY 1, d.profile_id = ?3 DESC, p.name, d.profile_id"#,
            account,
            profile,
            first
        )
        .fetch_all(self.db().read())
        .await?
        .into_iter()
        .map(|r| OnDevice {
            device: r.device,
            profile: r.profile,
            name: r.name,
            count: u32::try_from(r.count).unwrap_or(u32::MAX),
            bytes: u64::try_from(r.bytes).unwrap_or(0),
        })
        .collect())
    }

    /// Renames one of `account`'s devices, or says whether it removes
    /// downloads once watched: the person's choices, which the device's own
    /// word ([`Downloads::set_device`]) never replaces. The device as it
    /// is then and, where the change names it, its naming.
    pub async fn change_device(
        &self,
        account: Uuid,
        device: Uuid,
        change: DeviceChange,
    ) -> Result<(Device, Option<Naming>), DownloadError> {
        let chosen = match change.name {
            Some(Some(name)) => {
                // Spaces run together, as the person sees them.
                let name: String = name
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect::<String>()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if name.chars().count() > CHOSEN_NAME_AT_MOST {
                    return Err(DownloadError::ChosenName);
                }
                Some((!name.is_empty()).then_some(name))
            }
            Some(None) => Some(None),
            None => None,
        };
        let mut tx = self.db().write().await?;
        let version = match chosen {
            Some(_) => Some(next_version(&mut tx).await?),
            None => None,
        };
        let device = sqlx::query_as!(
            Device,
            r#"UPDATE account_devices SET
                   -- The device's own name, chosen, is no name of its own.
                   chosen = CASE WHEN ?3 IS NOT NULL THEN NULLIF(?4, name) ELSE chosen END,
                   version = IFNULL(?3, version),
                   remove_watched = IFNULL(?5, remove_watched)
               WHERE account_id = ?1 AND id = ?2
               RETURNING id AS "id!: Uuid", app, IFNULL(chosen, name) AS "name!: String", name AS "own_name!: String",
                         seen AS "seen!: i64", keeps AS "keeps!: bool", remove_watched AS "remove_watched!: bool""#,
            account,
            device,
            version,
            chosen.flatten(),
            change.remove_watched
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DownloadError::NotFound)?;
        tx.commit().await?;
        let naming = version.map(|version| {
            let chosen = (device.name != device.own_name).then(|| device.name.clone());
            Naming { chosen, version }
        });
        Ok((device, naming))
    }

    /// Forgets one of `account`'s devices, as the person asks: its
    /// downloads end, those under way canceled and those on it to go at
    /// its next check-in, when it's added again as a new device (with its
    /// own name, removing nothing once watched). The caller signs an app
    /// out in the same transaction, then ends its downloads' work
    /// ([`Downloads::device_removed`]).
    pub async fn remove_device(
        &self,
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        account: Uuid,
        device: Uuid,
    ) -> Result<DeviceRemoved, DownloadError> {
        let now = self.now();
        let gone = sqlx::query!(
            "DELETE FROM account_devices WHERE account_id = ?1 AND id = ?2 RETURNING app_device_id",
            account,
            device
        )
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(DownloadError::NotFound)?;
        let version = next_version(tx).await?;
        // What's on it is told to go when it checks in again; the rest ends
        // now. Kept for a device that may never come back as long as an
        // unseen device is (clear.rs).
        let told = sqlx::query!(
            r#"UPDATE downloads SET remove = 1, ended = ?3
               WHERE account_id = ?1 AND device_id = ?2 AND state = 'on_device'
               RETURNING id AS "id!: Uuid", profile_id AS "profile!: Uuid""#,
            account,
            device,
            now
        )
        .fetch_all(&mut **tx)
        .await?;
        for download in &told {
            forget_keys(tx, download.id).await?;
        }
        let ended = sqlx::query!(
            r#"DELETE FROM downloads
               WHERE account_id = ?1 AND device_id = ?2 AND state <> 'on_device'
               RETURNING id AS "id!: Uuid", profile_id AS "profile!: Uuid", file_id AS "file?: Uuid""#,
            account,
            device
        )
        .fetch_all(&mut **tx)
        .await?;
        Ok(DeviceRemoved {
            app_device_id: gone.app_device_id,
            naming: Naming { chosen: None, version },
            files: ended.iter().filter_map(|d| d.file).collect(),
            ended: ended
                .into_iter()
                .map(|d| (d.profile, d.id))
                .chain(told.into_iter().map(|d| (d.profile, d.id)))
                .collect(),
        })
    }

    /// Ends the work of a removed device's downloads, once its removal is
    /// committed: files nothing else needs go, and each profile's next
    /// download takes its turn. The device is gone either way: what can't
    /// be done now is left to the daily clear-up and the next start.
    pub async fn device_removed(&self, removed: DeviceRemoved) {
        for file in removed.files {
            if let Err(err) = self.release(file).await {
                tracing::warn!("a removed device's converted download can't be let go: {err}");
            }
        }
        let profiles: HashSet<Uuid> = removed.ended.iter().map(|(profile, _)| *profile).collect();
        for profile in profiles {
            if let Err(err) = self.queue_next(profile).await {
                tracing::warn!("a profile's next converted download can't be queued: {err}");
            }
        }
        self.tell(removed.ended);
    }
}

/// A device's name as it says it: trimmed, without control characters,
/// at most [`NAME_AT_MOST`] characters.
fn own_name(said: &str) -> String {
    said.trim().chars().filter(|c| !c.is_control()).take(NAME_AT_MOST).collect()
}

/// The version of a naming made in `tx` ([`Naming`]).
async fn next_version(tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>) -> Result<i64, DbError> {
    Ok(sqlx::query_scalar!("UPDATE account_device_names SET version = version + 1 WHERE id = 1 RETURNING version")
        .fetch_one(&mut **tx)
        .await?)
}

/// Whether `account` has room for browser `device`: up to
/// [`DEVICES_AT_MOST`] are recorded, and one recorded already has its
/// place. Past it, those longest unseen only connected (never saying they
/// keep downloads, so in no profile's chosen devices) that hold no
/// downloads, weren't named and don't remove downloads once watched make
/// way: a private window, a browser on an address that can't keep
/// downloads. Those connected never do. As many as it takes, or none.
async fn room_for_browser(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    account: Uuid,
    device: Uuid,
    forgetting: &Forgetting<'_>,
) -> Result<bool, DbError> {
    let counted = sqlx::query!(
        r#"SELECT COUNT(*) AS "known!: i64", IFNULL(SUM(id = ?2), 0) AS "recorded!: i64"
           FROM account_devices WHERE account_id = ?1 AND app IS NULL"#,
        account,
        device
    )
    .fetch_one(&mut **tx)
    .await?;
    let over = usize::try_from(counted.known - counted.recorded - DEVICES_AT_MOST + 1).unwrap_or(0);
    if counted.recorded > 0 || over == 0 {
        return Ok(true);
    }
    let spare = sqlx::query_scalar!(
        r#"SELECT a.id AS "id!: Uuid" FROM account_devices a
           WHERE a.account_id = ?1 AND a.app IS NULL AND a.keeps = 0 AND a.chosen IS NULL
             AND a.remove_watched = 0
             AND NOT EXISTS (SELECT 1 FROM downloads d WHERE d.account_id = ?1 AND d.device_id = a.id)
           ORDER BY a.seen, a.id"#,
        account
    )
    .fetch_all(&mut **tx)
    .await?;
    make_way(tx, account, spare, over, forgetting).await
}

/// Forgets the first `over` devices of `spare` that aren't connected. None
/// go, and it answers `false`, where there are fewer.
async fn make_way(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    account: Uuid,
    spare: Vec<Uuid>,
    over: usize,
    forgetting: &Forgetting<'_>,
) -> Result<bool, DbError> {
    let going: Vec<Uuid> =
        spare.into_iter().filter(|id| !forgetting.stay.contains(&(account, *id))).take(over).collect();
    if going.len() < over {
        return Ok(false);
    }
    for id in going {
        sqlx::query!("DELETE FROM account_devices WHERE account_id = ?1 AND id = ?2", account, id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(true)
}

/// Forgets the devices unseen for [`FORGET_DEVICE_MS`] with nothing
/// waiting for them on the server, and those unseen for
/// [`FORGET_EMPTY_DEVICE_MS`] with no download at all, of `account` or of
/// every account, those connected aside, with what they held: their
/// downloads on them, failed, or to be removed. How many devices went, and
/// the downloads that went with them (profile, download).
pub(super) async fn forget_devices(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    account: Option<Uuid>,
    forgetting: &Forgetting<'_>,
    now: i64,
) -> Result<(usize, Vec<(Uuid, Uuid)>), DbError> {
    // Each as its account and id in hex, together.
    let stay: Vec<String> =
        forgetting.stay.iter().map(|(account, id)| format!("{:X}{:X}", account.simple(), id.simple())).collect();
    let stay = serde_json::json!(stay).to_string();
    let unseen = now.saturating_sub(FORGET_DEVICE_MS);
    let empty = now.saturating_sub(FORGET_EMPTY_DEVICE_MS);
    // What they held first, while they're there to say whose it was. A
    // device with downloads goes only after the longer wait.
    let held = sqlx::query!(
        r#"DELETE FROM downloads WHERE EXISTS (SELECT 1 FROM account_devices v
               WHERE v.account_id = downloads.account_id AND v.id = downloads.device_id
                 AND (?1 IS NULL OR v.account_id = ?1) AND v.seen < ?3
                 AND hex(v.account_id) || hex(v.id) NOT IN (SELECT value FROM json_each(?2))
                 AND NOT EXISTS (SELECT 1 FROM downloads d WHERE d.account_id = v.account_id
                     AND d.device_id = v.id
                     AND d.holds))
           RETURNING profile_id AS "profile!: Uuid", id AS "id!: Uuid""#,
        account,
        stay,
        unseen
    )
    .fetch_all(&mut **tx)
    .await?;
    let gone = sqlx::query!(
        "DELETE FROM account_devices WHERE (?1 IS NULL OR account_id = ?1)
             AND hex(account_id) || hex(id) NOT IN (SELECT value FROM json_each(?2))
             AND seen < ?4 AND (seen < ?3 OR (chosen IS NULL AND remove_watched = 0 AND app IS NULL))
             AND NOT EXISTS (SELECT 1 FROM downloads d
                 WHERE d.account_id = account_devices.account_id AND d.device_id = account_devices.id
                   AND (d.holds OR account_devices.seen >= ?3))",
        account,
        stay,
        unseen,
        empty
    )
    .execute(&mut **tx)
    .await?;
    let devices = usize::try_from(gone.rows_affected()).unwrap_or(usize::MAX);
    Ok((devices, held.into_iter().map(|r| (r.profile, r.id)).collect()))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use context::{Context, ManualClock, SeededRandom};

    use super::*;

    const SAM: Uuid = Uuid::from_u128(1);
    const LAPTOP: Uuid = Uuid::from_u128(2);

    /// Downloads with Sam's laptop, a browser unseen for a month.
    async fn unseen_a_month() -> (tempfile::TempDir, Downloads) {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let mut tx = db.write().await.unwrap();
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, 'sam', 0)")
            .bind(SAM)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
        let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(3)));
        let connections = integrations::Connections::new(
            context.clone(),
            db.clone(),
            integrations::Registry::new(),
            integrations::SecretKey::derive(&[1; 32]),
            dir.path().join("connections"),
        );
        let catalog = catalog::Catalog::new(context.clone(), db.clone());
        let playback = crate::Playback::new(context, db, catalog, connections, crate::Transcoders::new());
        let downloads = Downloads::new(playback, dir.path().join("conversions"));
        downloads.browser_connected(SAM, LAPTOP, "Firefox on Linux").await.unwrap().unwrap();
        clock.advance(Duration::from_secs(31 * 24 * 3600));
        (dir, downloads)
    }

    /// Connecting once its record is on its way out, it doesn't take the
    /// one that's going: it's recorded again.
    #[tokio::test]
    async fn a_browser_connecting_as_its_record_goes_is_recorded_again() {
        let (_dir, downloads) = unseen_a_month().await;
        // The clear-up, held between forgetting it and committing that.
        let mut tx = downloads.db().write().await.unwrap();
        let forgetting = downloads.forgetting(None).await;
        let (gone, _) = forget_devices(&mut tx, None, &forgetting, downloads.now()).await.unwrap();
        assert_eq!(gone, 1);
        let _tab = downloads.device_open(SAM, LAPTOP);
        let connecting = tokio::spawn({
            let downloads = downloads.clone();
            async move { downloads.browser_connected(SAM, LAPTOP, "Firefox on Linux").await }
        });
        // Long enough for it to have read its record, were it not to wait.
        for _ in 0..50 {
            assert!(downloads.device(SAM, LAPTOP).await.unwrap().is_some(), "not committed");
        }
        assert!(!connecting.is_finished());
        tx.commit().await.unwrap();
        drop(forgetting);
        assert!(connecting.await.unwrap().unwrap().is_some());
        assert!(downloads.device(SAM, LAPTOP).await.unwrap().is_some());
    }

    /// Connecting just before, it's seen to be open, and its record stays.
    #[tokio::test]
    async fn a_browser_connecting_as_the_clear_up_starts_keeps_its_record() {
        let (_dir, downloads) = unseen_a_month().await;
        // Held as it reads its record.
        let reading = downloads.inner.forgetting.read().await;
        let clearing = tokio::spawn({
            let downloads = downloads.clone();
            async move { downloads.clear_up().await }
        });
        // Until the clear-up waits its turn.
        while downloads.inner.forgetting.try_read().is_ok() {
            assert!(!clearing.is_finished(), "it didn't wait");
            tokio::task::yield_now().await;
        }
        let _tab = downloads.device_open(SAM, LAPTOP);
        drop(reading);
        assert_eq!(clearing.await.unwrap().unwrap().devices, 0);
        assert!(downloads.device(SAM, LAPTOP).await.unwrap().is_some());
    }
}
