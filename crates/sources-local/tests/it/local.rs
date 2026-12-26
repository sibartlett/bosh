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
    // The link to a file inside is that file; the links to folders aren't
    // walked, so nothing is listed twice and nothing loops.
    assert_eq!(walked(&*source).await, ["Movies", "Movies/Heat", "Movies/Heat.mkv", "Movies/Heat/Heat.mkv"]);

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
    let db = db::migrated(&dir.path().join("bosh.db")).await;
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

#[tokio::test]
async fn says_it_cant_write_yet() {
    let folder = Folder::new();
    let source = folder.source();
    assert_eq!(source.capabilities().write, None);
    assert!(source.writer().is_none());
}

/// Whether permissions hold here: not when the tests run as root.
#[cfg(unix)]
fn permissions_hold(locked: &Path) -> bool {
    std::fs::read_dir(locked).is_err()
}

#[cfg(unix)]
fn chmod(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_root_that_cant_be_listed_is_offline() {
    let folder = Folder::new();
    folder.put("Movies/Heat.mkv", b"heat").await;
    let root = folder.root().join("Movies");
    let source = LocalBackend.at(root.to_str().unwrap()).unwrap();
    chmod(&root, 0o311);
    if permissions_hold(&root) {
        let start = SourcePath::root();
        let mut walk = source.walk(&start);
        assert!(matches!(walk.try_next().await, Err(SourceError::Offline(_))));
        assert!(matches!(source.changes(None).await, Err(SourceError::Offline(_))));
    }
    chmod(&root, 0o755);
}

#[cfg(unix)]
#[tokio::test]
async fn a_folder_that_cant_be_read_fails_the_listing() {
    let folder = Folder::new();
    folder.put("Movies/Heat.mkv", b"heat").await;
    folder.put("Shows/Severance/S01E01.mkv", b"pilot").await;
    let shows = folder.root().join("Shows/Severance");
    chmod(&shows, 0o000);
    if permissions_hold(&shows) {
        let source = folder.source();
        let root = SourcePath::root();
        let items: Vec<_> = futures_util::StreamExt::collect::<Vec<_>>(source.walk(&root)).await;
        let unreadable: Vec<_> = items
            .iter()
            .filter_map(|item| match item {
                Err(SourceError::Unreadable { path, .. }) => Some(path.to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(unreadable, ["Shows/Severance"]);
        let mut found: Vec<_> =
            items.iter().filter_map(|item| item.as_ref().ok()).map(|e| e.path.to_string()).collect();
        found.sort();
        assert_eq!(found, ["Movies", "Movies/Heat.mkv", "Shows", "Shows/Severance"], "the walk goes on");
        assert!(matches!(source.changes(None).await, Err(SourceError::Unreadable { .. })));
    }
    chmod(&shows, 0o755);
}

#[cfg(unix)]
#[tokio::test]
async fn leaves_out_what_isnt_a_file_or_folder() {
    let folder = Folder::new();
    folder.put("Movies/Heat.mkv", b"heat").await;
    let made = std::process::Command::new("mkfifo").arg(folder.root().join("Movies/pipe.mkv")).status().unwrap();
    assert!(made.success());
    let source = folder.source();
    assert_eq!(source.stat(&path("Movies/pipe.mkv")).await.unwrap(), None);
    assert_eq!(walked(&*source).await, ["Movies", "Movies/Heat.mkv"]);
    assert!(matches!(source.read(&path("Movies/pipe.mkv"), None).await, Err(SourceError::NotFound)));
}

#[tokio::test]
async fn browses_folders_for_choosing_a_root() {
    let folder = Folder::new();
    folder.put("Movies/Heat.mkv", b"heat").await;
    folder.put("shows/x.mkv", b"x").await;
    folder.put(".hidden/x", b"x").await;
    folder.put("@eaDir/x", b"x").await;
    folder.put("a file.txt", b"x").await;
    let listed = sources_local::browse(Some(folder.root())).await.unwrap();
    let names: Vec<_> = listed.folders.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Movies", "shows"], "folders only, in order, without the system's");
    assert_eq!(listed.folders[0].path, folder.root().join("Movies"));
    assert_eq!(listed.path.as_deref(), Some(folder.root()));
    assert_eq!(listed.parent.as_deref(), folder.root().parent());
    assert!(!listed.more);

    assert!(sources_local::browse(Some(Path::new("relative"))).await.is_err());
    assert!(sources_local::browse(Some(&folder.root().join("nothing"))).await.is_err());
    let top = sources_local::browse(None).await.unwrap();
    assert_eq!(top.path, None);
    assert_eq!(top.parent, None);
    assert!(!top.folders.is_empty());
}

#[tokio::test]
async fn this_computer_is_saved_once() {
    use context::{Context, ManualClock, SeededRandom};
    use integrations::{Connections, Registry, SecretKey};

    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(5)));
    let mut registry = Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    let connections =
        Connections::new(context, db, registry, SecretKey::derive(&[1; 32]), dir.path().join("cache/connections"));

    let id = sources_local::this_computer(&connections).await.unwrap();
    assert!(connections.get(id).is_some(), "it's open");
    assert_eq!(sources_local::this_computer(&connections).await.unwrap(), id);
    let saved = connections.store().list().await.unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].name, sources_local::THIS_COMPUTER);
}

