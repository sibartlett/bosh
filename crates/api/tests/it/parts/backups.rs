use std::path::Path;

use api::testing::backups::{change_data, hh_mm, parse_hh_mm, upload_path};

#[test]
fn a_restores_events_say_its_keys_once_known() {
    let told = |stage, keys| {
        serde_json::Value::Object(change_data(backups::Change::Restore(backups::Restoring { stage, keys })))
    };
    assert_eq!(told(backups::RestoreStage::Checking, None), serde_json::json!({ "restore": "checking" }));
    assert_eq!(
        told(backups::RestoreStage::Unlocking, Some(true)),
        serde_json::json!({ "restore": "unlocking", "keys": true })
    );
    assert_eq!(told(backups::RestoreStage::Failed, None), serde_json::json!({ "restore": "failed" }));
    assert_eq!(
        told(backups::RestoreStage::Copying, Some(true)),
        serde_json::json!({ "restore": "copying", "keys": true })
    );
    assert_eq!(
        told(backups::RestoreStage::Ready, Some(false)),
        serde_json::json!({ "restore": "ready", "keys": false })
    );
}

#[test]
fn times_of_day() {
    assert_eq!(parse_hh_mm("03:00"), Some(180));
    assert_eq!(parse_hh_mm("23:59"), Some(1439));
    for bad in ["24:00", "3:00", "03:60", "0300", "03:00:00", ""] {
        assert_eq!(parse_hh_mm(bad), None, "{bad}");
    }
    assert_eq!(hh_mm(185), "03:05");
}

#[test]
fn upload_ids_are_never_paths() {
    let data = Path::new("/data");
    assert!(upload_path(data, "0193b2d47c1e7a519f0e3c2a1b4d5e6f").is_some());
    for bad in ["", "../x", "a/b", "abc.backup", "g1"] {
        assert!(upload_path(data, bad).is_none(), "{bad}");
    }
}
