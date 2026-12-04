//! A file on the server: read when it's given and again when it changes,
//! never downloaded; refused, with why, when it can't be read.

use places::testing::TestList;
use places::{Change, FileProblem, Maker, Place, PlacesError, Source, State, Updated};

use crate::common::{ip, made, setup, setup_with};

fn file(path: &std::path::Path) -> Change {
    Change { on: Some(true), source: Some(Source::File), file: Some(path.to_string_lossy().into_owned()) }
}

#[tokio::test]
async fn choosing_a_file_waits_for_its_path_then_reads_it_and_downloads_nothing() {
    let s = setup().await;
    s.served.list("2026-12", &TestList::dbip(made("2026-12")));
    let status = s.places.change(Change { on: Some(true), source: Some(Source::File), file: None }).await.unwrap();
    assert_eq!(status.state, State::Waiting, "no path yet, no error");

    let path = s.dir.path().join("GeoLite2-Country.mmdb");
    std::fs::write(&path, TestList::geolite2(made("2026-11")).bytes()).unwrap();
    let status = s.places.change(file(&path)).await.unwrap();
    assert_eq!(status.state, State::Ready);
    assert_eq!(status.file.as_deref(), Some(path.to_str().unwrap()));
    let list = status.list.unwrap();
    assert_eq!(list.maker, Maker::GeoLite2);
    assert_eq!(list.month.map(|m| m.to_string()).as_deref(), Some("2026-11"), "its month, from the file");
    assert!(matches!(s.places.place(ip("81.2.69.142")), Place::Country { code, .. } if code == "GB"));
    assert_eq!(s.places.update().await, Updated::Nothing, "a file is never downloaded over");
    assert!(!s.dir.path().join("places").exists());
}

#[tokio::test]
async fn a_file_that_changes_is_read_again() {
    let s = setup().await;
    let path = s.dir.path().join("countries.mmdb");
    std::fs::write(&path, TestList::dbip(made("2026-11")).bytes()).unwrap();
    s.places.change(file(&path)).await.unwrap();
    assert!(matches!(s.places.place(ip("203.0.113.42")), Place::Country { code, .. } if code == "PT"));
    let changed = TestList::dbip(made("2026-12")).network("203.0.113.0", 24, "FR").network("192.0.2.0", 24, "DE");
    std::fs::write(&path, changed.bytes()).unwrap();
    s.places.check_file().await;
    assert!(matches!(s.places.place(ip("203.0.113.42")), Place::Country { code, .. } if code == "FR"));

    // Half written: the list read before stays, and it says so.
    std::fs::write(&path, b"half a list").unwrap();
    s.places.check_file().await;
    assert_eq!(s.places.status().state, State::Unreadable(FileProblem::NotAList));
    assert!(matches!(s.places.place(ip("203.0.113.42")), Place::Country { .. }));
}

#[tokio::test]
async fn a_file_bosh_cant_read_says_why() {
    let s = setup().await;
    let dir = s.dir.path();
    std::fs::write(dir.join("notes.txt"), TestList::dbip(made("2026-11")).bytes()).unwrap();
    std::fs::write(dir.join("garbage.mmdb"), b"nothing like a list").unwrap();
    std::fs::write(dir.join("empty.mmdb"), TestList::empty(made("2026-11")).bytes()).unwrap();
    std::fs::create_dir(dir.join("folder.mmdb")).unwrap();
    let cases = [
        (dir.join("notes.txt"), FileProblem::NotAllowed),
        (std::path::PathBuf::from("relative/list.mmdb"), FileProblem::NotAllowed),
        (dir.join("missing.mmdb"), FileProblem::Missing),
        (dir.join("folder.mmdb"), FileProblem::Missing),
        (dir.join("garbage.mmdb"), FileProblem::NotAList),
        (dir.join("empty.mmdb"), FileProblem::NotAList),
    ];
    for (path, problem) in cases {
        let status = s.places.change(file(&path)).await.unwrap();
        assert_eq!(status.state, State::Unreadable(problem), "{}", path.display());
        assert_eq!(s.places.place(ip("203.0.113.42")), Place::None);
    }
}

#[tokio::test]
async fn a_file_set_in_the_config_file_is_used_and_cant_be_changed_here() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dbip-country-lite-2026-11.mmdb");
    std::fs::write(&path, TestList::dbip(made("2026-11")).bytes()).unwrap();
    let s = setup_with(Some(path.clone())).await;
    let status = s.places.status();
    assert!(status.on && status.file_from_config);
    assert_eq!(status.source, Source::File);
    assert_eq!(status.state, State::Ready);
    assert!(matches!(s.places.place(ip("203.0.113.42")), Place::Country { .. }));
    let refused = s.places.change(Change { on: Some(false), ..Change::default() }).await;
    assert!(matches!(refused, Err(PlacesError::SetInConfig)));
}

#[tokio::test]
async fn a_file_kept_in_the_places_folder_stays_when_the_choice_leaves_db_ips() {
    let s = setup().await;
    s.served.list("2026-12", &TestList::dbip(made("2026-12")));
    s.places.change(Change { on: Some(true), ..Change::default() }).await.unwrap();
    s.places.update().await;
    let kept = s.dir.path().join("places/GeoLite2-Country.mmdb");
    std::fs::write(&kept, TestList::geolite2(made("2026-11")).bytes()).unwrap();
    let status = s.places.change(file(&kept)).await.unwrap();
    assert_eq!(status.state, State::Ready, "{status:?}");
    assert!(kept.is_file());
    assert!(!s.dir.path().join("places/list.mmdb").exists(), "only the downloaded list goes");
}

#[cfg(unix)]
#[tokio::test]
async fn a_file_bosh_couldnt_open_is_read_once_it_can_be() {
    use std::os::unix::fs::PermissionsExt;
    let s = setup().await;
    let path = s.dir.path().join("countries.mmdb");
    std::fs::write(&path, TestList::dbip(made("2026-11")).bytes()).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&path).is_ok() {
        return; // Running as root, which reads it anyway.
    }
    let status = s.places.change(file(&path)).await.unwrap();
    assert!(matches!(status.state, State::Unreadable(_)), "{status:?}");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    // Its stamp didn't change, but it's read again: by the check, and when
    // given again.
    s.places.check_file().await;
    assert_eq!(s.places.status().state, State::Ready);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    s.places.change(file(&path)).await.unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(s.places.change(file(&path)).await.unwrap().state, State::Ready, "the same path, given again");
}