/// The longest a change's nudge, or a watch catching up, may take. Only
/// a failing test waits this long, so it allows for a loaded machine, whose
/// file system events (macOS's come through a daemon) can lag by seconds.
const EVENT_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// The name of the files [`Watched::catch_up`] makes.
const MARK: &str = ".caught-up-";

/// A watch under test, which can be asked to catch up with the disk.
struct Watched {
    nudges: futures_util::stream::BoxStream<'static, sources_api::Nudge>,
    /// The marks the watch has seen.
    marks: Arc<std::sync::Mutex<Vec<String>>>,
    made: usize,
}

impl Watched {
    /// Watches `folder`, ignoring what `ignore` does. The watch's first
    /// nudge, that it's watching, has come.
    async fn start(folder: &Folder, ignore: sources_api::Ignore) -> Self {
        settle(folder).await;
        let marks = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = Arc::clone(&marks);
        // The watch asks of every change it hears of whether it's ignored:
        // a mark it's asked of was heard after every change before it.
        let probe: sources_api::Ignore = Arc::new(move |path: &SourcePath, kind| {
            if path.as_str().starts_with(MARK) {
                seen.lock().unwrap().push(path.to_string());
                return true;
            }
            ignore(path, kind)
        });
        let nudges = folder.source().watch(probe).unwrap();
        let mut watched = Self { nudges, marks, made: 0 };
        assert!(matches!(watched.nudge_within(EVENT_WAIT).await, Some(Some(_))), "the watch began");
        watched
    }

    /// The next nudge within `wait`, if one comes; `None` inside means the
    /// watch ended.
    async fn nudge_within(&mut self, wait: std::time::Duration) -> Option<Option<sources_api::Nudge>> {
        use futures_util::StreamExt;
        tokio::time::timeout(wait, self.nudges.next()).await.ok()
    }

    /// Asserts a nudge comes.
    async fn nudged(&mut self) {
        assert!(matches!(self.nudge_within(EVENT_WAIT).await, Some(Some(_))), "no nudge came");
    }

