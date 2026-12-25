//! What an administrator sees of a library's folder: whether it's online,
//! its files, and why it holds those missing (scanning.md#finding-changes).

use catalog::LocationFacts;
use context::time::rfc3339;
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::libraries::scanning;

#[derive(Serialize, ToSchema)]
pub(crate) struct LocationInfo {
    id: Uuid,
    /// The connection whose files these are: this computer, for a folder.
    connection: Uuid,
    /// A folder on this computer, or a root in the connection's store.
    root: String,
    /// Whether its files can be read now.
    reachable: bool,
    /// Since when it's been offline, where that's known.
    #[serde(skip_serializing_if = "Option::is_none")]
    offline_since: Option<String>,
    /// Its files there now.
    files: i64,
    /// Its files a scan found gone that are still known: hidden, and
    /// removed after a day, unless they're held (`holding`).
    missing: i64,
    /// Whether missing files are held: all of them when its last scan found
    /// so many gone, or those of a drive mounted inside it that's away. They
    /// show as missing until they're back or forgotten (`/forget-missing`).
    holding: bool,
    /// How many of its missing files are held because the drive they're on,
    /// mounted inside it, is away.
    drive_away: i64,
    /// Whether others of them are held because so many went at once.
    holding_many: bool,
    /// When its last scan that read it to the end began; none before its
    /// first has.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_scanned: Option<String>,
    /// Whether it's watched for changes now (scanning.md#finding-changes);
    /// else it's walked on a schedule.
    watched: bool,
    /// How often it's walked whole: daily when watched, as a safety net,
    /// else every 6 hours.
    walk_every_hours: u64,
    /// Whether it's being scanned now.
    scanning: bool,
    /// Whether a scan of it is queued or under way: asked for, or due, and
    /// not ended. A scan waiting for its time, as a walk on a schedule
    /// does, isn't. It may be queued and not yet `scanning`. Null when the
    /// queue can't be read now, and it isn't being scanned.
    scan_queued: Option<bool>,
}

impl LocationInfo {
    pub(crate) fn new(
        state: &AppState,
        location: catalog::Location,
        facts: Option<&LocationFacts>,
        scan_queued: Option<bool>,
    ) -> Self {
        let watched = state.scans.get().is_some_and(|(_, watcher)| watcher.is_watched(location.id));
        let scanning = scanning(state, location.id);
        let walk = if watched { scan::watch::WALK_WATCHED } else { scan::watch::WALK_UNWATCHED };
        Self {
            id: location.id,
            connection: location.connection,
            root: location.root,
            reachable: location.reachable,
            offline_since: facts.and_then(|f| f.offline_since).filter(|_| !location.reachable).map(rfc3339),
            files: facts.map_or(0, |f| f.files),
            missing: facts.map_or(0, |f| f.missing),
            holding: facts.is_some_and(LocationFacts::holding),
            drive_away: facts.map_or(0, |f| f.drive_away),
            holding_many: facts.is_some_and(|f| f.holding_many),
            last_scanned: facts.and_then(|f| f.scanned_at).map(rfc3339),
            watched,
            walk_every_hours: walk.as_secs() / 3600,
            scanning,
            // Read apart: a scan may have begun between the two.
            scan_queued: if scanning { Some(true) } else { scan_queued },
        }
    }
}
