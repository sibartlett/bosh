//! An account's devices (playback.md#an-accounts-devices): one record of
//! each browser signed in to it and each Jellyfin app's device, with the
//! name the person gave it.
//!
//! - **Recorded** as a browser connects ([`Downloads::browser_connected`]),
//!   says it keeps downloads ([`Downloads::set_device`]), or an app is
//!   heard from ([`Downloads::app_device`]).
//! - **Making room**: past [`DEVICES_AT_MOST`], and once long unseen,
//!   records go, but never one of a browser with a tab open
//!   ([`Downloads::browser_open`]).
//! - **Names** carry a version ([`Naming`]), which goes up with every
//!   naming and removal and never back, so whoever shows a name while its
//!   device is connected (`targets`) keeps the latest, in whatever order
//!   they arrive. A device recorded starts at the latest there is: its
//!   having no name is newer than any it had before it was removed.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use db::DbError;
use uuid::Uuid;

use super::{DAY_MS, DownloadError, Downloads, forget_keys};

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

/// How many tabs of each browser are open, by its account and id.
pub(super) type OpenBrowsers = Arc<Mutex<HashMap<(Uuid, Uuid), usize>>>;

/// A tab of a browser, open while this is held
/// ([`Downloads::browser_open`]).
#[derive(Debug)]
pub struct OpenBrowser {
    open: OpenBrowsers,
    browser: (Uuid, Uuid),
}

impl Drop for OpenBrowser {
    fn drop(&mut self) {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tabs) = open.get_mut(&self.browser) {
            *tabs -= 1;
            if *tabs == 0 {
                open.remove(&self.browser);
            }
        }
    }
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRemoved {
    /// A Jellyfin app's own `DeviceId`, for an app's device: to be signed
    /// out there (jellyfin.md#downloads).
    pub app_device_id: Option<String>,
    /// Its name, gone with it.
    pub naming: Naming,
}

impl Downloads {
    /// Says what a device of `account` is called, and whether it keeps
    /// downloads (playback.md#converted-downloads): a target only while it
    /// does.
    pub async fn set_device(&self, account: Uuid, device: Uuid, name: &str, keeps: bool) -> Result<(), DownloadError> {
        let name = own_name(name);
        if name.is_empty() {
            return Err(DownloadError::DeviceName);
        }
        let now = self.now();
        let mut tx = self.db().write().await?;
        // Browsers come and go (site data cleared, a private window), and
        // each is a new device: those long unseen make room.
        let stay = self.open_browsers(Some((account, device)));
        let (_, forgotten) = forget_devices(&mut tx, Some(account), &stay, now).await?;
        if !room_for_browser(&mut tx, account, device, &stay).await? {
            return Err(DownloadError::TooManyDevices);
        }
        // An app's device is the app's to say: a browser never takes it.
        let set = sqlx::query!(
            "INSERT INTO account_devices (account_id, id, name, keeps, seen, version)
             VALUES (?1, ?2, ?3, ?4, ?5, (SELECT version FROM account_device_names))
             ON CONFLICT (account_id, id) DO UPDATE SET name = excluded.name, keeps = excluded.keeps,
                 seen = excluded.seen
             WHERE account_devices.app IS NULL",
            account,
            device,
            name,
            keeps,
            now
        )
        .execute(&mut *tx)
        .await?;
        if set.rows_affected() == 0 {
            return Err(DownloadError::NotFound);
        }
        tx.commit().await?;
        self.tell(forgotten);
        Ok(())
    }

