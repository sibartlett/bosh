//! The suite every fulfiller passes
//! ([integrations.md](../../../specs/integrations.md#testing)): a title
//! added, found, monitored and not, searched for, followed through its
//! download, and taken out. A fulfiller's tests give it a [`Fixture`] (the
//! fulfiller, opened against a local fake of its service, and the fake's
//! controls), and call [`run`]. A new fulfiller is done when it passes.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a test suite")]

use std::sync::Arc;

use crate::{Add, EventKind, Fulfiller, FulfillerError, Part, QueueState, Searching, TitleId, TitleIds};

/// A fulfiller opened against a local fake of its service, and the fake's
/// controls.
pub trait Fixture: Send + Sync {
    /// The fulfiller, open.
    fn fulfiller(&self) -> Arc<dyn Fulfiller>;

    /// A title the service can look up, and hasn't yet.
    fn unadded(&self) -> TitleIds;

    /// A title the service can't look up.
    fn unknown(&self) -> TitleIds;

    /// The fake lists a download of `title` in its queue, `left` of `size`
    /// bytes still to come, and a grab of it in its history at `at`
    /// (milliseconds since 1970).
    fn downloading(&self, title: TitleId, size: u64, left: u64, at: i64);

    /// The fake finishes what it was told to do.
    fn finish(&self);
}

/// Runs the suite.
pub async fn run(fixture: &dyn Fixture) {
    let fulfiller = fixture.fulfiller();
    let folders = fulfiller.root_folders().await.unwrap();
    let folder = folders.last().expect("it lists its root folders").path.clone();
    assert!(!fulfiller.quality_profiles().await.unwrap().is_empty(), "it lists its quality profiles");

    let ids = fixture.unadded();
    assert_eq!(fulfiller.title(&ids).await.unwrap(), None, "not added yet");
    let unknown = Add { ids: fixture.unknown(), part: Part::Whole, search: false, root_folder: None };
    assert_eq!(fulfiller.add(&unknown).await, Err(FulfillerError::NotFound), "it can't look that up");

    let add = Add { ids: ids.clone(), part: Part::Whole, search: true, root_folder: Some(folder.clone()) };
    let added = fulfiller.add(&add).await.unwrap();
    assert!(added.path.as_deref().is_some_and(|p| p.starts_with(&folder)), "added in the folder asked for");
    assert!(added.monitored, "added monitored");
    assert!(!added.has_file);
    assert_eq!(added.kind, fulfiller.kind());
    assert_eq!(fulfiller.add(&add).await, Err(FulfillerError::Exists(added.id)), "added once");
    let found = fulfiller.title(&ids).await.unwrap().expect("found by its ids");
    assert_eq!(found.id, added.id);
    assert!(fulfiller.titles().await.unwrap().iter().any(|t| t.id == added.id), "listed");
    assert!(
        fulfiller.searching().await.unwrap().iter().any(|s| matches!(s, Searching::Title(id) if *id == added.id)),
        "searched for at once"
    );

    fulfiller.monitor(added.id, &Part::Whole, false).await.unwrap();
    assert!(!fulfiller.title(&ids).await.unwrap().unwrap().monitored, "no longer monitored");
    fulfiller.monitor(added.id, &Part::Whole, true).await.unwrap();
    assert!(fulfiller.title(&ids).await.unwrap().unwrap().monitored, "monitored again");
    fulfiller.search(added.id, &Part::Whole).await.unwrap();

    let rescan = fulfiller.rescan(added.id).await.unwrap();
    assert!(fulfiller.running(rescan).await.unwrap(), "rescanning");
    fixture.finish();
    assert!(!fulfiller.running(rescan).await.unwrap(), "rescanned");
    assert!(!fulfiller.running(rescan + 1_000).await.unwrap(), "one it doesn't know");

    fixture.downloading(added.id, 1000, 400, 5_000);
    let queue = fulfiller.queue().await.unwrap();
    let queued = queue.iter().find(|q| q.title == added.id).expect("in the queue");
    assert_eq!(queued.state, QueueState::Downloading { done: 0.6 });
    assert_eq!((queued.size, queued.left), (Some(1000), Some(400)));
    let history = fulfiller.history(1_000).await.unwrap();
    assert!(history.iter().any(|e| e.title == added.id && e.kind == EventKind::Grabbed && e.at == 5_000));
    assert!(fulfiller.history(6_000).await.unwrap().iter().all(|e| e.at >= 6_000), "only since");

    fulfiller.remove(added.id).await.unwrap();
    assert_eq!(fulfiller.title(&ids).await.unwrap(), None, "taken out");
    assert_eq!(fulfiller.remove(added.id).await, Err(FulfillerError::NotFound), "taken out once");
}
