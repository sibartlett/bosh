//! Live TV's rules ([live.md](../../../specs/live.md)): the providers Live
//! TV reads, their lineups merged into channels, groups and their order,
//! guides and the channel each takes, the large lineup's choice, and what
//! each profile sees of it, within its limits.
//!
//! Providers are connections with the `LiveProvider` role, and guides those
//! with the `GuideSource` role ([integrations.md](../../../specs/integrations.md)):
//! their addresses and credentials stay with the connection, as secrets,
//! and never reach these tables or what's sent to clients. Feeds' stream
//! addresses stay inside their provider; a logo's address is kept to fetch
//! it through its provider, and is never sent.
//!
//! Programs are matched to the catalog's works after each guide refresh
//! ([`matching`]); recordings ([`recordings`]) record them into libraries.

mod apps;
mod build;
mod edit;
mod guide;
mod jobs;
mod lineup;
mod logos;
mod matching;
pub mod names;
pub mod recordings;
pub mod tuning;
mod view;

use std::sync::Arc;

use context::Context;
use db::Db;
use integrations::{Connections, Role};
use live_api::{Discover, provider_of};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

pub use apps::{
    APP_CHANNELS_AT_MOST, APP_LISTED_AT_MOST, APP_PROGRAMS_AT_MOST, AppChannel, AppChannelPage, AppChannelQuery,
    AppChannels, AppProgram, AppProgramPage, ChannelSort, Kind, NameBounds, ProgramChannels, ProgramKinds,
    ProgramQuery, ProgramSort, Sorted,
};
pub use edit::{
    Apart, ChannelChange, ChoiceGroup, ChoiceRegion, EditorChannel, EditorFeed, EditorFilter, EditorPage, GroupChange,
    GroupEdit, LineupCounts, State,
};
pub use guide::GuideView;
pub use jobs::{DUE, GUIDE, REFRESH};
pub use lineup::Refreshed;
pub use logos::Logo;
pub use view::{
    ChannelPage, ChannelView, Filter, GroupView, Groups, GuidePage, GuideRow, LogoPlate, ProgramView, Seeing, Start,
};

/// The longest name or number set by hand.
pub const NAME_AT_MOST: usize = live_api::NAME_AT_MOST;
/// The most feeds a provider's lineup keeps.
pub const FEEDS_AT_MOST: usize = live_api::FEEDS_AT_MOST;
/// The most groups Live TV keeps.
pub const GROUPS_AT_MOST: usize = 5_000;
/// A provider whose first refresh has more channels than this is large.
pub const LARGE_CHANNELS: usize = 2_000;
/// Or more groups than this.
pub const LARGE_GROUPS: usize = 100;
/// The most groups a profile pins, or administrators pick to start on.
pub const PINS_AT_MOST: usize = 8;
/// How long Recently watched remembers, in milliseconds.
pub const RECENT_FOR: i64 = 7 * 86_400_000;
/// How long a feed a provider stopped listing is kept, in milliseconds.
pub const MISSING_FOR: i64 = 7 * 86_400_000;
/// Days of guide kept ahead: at most, and by default.
pub const DAYS_AHEAD_AT_MOST: u32 = 14;
pub const DAYS_AHEAD: u32 = 7;
/// The pause buffer's minutes: at most, and by default.
pub const BUFFER_MINUTES_AT_MOST: u32 = 60;
pub const BUFFER_MINUTES: u32 = 5;
/// The pause buffer's size a tuner, in megabytes: at least, at most, and
/// by default.
pub const BUFFER_MEGABYTES_AT_LEAST: u32 = 64;
pub const BUFFER_MEGABYTES_AT_MOST: u32 = 65_536;
pub const BUFFER_MEGABYTES: u32 = 4096;
/// The most rows of the guide asked for at once.
pub const GUIDE_ROWS_AT_MOST: u32 = 100;
/// The most channels in a page.
pub const PAGE_AT_MOST: u32 = 200;
/// The longest recordings folder, in bytes.
pub const FOLDER_AT_MOST: usize = 4096;

