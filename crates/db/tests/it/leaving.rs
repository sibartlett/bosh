//! What a test's process says as it ends, once it has a database: on Windows
//! `db::migrated` has it end sooner than it would.

#![allow(clippy::unwrap_used)]

use std::process::{Command, Output};

/// Runs one of the tests below in a process of its own.
fn run(test: &str) -> Output {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", "--ignored", "--nocapture", test]).output().unwrap()
}

#[test]
fn a_test_with_a_database_says_whether_it_passed() {
    let passed = run("leaving::passes");
    assert!(passed.status.success(), "{passed:?}");
    assert!(String::from_utf8_lossy(&passed.stdout).contains("1 passed"), "{passed:?}");
    for failing in ["leaving::panics", "leaving::returns_an_error"] {
        let failed = run(failing);
        assert_eq!(failed.status.code(), Some(101), "{failed:?}");
        assert!(String::from_utf8_lossy(&failed.stdout).contains("1 failed"), "{failed:?}");
    }
}

async fn with_a_database() {
    let dir = tempfile::tempdir().unwrap();
    db::migrated(&dir.path().join("bosh.db")).await;
}

#[tokio::test]
#[ignore = "run by the test above"]
async fn passes() {
    with_a_database().await;
}

#[tokio::test]
#[ignore = "run by the test above, which expects it to fail"]
async fn panics() {
    with_a_database().await;
    panic!("on purpose");
}

#[tokio::test]
#[ignore = "run by the test above, which expects it to fail"]
async fn returns_an_error() -> Result<(), String> {
    with_a_database().await;
    Err("on purpose".into())
}
