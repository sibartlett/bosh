//! The local backend: the shared suite, then what only it can be asked.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use futures_util::TryStreamExt;
use integrations::BoxFuture;
use sources_api::conformance::{self, Fixture};
use sources_api::{Backend, Entry, Locator, Reader, Source, SourceError, SourcePath};
use sources_local::LocalBackend;

struct Folder {
    dir: tempfile::TempDir,
}

impl Folder {
    fn new() -> Self {
        Self { dir: tempfile::tempdir().unwrap() }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn source(&self) -> Arc<dyn Source> {
        LocalBackend.at(self.root().to_str().unwrap()).unwrap()
    }
}

impl Fixture for Folder {
    fn source(&self) -> Arc<dyn Source> {
        Folder::source(self)
    }

    fn put<'a>(&'a self, path: &'a str, data: &'a [u8]) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let path = self.root().join(path);
            tokio::fs::create_dir_all(path.parent().unwrap()).await.unwrap();
            tokio::fs::write(path, data).await.unwrap();
        })
    }

    fn rename<'a>(&'a self, from: &'a str, to: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let to = self.root().join(to);
            tokio::fs::create_dir_all(to.parent().unwrap()).await.unwrap();
            tokio::fs::rename(self.root().join(from), to).await.unwrap();
        })
    }

    fn remove<'a>(&'a self, path: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { tokio::fs::remove_file(self.root().join(path)).await.unwrap() })
    }
}

fn path(path: &str) -> SourcePath {
    SourcePath::new(path).unwrap()
}

async fn walked(source: &dyn Source) -> Vec<String> {
    let entries: Vec<Entry> = source.walk(&SourcePath::root()).try_collect().await.unwrap();
    let mut paths: Vec<String> = entries.into_iter().map(|entry| entry.path.to_string()).collect();
    paths.sort();
    paths
}

#[tokio::test]
async fn passes_the_shared_suite() {
    conformance::run(&Folder::new()).await;
}

#[tokio::test]
async fn takes_only_absolute_roots() {
    assert!(matches!(LocalBackend.at("Movies"), Err(SourceError::BadRoot(_))));
    assert!(matches!(LocalBackend.at(""), Err(SourceError::BadRoot(_))));
}

#[tokio::test]
async fn a_missing_root_is_offline_not_empty() {
    let folder = Folder::new();
    let gone = folder.root().join("unmounted");
    let source = LocalBackend.at(gone.to_str().unwrap()).unwrap();
    let root = SourcePath::root();
    let mut walk = source.walk(&root);
    assert!(matches!(walk.try_next().await, Err(SourceError::Offline(_))));
    assert!(matches!(source.stat(&SourcePath::root()).await, Err(SourceError::Offline(_))));
    assert!(matches!(source.stat(&path("a.mkv")).await, Err(SourceError::Offline(_))));
    assert!(matches!(source.changes(None).await, Err(SourceError::Offline(_))));
    assert!(matches!(source.read(&path("a.mkv"), None).await, Err(SourceError::Offline(_))));

    // A file where the folder should be is offline too.
    tokio::fs::write(&gone, b"x").await.unwrap();
    assert!(matches!(source.stat(&SourcePath::root()).await, Err(SourceError::Offline(_))));
}

#[tokio::test]
async fn walking_a_folder_that_isnt_there() {
    let folder = Folder::new();
    let source = folder.source();
    let movies = path("Movies");
    let mut walk = source.walk(&movies);
    assert!(matches!(walk.try_next().await, Err(SourceError::NotFound)));
}