/// Why Live TV couldn't do what was asked.
#[derive(Debug, thiserror::Error)]
pub enum LiveError {
    #[error("the database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("the database: {0}")]
    Open(#[from] db::DbError),
    #[error("there's no such {0}")]
    NotFound(&'static str),
    /// A field that can't be used, and the key of why.
    #[error("{field} can't be used: {why}")]
    Invalid { field: &'static str, why: &'static str },
    /// The provider couldn't be read: an i18n key.
    #[error("the provider: {0}")]
    Provider(String),
    #[error("the connections: {0}")]
    Store(#[from] integrations::StoreError),
    #[error("the catalog: {0}")]
    Catalog(#[from] catalog::CatalogError),
    #[error("a file: {0}")]
    Io(#[from] std::io::Error),
}

fn invalid(field: &'static str, why: &'static str) -> LiveError {
    LiveError::Invalid { field, why }
}

/// Live TV. Cheap to clone.
#[derive(Clone)]
pub struct Live(Arc<Inner>);

struct Inner {
    context: Context,
    db: Db,
    connections: Connections,
    blobs: Option<metadata::Blobs>,
    discover: Vec<Arc<dyn Discover>>,
    /// One rebuild of the channels at a time.
    building: tokio::sync::Mutex<()>,
    /// The catalog, for matching programs to works: set by recordings.
    catalog: std::sync::OnceLock<catalog::Catalog>,
    /// The recordings folder when Settings names none: set by recordings.
    recordings_default: std::sync::OnceLock<std::path::PathBuf>,
    /// Raised by every guide refresh, so the schedule is worked out again.
    guides_read: std::sync::atomic::AtomicU64,
    /// The channels shown, held for a while ([`apps::ShownChannels`]).
    shown: apps::ShownChannels,
    /// The program on each channel, held for a while ([`tuning::OnAir`]).
    on_air: tuning::OnAir,
    /// Logos that couldn't be fetched lately ([`logos::Failed`]).
    logos_failed: logos::Failed,
    /// Logos waiting to be read for their plate ([`logos::Reading`]).
    plates_reading: logos::Reading,
}

impl Live {
    pub fn new(context: Context, db: Db, connections: Connections) -> Self {
        Self::with(context, db, connections, None, Vec::new())
    }

    /// Live TV keeping logos in `blobs`, and finding tuners with `discover`.
    pub fn with(
        context: Context,
        db: Db,
        connections: Connections,
        blobs: Option<metadata::Blobs>,
        discover: Vec<Arc<dyn Discover>>,
    ) -> Self {
        Self(Arc::new(Inner {
            context,
            db,
            connections,
            blobs,
            discover,
            building: tokio::sync::Mutex::new(()),
            catalog: std::sync::OnceLock::new(),
            recordings_default: std::sync::OnceLock::new(),
            guides_read: std::sync::atomic::AtomicU64::new(0),
            shown: apps::ShownChannels::default(),
            on_air: tuning::OnAir::default(),
            logos_failed: logos::Failed::default(),
            plates_reading: logos::Reading::default(),
        }))
    }

    fn now(&self) -> i64 {
        self.0.context.now_ms()
    }

    pub fn connections(&self) -> &Connections {
        &self.0.connections
    }

    /// The tuners on the local network, by every way this build finds them.
    pub async fn discover(&self) -> Vec<live_api::Found> {
        let mut found = Vec::new();
        for discover in &self.0.discover {
            found.extend(discover.discover().await);
        }
        found
    }

    /// Takes up the connections that are providers or guides and Live TV
    /// doesn't know yet, after those it does, in the order they were made.
    pub async fn adopt(&self) -> Result<Vec<Uuid>, LiveError> {
        let connections = self.0.connections.store().list().await?;
        let mut adopted = Vec::new();
        let now = self.now();
        let mut tx = self.0.db.write().await?;
        for info in connections {
            if info.roles.contains(&Role::LiveProvider) {
                let id = info.id;
                let done = sqlx::query!(
                    "INSERT INTO live_providers (connection_id, position, added)
                     SELECT ?1, COALESCE(MAX(position) + 1, 0), ?2 FROM live_providers WHERE true
                     ON CONFLICT (connection_id) DO NOTHING",
                    id,
                    now
                )
                .execute(&mut *tx)
                .await?;
                if done.rows_affected() > 0 {
                    adopted.push(id);
                    // A tuner as soon as it's taken up, as its capabilities
                    // say, not only from its first lineup read.
                    let tuner = self
                        .0
                        .connections
                        .get(id)
                        .and_then(|c| provider_of(c.as_ref()).map(|p| p.capabilities().tuner))
                        .unwrap_or(false);
                    let tuner = i64::from(tuner);
                    sqlx::query!("UPDATE live_providers SET tuner = ?2 WHERE connection_id = ?1", id, tuner)
                        .execute(&mut *tx)
                        .await?;
                }
            }
            if info.roles.contains(&Role::GuideSource) {
                let id = info.id;
                sqlx::query!(
                    "INSERT INTO live_guides (connection_id, position)
                     SELECT ?1, COALESCE(MAX(position) + 1, 0) FROM live_guides WHERE true
                     ON CONFLICT (connection_id) DO NOTHING",
                    id
                )
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        Ok(adopted)
    }

    /// Live TV's settings.
    pub async fn settings(&self) -> Result<Settings, LiveError> {
        self.settings_in(self.0.db.read()).await
    }

    async fn settings_in(&self, from: impl sqlx::SqliteExecutor<'_>) -> Result<Settings, LiveError> {
        let row = sqlx::query!(
            "SELECT days_ahead, buffer_minutes, buffer_megabytes, jellyfin_channels, recordings_folder
             FROM live_settings WHERE id = 1"
        )
        .fetch_optional(from)
        .await?;
        let default = self.recordings_default();
        let Some(row) = row else { return Ok(Settings { recordings_folder: default, ..Settings::default() }) };
        Ok(Settings {
            recordings_folder_set: row.recordings_folder.is_some(),
            days_ahead: u32::try_from(row.days_ahead).unwrap_or(DAYS_AHEAD),
            buffer_minutes: u32::try_from(row.buffer_minutes).unwrap_or(BUFFER_MINUTES),
            buffer_megabytes: u32::try_from(row.buffer_megabytes).unwrap_or(BUFFER_MEGABYTES),
            jellyfin_channels: AppChannels::named(&row.jellyfin_channels),
            recordings_folder: row.recordings_folder.unwrap_or(default),
        })
    }

    /// The recordings folder when Settings names none; empty when there
    /// are no recordings.
    fn recordings_default(&self) -> String {
        self.0.recordings_default.get().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// Changes Live TV's settings: what the change leaves out stays.
    pub async fn set_settings(&self, change: SettingsChange) -> Result<Settings, LiveError> {
        // A folder set: absolute, made if it isn't there. Empty: the default.
        let folder: Option<Option<String>> = match change.recordings_folder.as_deref().map(str::trim) {
            None => None,
            Some("") => Some(None),
            Some(set) => {
                let path = std::path::Path::new(set);
                if set.len() > FOLDER_AT_MOST || set.contains('\0') || !path.is_absolute() {
                    return Err(invalid("recordings_folder", "liveTv.invalid.recordingsFolder"));
                }
                Some(Some(set.to_owned()))
            }
        };
        if change.days_ahead.is_some_and(|days| !(1..=DAYS_AHEAD_AT_MOST).contains(&days)) {
            return Err(invalid("days_ahead", "liveTv.invalid.daysAhead"));
        }
        if change.buffer_minutes.is_some_and(|minutes| !(1..=BUFFER_MINUTES_AT_MOST).contains(&minutes)) {
            return Err(invalid("buffer_minutes", "liveTv.invalid.bufferMinutes"));
        }
        if change
            .buffer_megabytes
            .is_some_and(|megabytes| !(BUFFER_MEGABYTES_AT_LEAST..=BUFFER_MEGABYTES_AT_MOST).contains(&megabytes))
        {
            return Err(invalid("buffer_megabytes", "liveTv.invalid.bufferMegabytes"));
        }
        // Made once the rest is known good.
        if let Some(Some(set)) = &folder
            && tokio::fs::create_dir_all(set).await.is_err()
        {
            return Err(invalid("recordings_folder", "liveTv.invalid.recordingsFolderUnwritable"));
        }
        // Read holding the writer, so what another administrator saves
        // meanwhile isn't undone.
        let mut tx = self.0.db.write().await?;
        let current = self.settings_in(&mut *tx).await?;
        let settings = Settings {
            days_ahead: change.days_ahead.unwrap_or(current.days_ahead),
            buffer_minutes: change.buffer_minutes.unwrap_or(current.buffer_minutes),
            buffer_megabytes: change.buffer_megabytes.unwrap_or(current.buffer_megabytes),
            jellyfin_channels: change.jellyfin_channels.unwrap_or(current.jellyfin_channels),
            recordings_folder: match &folder {
                Some(Some(set)) => set.clone(),
                Some(None) => self.recordings_default(),
                None => current.recordings_folder,
            },
            recordings_folder_set: folder.as_ref().map_or(current.recordings_folder_set, Option::is_some),
        };
        let (days, minutes, megabytes) =
            (i64::from(settings.days_ahead), i64::from(settings.buffer_minutes), i64::from(settings.buffer_megabytes));
        let jellyfin_channels = settings.jellyfin_channels.as_str();
        sqlx::query!(
            "UPDATE live_settings SET days_ahead = ?1, buffer_minutes = ?2, buffer_megabytes = ?3, jellyfin_channels = ?4
             WHERE id = 1",
            days,
            minutes,
            megabytes,
            jellyfin_channels
        )
        .execute(&mut *tx)
        .await?;
        if let Some(folder) = &folder {
            sqlx::query!("UPDATE live_settings SET recordings_folder = ?1 WHERE id = 1", folder)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(settings)
    }

    /// The providers, in the administrators' order.
    pub async fn providers(&self) -> Result<Vec<ProviderView>, LiveError> {
        let rows = sqlx::query!(
            r#"SELECT p.connection_id AS "id: Uuid", p.position, p.connection_limit, p.reserve, p.sort_groups,
                      p.refresh_hours, p.large, p.choosing, p.subscription, p.expires, p.refreshed, p.refresh_error,
                      p.tuner,
                      (SELECT COUNT(*) FROM live_feeds f WHERE f.provider = p.connection_id
                           AND f.missing_since IS NULL AND f.divider = 0) AS "feeds!: i64",
                      (SELECT COUNT(*) FROM live_group_sources s WHERE s.provider = p.connection_id
                           AND s.missing_since IS NULL) AS "groups!: i64",
                      (SELECT COUNT(DISTINCT s.group_id) FROM live_group_sources s JOIN live_groups g ON g.id = s.group_id
                           WHERE s.provider = p.connection_id AND p.large = 1 AND g.is_new = 1
                             AND s.missing_since IS NULL AND (g.hidden = 1 OR s.left_out = 1)) AS "new_groups!: i64"
               FROM live_providers p ORDER BY p.position"#
        )
        .fetch_all(self.0.db.read())
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(info) = self.0.connections.store().get(row.id).await? else { continue };
            out.push(ProviderView {
                id: row.id,
                name: info.name,
                integration: info.integration,
                tuner: row.tuner != 0,
                position: row.position,
                connection_limit: row.connection_limit,
                reserve: row.reserve,
                sort_groups: row.sort_groups != 0,
                refresh_hours: row.refresh_hours,
                large: row.large != 0,
                choosing: row.choosing != 0,
                new_groups: row.new_groups,
                subscription: row.subscription,
                expires: row.expires,
                refreshed: row.refreshed,
                refresh_error: row.refresh_error,
                channels: row.feeds,
                groups: row.groups,
                own_limit: None,
                in_use: Vec::new(),
            });
        }
        Ok(out)
    }

    pub async fn provider(&self, id: Uuid) -> Result<ProviderView, LiveError> {
        self.providers().await?.into_iter().find(|p| p.id == id).ok_or(LiveError::NotFound("provider"))
    }

    /// Changes how Live TV uses a provider.
    pub async fn change_provider(&self, id: Uuid, change: ProviderChange) -> Result<ProviderView, LiveError> {
        if change.connection_limit.is_some_and(|l| !(0..=1000).contains(&l)) {
            return Err(invalid("connection_limit", "liveTv.invalid.limit"));
        }
        if change.reserve.is_some_and(|r| !(0..=1000).contains(&r)) {
            return Err(invalid("reserve", "liveTv.invalid.reserve"));
        }
        if change.refresh_hours.is_some_and(|h| !(1..=168).contains(&h)) {
            return Err(invalid("refresh_hours", "liveTv.invalid.refreshHours"));
        }
        let sort = change.sort_groups.map(i64::from);
        // The reserve is held under a limit set here, as both are now: each may be changed by someone else.
        let mut tx = self.0.db.write().await?;
        let done = sqlx::query!(
            "UPDATE live_providers SET
                 connection_limit = CASE WHEN ?2 IS NULL THEN connection_limit WHEN ?2 = 0 THEN NULL ELSE ?2 END,
                 reserve = CASE WHEN ?2 IS NULL AND ?3 IS NULL THEN reserve ELSE MIN(
                     COALESCE(?3, reserve),
                     MAX(0, COALESCE(CASE WHEN ?2 IS NULL THEN connection_limit WHEN ?2 = 0 THEN NULL ELSE ?2 END, 1001) - 1)
                 ) END,
                 sort_groups = COALESCE(?4, sort_groups),
                 refresh_hours = COALESCE(?5, refresh_hours)
             WHERE connection_id = ?1",
            id,
            change.connection_limit,
            change.reserve,
            sort,
            change.refresh_hours
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if done.rows_affected() == 0 {
            return Err(LiveError::NotFound("provider"));
        }
        if change.sort_groups.is_some() {
            self.rebuild().await?;
        }
        self.provider(id).await
    }

    /// Puts the providers in `order`; those it doesn't name keep theirs,
    /// after.
    pub async fn order_providers(&self, order: &[Uuid]) -> Result<(), LiveError> {
        let mut tx = self.0.db.write().await?;
        let known: Vec<Uuid> =
            sqlx::query_scalar!(r#"SELECT connection_id AS "id: Uuid" FROM live_providers ORDER BY position"#)
                .fetch_all(&mut *tx)
                .await?;
        let mut ordered: Vec<Uuid> = Vec::with_capacity(known.len());
        for id in order.iter().chain(known.iter()) {
            if known.contains(id) && !ordered.contains(id) {
                ordered.push(*id);
            }
        }
        for (position, id) in ordered.iter().enumerate() {
            let position = i64::try_from(position).unwrap_or(i64::MAX);
            sqlx::query!("UPDATE live_providers SET position = ?2 WHERE connection_id = ?1", id, position)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        self.rebuild().await
    }

    /// Forgets a provider: its connection goes, and its feeds, groups,
    /// channels and playlist's guide with it.
    pub async fn remove_provider(&self, id: Uuid) -> Result<(), LiveError> {
        let store = self.0.connections.store();
        let mut tx = self.0.db.write().await?;
        // Read in the same write, so a guide added just before goes too.
        let header: Option<Uuid> = sqlx::query_scalar!(
            r#"SELECT header_guide AS "id: Uuid" FROM live_providers WHERE connection_id = ?1"#,
            id
        )
        .fetch_optional(&mut *tx)
        .await?
        .flatten();
        if !store.delete_in(&mut tx, id).await? {
            return Err(LiveError::NotFound("provider"));
        }
        if let Some(header) = header {
            store.delete_in(&mut tx, header).await?;
        }
        tx.commit().await?;
        for gone in [Some(id), header].into_iter().flatten() {
            self.let_go(gone).await;
        }
        self.rebuild().await
    }

    /// Removes connection `id` (a provider's or a guide's, with its Live TV
    /// rows): gone from the store first, so no open that starts after can
    /// find it, then closed and its cache taken away.
    pub async fn discard_connection(&self, id: Uuid) -> Result<(), LiveError> {
        if self.0.connections.store().delete(id).await? {
            self.let_go(id).await;
        }
        Ok(())
    }

    /// Closes a connection that's gone from the store, and takes its cache
    /// away.
    async fn let_go(&self, id: Uuid) {
        self.0.connections.close(id).await;
        self.0.connections.remove_cache(id).await;
    }
}

/// Live TV's settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Settings {
    /// Days of guide kept ahead, 1 to 14.
    pub days_ahead: u32,
    /// The pause buffer each tuner keeps, 1 to 60 minutes
    /// (live.md#pausing-and-rewinding).
    pub buffer_minutes: u32,
    /// The most a tuner's pause buffer holds on disk, 64 to 65,536 MB.
    pub buffer_megabytes: u32,
    /// Which channels Jellyfin's apps list (jellyfin.md#live-tv).
    pub jellyfin_channels: AppChannels,
    /// The folder recordings are written to (live.md#recordings): the one
    /// set, else `recordings` in the data folder.
    pub recordings_folder: String,
    /// The folder was set; false when it's the default, which an
    /// unchanged field shouldn't pin.
    #[serde(default)]
    pub recordings_folder_set: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            days_ahead: DAYS_AHEAD,
            buffer_minutes: BUFFER_MINUTES,
            buffer_megabytes: BUFFER_MEGABYTES,
            jellyfin_channels: AppChannels::All,
            recordings_folder: String::new(),
            recordings_folder_set: false,
        }
    }
}

/// A change to Live TV's settings: what isn't sent stays.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsChange {
    /// Days of guide kept ahead, 1 to 14.
    pub days_ahead: Option<u32>,
    /// The pause buffer each tuner keeps, 1 to 60 minutes.
    pub buffer_minutes: Option<u32>,
    /// The most a tuner's pause buffer holds on disk, 64 to 65,536 MB.
    pub buffer_megabytes: Option<u32>,
    /// Which channels Jellyfin's apps list.
    pub jellyfin_channels: Option<AppChannels>,
    /// The folder recordings are written to: a full path, made if it
    /// isn't there; empty for the default.
    pub recordings_folder: Option<String>,
}

/// A provider, as administrators see it: never its address or credentials.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ProviderView {
    /// Its connection's id.
    pub id: Uuid,
    pub name: String,
    /// `m3u`, `xtream`, `hdhomerun`.
    pub integration: String,
    /// Its feeds come from a tuner, as it says: its channels are matched to
    /// a guide's stations by number and call sign.
    pub tuner: bool,
    pub position: i64,
    /// The connections set by hand; null for the provider's own.
    pub connection_limit: Option<i64>,
    /// Connections kept for local viewers.
    pub reserve: i64,
    pub sort_groups: bool,
    pub refresh_hours: i64,
    /// Its first refresh was large (live.md#a-large-lineup).
    pub large: bool,
    /// Large, and nothing chosen from it yet: nothing of it is shown.
    pub choosing: bool,
    /// Groups it added since the choice, hidden (or, where another
    /// provider lists them too, left out) until looked over. A small
    /// provider has none.
    pub new_groups: i64,
    /// `active`, `trial`, `expired` or `disabled`, where it says.
    pub subscription: Option<String>,
    /// When its subscription ends, in ms since 1970.
    pub expires: Option<i64>,
    /// Its lineup's last refresh, in ms since 1970.
    pub refreshed: Option<i64>,
    /// Why its last refresh failed, or what it found amiss (an empty
    /// lineup, kept as it was): a key the client words.
    pub refresh_error: Option<String>,
    /// Its channels, dividers not counted.
    pub channels: i64,
    pub groups: i64,
    /// The connections the provider says it has, as last asked; null where
    /// it says nothing (an M3U playlist), couldn't be asked, or hasn't been
    /// yet: it's asked in the background, never waited on, so a list read
    /// again shortly has it. `connection_limit`, where set, is what's used.
    pub own_limit: Option<i64>,
    /// Its connections in use now, and who holds each.
    pub in_use: Vec<ConnectionUse>,
}

/// One of a provider's connections in use, as administrators see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ConnectionUse {
    /// The channel it plays; null for a background retry's.
    pub channel: Option<String>,
    pub holder: ConnectionHolder,
    /// The profiles watching it, by name, each profile once.
    pub viewers: Vec<String>,
}

/// What holds a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionHolder {
    /// A recording: it's never taken over.
    Recording,
    /// Viewers watch it.
    Viewers,
    /// No one watches it now: it lingers a while, and goes when another
    /// channel needs it.
    Idle,
    /// A feed that didn't play is being tried again in the background.
    Retry,
}

/// A change to how Live TV uses a provider: what isn't sent stays.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProviderChange {
    /// Connections at most, 1 to 1,000; 0 for the provider's own.
    pub connection_limit: Option<i64>,
    /// Connections kept for this home, held under a limit that's set.
    pub reserve: Option<i64>,
    pub sort_groups: Option<bool>,
    /// Hours between refreshes, 1 to 168.
    pub refresh_hours: Option<i64>,
}