    /// Waits until the watch has handled every change made so far, by
    /// making a file it's sure to hear of last, then takes the nudges
    /// they made and says how many are taken: the nudges come from a
    /// channel of one, so that's 0 or 1.
    async fn catch_up(&mut self, folder: &Folder) -> usize {
        use futures_util::FutureExt;
        use futures_util::StreamExt;

        self.made += 1;
        let mark = format!("{MARK}{}", self.made);
        std::fs::write(folder.root().join(&mark), b"").unwrap();
        let caught_up = tokio::time::timeout(EVENT_WAIT, async {
            while !self.marks.lock().unwrap().contains(&mark) {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(caught_up.is_ok(), "the watch didn't catch up");
        // The watch nudged for what came before the mark before hearing
        // of it: those nudges are waiting.
        let mut taken = 0;
        while let Some(Some(_)) = self.nudges.next().now_or_never() {
            taken += 1;
        }
        taken
    }
}

/// Waits until the system has told of every change made in `folder` so
/// far, so that none is heard by a watch begun after. macOS numbers each
/// change as its daemon (fseventsd) gets to it, which can be after a watch
/// begun meanwhile, and that watch hears of it, sometimes after changes
/// made later (FSEvents replays what came since the watch began, as notify
/// asks it to). A mark made now is numbered after what came before: once a
/// watch has heard of it, so have they been. The mark is left, as a
/// change made now might be heard by the watch begun next; it's one the
/// watches under test ignore. Each is new, as only a file made is sure to
/// be heard of.
async fn settle(folder: &Folder) {
    static SETTLED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let mark = format!("{MARK}settled-{}", SETTLED.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let heard = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let probe: sources_api::Ignore = {
        let (heard, mark) = (Arc::clone(&heard), mark.clone());
        Arc::new(move |path: &SourcePath, _| {
            if path.as_str() == mark {
                heard.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            true
        })
    };
    let mut nudges = folder.source().watch(probe).unwrap();
    let begun = tokio::time::timeout(EVENT_WAIT, futures_util::StreamExt::next(&mut nudges)).await;
    assert!(matches!(begun, Ok(Some(_))), "the settling watch began");
    std::fs::write(folder.root().join(&mark), b"").unwrap();
    let settled = tokio::time::timeout(EVENT_WAIT, async {
        while !heard.load(std::sync::atomic::Ordering::Relaxed) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(settled.is_ok(), "the folder didn't settle");
}

fn nothing_ignored() -> sources_api::Ignore {
    Arc::new(|_: &SourcePath, _| false)
}

#[tokio::test]
async fn a_folder_made_after_the_watch_began_is_watched() {
    let folder = Folder::new();
    let mut watched = Watched::start(&folder, nothing_ignored()).await;
    watched.catch_up(&folder).await;

    // Both at once, as a copy makes them: on Linux, Extras is watched
    // whether New's event comes before or after it's made.
    std::fs::create_dir_all(folder.root().join("New (2002)/Extras/Behind the Scenes")).unwrap();
    watched.nudged().await;
    watched.catch_up(&folder).await;

    folder.put("New (2002)/Extras/Trailer.mkv", b"new").await;
    watched.nudged().await;
    watched.catch_up(&folder).await;
    folder.put("New (2002)/Extras/Behind the Scenes/Interview.mkv", b"new").await;
    watched.nudged().await;
}

#[tokio::test]
async fn a_folder_removed_and_made_again_is_watched() {
    let folder = Folder::new();
    folder.put("Old (2001)/Extras/Trailer.mkv", b"old").await;
    let mut watched = Watched::start(&folder, nothing_ignored()).await;
    watched.catch_up(&folder).await;

    std::fs::remove_dir_all(folder.root().join("Old (2001)")).unwrap();
    watched.nudged().await;
    watched.catch_up(&folder).await;
    std::fs::create_dir_all(folder.root().join("Old (2001)/Extras")).unwrap();
    watched.nudged().await;
    watched.catch_up(&folder).await;

    folder.put("Old (2001)/Extras/Trailer.mkv", b"new").await;
    watched.nudged().await;
}

#[tokio::test]
async fn changes_the_caller_ignores_are_no_nudge() {
    let folder = Folder::new();
    folder.put("@eaDir/Old (2001).mkv/THUMB.jpg", b"old").await;
    let ignore: sources_api::Ignore = Arc::new(|path: &SourcePath, _| path.names().any(|name| name == "@eaDir"));
    let mut watched = Watched::start(&folder, ignore).await;
    watched.catch_up(&folder).await;

    folder.put("@eaDir/Old (2001).mkv/THUMB_2.jpg", b"new").await;
    folder.put("@eaDir/New (2002).mkv/THUMB.jpg", b"new").await;
    assert_eq!(watched.catch_up(&folder).await, 0);
    // A change it reads is.
    folder.put("Old (2001).mkv", b"old").await;
    watched.nudged().await;
}

#[tokio::test]
async fn what_the_caller_ignores_as_a_file_but_not_as_a_folder() {
    let folder = Folder::new();
    // As downloads still being written are: what's at a path is looked at
    // when the event doesn't say, and a path gone is taken as a file's.
    let ignore: sources_api::Ignore =
        Arc::new(|path: &SourcePath, kind| kind == sources_api::EntryKind::File && path.as_str().ends_with(".part"));
    let mut watched = Watched::start(&folder, ignore).await;
    watched.catch_up(&folder).await;

    folder.put("New (2002).mkv.part", b"new").await;
    folder.remove("New (2002).mkv.part").await;
    assert_eq!(watched.catch_up(&folder).await, 0);

    folder.put("New (2002).mkv.part", b"new").await;
    assert_eq!(watched.catch_up(&folder).await, 0);
    folder.rename("New (2002).mkv.part", "New (2002).mkv").await;
    watched.nudged().await;
    watched.catch_up(&folder).await;

    std::fs::create_dir(folder.root().join("Extras.part")).unwrap();
    watched.nudged().await;
}

#[tokio::test]
async fn a_watch_nudges_once_it_is_watching_and_on_each_change() {
    let folder = Folder::new();
    folder.put("Old (2001)/Old (2001).mkv", b"old").await;
    let source = folder.source();
    assert_eq!(source.capabilities().changes, sources_api::ChangeSupport::Push);
    // What changed before it began isn't known: it nudges once it begins.
    let mut watched = Watched::start(&folder, nothing_ignored()).await;
    watched.catch_up(&folder).await;

    folder.put("New (2002)/New (2002).mkv", b"new").await;
    watched.nudged().await;
    watched.catch_up(&folder).await;

    folder.remove("Old (2001)/Old (2001).mkv").await;
    watched.nudged().await;
}

#[tokio::test]
async fn reading_a_file_is_not_a_change() {
    let folder = Folder::new();
    folder.put("Old (2001)/Old (2001).mkv", b"old").await;
    let source = folder.source();
    let mut watched = Watched::start(&folder, nothing_ignored()).await;
    watched.catch_up(&folder).await;

    let read: Vec<_> =
        source.read(&path("Old (2001)/Old (2001).mkv"), None).await.unwrap().try_collect().await.unwrap();
    assert_eq!(read.concat(), b"old");
    assert!(source.stat(&path("Old (2001)/Old (2001).mkv")).await.unwrap().is_some());
    assert_eq!(watched.catch_up(&folder).await, 0);
}

#[tokio::test]
async fn a_root_that_is_not_there_is_not_watched() {
    let folder = Folder::new();
    let gone = LocalBackend.at(folder.root().join("gone").to_str().unwrap()).unwrap();
    let mut nudges = gone.watch(nothing_ignored()).unwrap();
    let next = tokio::time::timeout(EVENT_WAIT, futures_util::StreamExt::next(&mut nudges)).await;
    assert!(matches!(next, Ok(None)));
}

/// As a file still being copied in is: read to its end, not to the one it
/// had, and no longer in the small pieces a small file is read in.
#[tokio::test]
async fn a_file_that_grows_while_its_read_is_read_whole() {
    let folder = Folder::new();
    let data: Vec<u8> = (0..1_000_000u32).map(|n| (n % 251) as u8).collect();
    folder.put("Heat.mkv", &data[..100]).await;
    let mut stream = folder.source().read(&path("Heat.mkv"), None).await.unwrap();
    let mut read = stream.try_next().await.unwrap().unwrap().to_vec();
    assert_eq!(read, data[..100]);
    folder.put("Heat.mkv", &data).await;
    let mut pieces = 0;
    while let Some(piece) = stream.try_next().await.unwrap() {
        read.extend_from_slice(&piece);
        pieces += 1;
    }
    assert!(read == data, "{} bytes", read.len());
    assert!(pieces < 10, "{pieces} pieces");
}