#[cfg(unix)]
#[tokio::test]
async fn follows_links_only_inside_the_root() {
    use std::os::unix::fs::symlink;

    let outside = Folder::new();
    outside.put("secret.txt", b"not yours").await;
    let folder = Folder::new();
    folder.put("Movies/Heat/Heat.mkv", b"heat").await;
    let root = folder.root();
    symlink(outside.root().join("secret.txt"), root.join("Movies/secret.txt")).unwrap();
    symlink(outside.root(), root.join("Movies/elsewhere")).unwrap();
    symlink(root.join("Movies/Heat/Heat.mkv"), root.join("Movies/Heat.mkv")).unwrap();
    symlink(root.join("Movies"), root.join("Movies/Heat/loop")).unwrap();
    symlink(root.join("Movies/nothing"), root.join("Movies/dangling.mkv")).unwrap();

    let source = folder.source();
    assert_eq!(
        walked(&*source).await,
        ["Movies", "Movies/Heat", "Movies/Heat.mkv", "Movies/Heat/Heat.mkv", "Movies/Heat/loop"]
    );

    assert_eq!(source.stat(&path("Movies/secret.txt")).await.unwrap(), None);
    assert_eq!(source.stat(&path("Movies/elsewhere/secret.txt")).await.unwrap(), None);
    assert!(matches!(source.read(&path("Movies/secret.txt"), None).await, Err(SourceError::NotFound)));
    assert!(matches!(source.read(&path("Movies/elsewhere/secret.txt"), None).await, Err(SourceError::NotFound)));
    assert!(matches!(source.locate(&path("Movies/secret.txt"), Reader::Transcoder).await, Err(SourceError::NotFound)));
    assert!(source.walk(&path("Movies/elsewhere")).try_next().await.is_err());

    let linked = source.stat(&path("Movies/Heat.mkv")).await.unwrap().unwrap();
    assert_eq!(linked.size, 4);
    let bytes: Vec<_> = source.read(&path("Movies/Heat.mkv"), None).await.unwrap().try_collect().await.unwrap();
    assert_eq!(bytes.concat(), b"heat");
}

#[tokio::test]
async fn a_root_reached_through_a_link() {
    let folder = Folder::new();
    folder.put("real/Heat.mkv", b"heat").await;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(folder.root().join("real"), folder.root().join("linked")).unwrap();
        let source = LocalBackend.at(folder.root().join("linked").to_str().unwrap()).unwrap();
        assert_eq!(walked(&*source).await, ["Heat.mkv"]);
    }
}

#[tokio::test]
async fn locates_files_for_each_reader() {
    let folder = Folder::new();
    folder.put("Movies/Heat.mkv", b"heat").await;
    let source = folder.source();
    let heat = path("Movies/Heat.mkv");
    let real = tokio::fs::canonicalize(folder.root().join("Movies/Heat.mkv")).await.unwrap();
    assert_eq!(source.locate(&heat, Reader::Transcoder).await.unwrap(), Locator::Path(real.clone()));
    assert_eq!(source.locate(&heat, Reader::Server).await.unwrap(), Locator::Path(real));
    assert_eq!(source.locate(&heat, Reader::Client).await.unwrap(), Locator::Proxy);
    assert!(matches!(source.locate(&path("Movies"), Reader::Server).await, Err(SourceError::NotFound)));
    assert!(matches!(source.read(&path("Movies"), None).await, Err(SourceError::NotFound)));
}

#[tokio::test]
async fn reaches_its_backend_through_a_saved_connection() {
    use context::{Context, ManualClock, SeededRandom};
    use integrations::{Connections, Registry, Role, SecretKey};

    let folder = Folder::new();
    folder.put("Movies/Heat.mkv", b"heat").await;
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(5)));
    let mut registry = Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    let connections =
        Connections::new(context, db, registry, SecretKey::derive(&[1; 32]), dir.path().join("cache/connections"));

    let local = connections.registry().get("local").unwrap().clone();
    assert_eq!(local.roles(), [Role::Source]);
    let info = connections
        .store()
        .create(local.as_ref(), "This computer", &[Role::Source], serde_json::json!({}))
        .await
        .unwrap();
    assert!(
        connections
            .store()
            .create(local.as_ref(), "Bad", &[Role::Source], serde_json::json!({ "folder": "/" }))
            .await
            .is_err()
    );
    connections.open(info.id).await.unwrap();
    let connection = connections.get(info.id).unwrap();

    let backend = sources_api::source_of(connection.as_ref()).unwrap();
    let source = backend.at(folder.root().to_str().unwrap()).unwrap();
    assert_eq!(walked(&*source).await, ["Movies", "Movies/Heat.mkv"]);
    assert!(connection.role(Role::Notifier).is_none());
}