    /// Says a Jellyfin app on a device of `account` was heard from
    /// (jellyfin.md#downloads): `device` is the app's device's id, `app`
    /// and `name` as it names itself and the device ("Swiftfin", "iPad"),
    /// `device_id` its own `DeviceId`, by which removing it signs it out.
    /// Up to [`DEVICES_AT_MOST`] an account, apart from browsers'; past
    /// it, the longest unseen not renamed makes way (an app reinstalled,
    /// or jellyfin-web in a cleared browser, is a new device each time),
    /// and with every one renamed a new one isn't kept.
    pub async fn app_device(
        &self,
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
        let mut tx = self.db().write().await?;
        let known = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM account_devices
               WHERE account_id = ?1 AND id <> ?2 AND app IS NOT NULL"#,
            account,
            device
        )
        .fetch_one(&mut *tx)
        .await?;
        if known >= DEVICES_AT_MOST {
            let made_way = sqlx::query!(
                "DELETE FROM account_devices WHERE account_id = ?1 AND id = (
                     SELECT id FROM account_devices
                     WHERE account_id = ?1 AND id <> ?2 AND app IS NOT NULL AND chosen IS NULL
                     ORDER BY seen, id LIMIT 1)",
                account,
                device
            )
            .execute(&mut *tx)
            .await?;
            if made_way.rows_affected() == 0 {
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

    /// A tab of `account`'s browser `device` is open, until what's given
    /// back is dropped: its record stays, however long it's idle.
    pub fn browser_open(&self, account: Uuid, device: Uuid) -> OpenBrowser {
        let open = self.inner.open.clone();
        *open.lock().unwrap_or_else(PoisonError::into_inner).entry((account, device)).or_default() += 1;
        OpenBrowser { open, browser: (account, device) }
    }

    /// The browsers with a tab open, and `also`, by their account and id.
    pub(super) fn open_browsers(&self, also: Option<(Uuid, Uuid)>) -> HashSet<(Uuid, Uuid)> {
        let open = self.inner.open.lock().unwrap_or_else(PoisonError::into_inner);
        open.keys().copied().chain(also).collect()
    }

    /// A browser of `account` connected (its remote socket's `hello`):
    /// recorded, as `said` names it ("Chrome on Mac"), if it isn't
    /// yet, but neither its own name nor when it was last used changes for
    /// one that is. Its record, or `None` where it isn't recorded: the
    /// account has no room for it ([`DEVICES_AT_MOST`]), or the id is an app's.
    pub async fn browser_connected(
        &self,
        account: Uuid,
        device: Uuid,
        said: &str,
    ) -> Result<Option<Connected>, DbError> {
        let own = own_name(said);
        let found = sqlx::query!(
            r#"SELECT chosen, version, seen, name, app IS NOT NULL AS "app!: bool" FROM account_devices
               WHERE account_id = ?1 AND id = ?2"#,
            account,
            device
        )
        .fetch_optional(self.db().read())
        .await?;
        match found {
            Some(row) if row.app => return Ok(None),
            // One named before it was recorded takes its own name now.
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
        let stay = self.open_browsers(Some((account, device)));
        let (_, forgotten) = forget_devices(&mut tx, Some(account), &stay, now).await?;
        let room = room_for_browser(&mut tx, account, device, &stay).await?;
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
    /// own name, removing nothing once watched).
    pub async fn remove_device(&self, account: Uuid, device: Uuid) -> Result<DeviceRemoved, DownloadError> {
        let now = self.now();
        let mut tx = self.db().write().await?;
        let gone = sqlx::query!(
            "DELETE FROM account_devices WHERE account_id = ?1 AND id = ?2 RETURNING app_device_id",
            account,
            device
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DownloadError::NotFound)?;
        let version = next_version(&mut tx).await?;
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
        .fetch_all(&mut *tx)
        .await?;
        for download in &told {
            forget_keys(&mut tx, download.id).await?;
        }
        let ended = sqlx::query!(
            r#"DELETE FROM downloads
               WHERE account_id = ?1 AND device_id = ?2 AND state <> 'on_device'
               RETURNING id AS "id!: Uuid", profile_id AS "profile!: Uuid", file_id AS "file?: Uuid""#,
            account,
            device
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let files: HashSet<Uuid> = ended.iter().filter_map(|d| d.file).collect();
        for file in files {
            self.release(file).await?;
        }
        let profiles: HashSet<Uuid> = ended.iter().map(|d| d.profile).chain(told.iter().map(|d| d.profile)).collect();
        for profile in profiles {
            self.queue_next(profile).await?;
        }
        self.tell(ended.into_iter().map(|d| (d.profile, d.id)).chain(told.into_iter().map(|d| (d.profile, d.id))));
        Ok(DeviceRemoved { app_device_id: gone.app_device_id, naming: Naming { chosen: None, version } })
    }

    pub(super) async fn device_keeps(&self, account: Uuid, device: Uuid) -> Result<Option<bool>, DbError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT keeps AS "keeps!: bool" FROM account_devices WHERE account_id = ?1 AND id = ?2"#,
            account,
            device
        )
        .fetch_optional(self.db().read())
        .await?)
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
/// downloads. Those in `stay` ([`Downloads::open_browsers`]) never do. As
/// many as it takes, or none.
async fn room_for_browser(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    account: Uuid,
    device: Uuid,
    stay: &HashSet<(Uuid, Uuid)>,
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
    let going: Vec<Uuid> = spare.into_iter().filter(|id| !stay.contains(&(account, *id))).take(over).collect();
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
/// every account, those in `stay` ([`Downloads::open_browsers`]) aside,
/// with what they held: their downloads on them, failed, or to be removed.
/// How many devices went, and the downloads that went with them (profile,
/// download).
pub(super) async fn forget_devices(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    account: Option<Uuid>,
    stay: &HashSet<(Uuid, Uuid)>,
    now: i64,
) -> Result<(usize, Vec<(Uuid, Uuid)>), DbError> {
    // Each as its account and id in hex, together.
    let stay: Vec<String> =
        stay.iter().map(|(account, id)| format!("{:X}{:X}", account.simple(), id.simple())).collect();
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
