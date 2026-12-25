//! The room on the disks Bosh keeps things on, for Activity
//! ([`crate::server_numbers`]) and the notices about a disk filling up.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared};
use playback::machine::{Disk, Kept, Room};

/// How long anything waits for the disks: a share that stopped answering
/// can hold a look at it for hours, and everything else goes on.
const DISKS_WITHIN: Duration = Duration::from_secs(5);
/// What a look that began longer ago than this found is too old to tell.
pub const DISKS_FRESH: i64 = 2 * 60 * 1000;

/// What Bosh keeps in a folder, a library's by its name.
pub type Folder = (Kept, Option<String>, PathBuf);

/// A look at the disk a folder is on, and when it began.
#[derive(Clone)]
pub struct Look {
    pub began: i64,
    pub room: Shared<BoxFuture<'static, Option<Room>>>,
}

/// The looks at disks under way, by folder, shared by all who ask: a share
/// that hangs holds one thread, however often it's asked after.
#[derive(Default)]
pub struct DiskLooks(Mutex<HashMap<PathBuf, Look>>);

impl DiskLooks {
    /// The disks `folders` are on that answer in time, and whether all of
    /// them did. Each folder is looked at apart, so a share that hangs
    /// keeps only its own disk's figures.
    pub async fn disks(&self, folders: Vec<Folder>, now: i64) -> (Vec<Disk>, bool) {
        let looks: Vec<Look> = {
            let mut looks = self.looks();
            looks.retain(|path, _| folders.iter().any(|(_, _, folder)| folder == path));
            let of = |path: &PathBuf| looks.entry(path.clone()).or_insert_with(|| look(path, now)).clone();
            folders.iter().map(|(_, _, path)| path).map(of).collect()
        };
        let looked = looks.into_iter().zip(folders).map(async |(look, folder)| {
            let room = tokio::time::timeout(DISKS_WITHIN, look.room.clone()).await.ok()?;
            // Done: the next to ask looks again.
            let mut looks = self.looks();
            if looks.get(&folder.2).is_some_and(|kept| kept.room.ptr_eq(&look.room)) {
                looks.remove(&folder.2);
            }
            (now - look.began <= DISKS_FRESH).then_some((folder, room))
        });
        let looked = futures_util::future::join_all(looked).await;
        let all = looked.iter().all(Option::is_some);
        let found = looked.into_iter().flatten().filter_map(|(folder, room)| Some((folder, room?)));
        (playback::machine::disks(found), all)
    }

    pub fn looks(&self) -> MutexGuard<'_, HashMap<PathBuf, Look>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Starts looking at the disk `path` is on, off the async threads.
fn look(path: &Path, now: i64) -> Look {
    let path = path.to_owned();
    let look = tokio::task::spawn_blocking(move || playback::machine::room(&path));
    Look { began: now, room: look.map(|room| room.ok().flatten()).boxed().shared() }
}
