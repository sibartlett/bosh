// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/transcoder/build.rs (https://github.com/pley-media-server/pley, commit
// 3eb451cce), Copyright (c) 2026 the Pley authors.

//! The commit the build is made from (`BOSH_COMMIT`, shown beside the version),
//! and on Windows the version information Explorer and Task Manager show.
//! (Pley's icon isn't brought; Bosh's comes with the design pass.)

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let commit = commit();
    println!("cargo:rustc-env=BOSH_COMMIT={commit}");
    windows_resources(&commit);
}

fn windows_resources(commit: &str) {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let numeric: Vec<&str> = version.split(['.', '-', '+']).take(3).collect();
    let [major, minor, patch] = [0, 1, 2].map(|i| numeric.get(i).and_then(|n| n.parse::<u16>().ok()).unwrap_or(0));
    let rc = format!(
        r#"1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "the Bosh authors"
      VALUE "FileDescription", "Bosh transcoder"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "bosh-transcoder"
      VALUE "LegalCopyright", "Copyright (c) 2026 the Bosh authors and the Pley authors"
      VALUE "OriginalFilename", "bosh-transcoder.exe"
      VALUE "ProductName", "Bosh"
      VALUE "ProductVersion", "{version} ({commit})"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("bosh-transcoder.rc");
    std::fs::write(&out, rc).expect("writing bosh-transcoder.rc");
    // A missing resource compiler only costs the version information, not the build.
    if let Err(err) = embed_resource::compile(&out, embed_resource::NONE).manifest_optional() {
        println!("cargo:warning=could not embed the Windows resources: {err}");
    }
}

/// `BOSH_COMMIT` when set (builds without the repository, such as Docker's),
/// else this repository's short hash, else "unknown". Rebuilt when HEAD moves.
fn commit() -> String {
    println!("cargo:rerun-if-env-changed=BOSH_COMMIT");
    if let Some(given) = env::var("BOSH_COMMIT").ok().map(|c| c.trim().to_owned()).filter(|c| !c.is_empty()) {
        return given.chars().take(9).collect();
    }
    // Only this repository's: git looks in the folders above too, and a
    // source archive can be unpacked inside another.
    if !Path::new("../../.git").exists() {
        // Said, or a build cache shared between folders gives this answer
        // to a build of the repository too. A file that isn't there counts
        // as changed, so each such build asks again.
        println!("cargo:rerun-if-changed=../../.git");
        return "unknown".into();
    }
    let Some(commit) = git(&["rev-parse", "--short=9", "HEAD"]) else {
        // Git can't read it, or isn't installed: asked again at every build,
        // as a file that isn't there counts as changed.
        println!("cargo:rerun-if-changed=../../.git/unread");
        return "unknown".into();
    };
    // Built again when HEAD moves, which its log notes each time, or the list
    // of a reftable repository's tables. Where logs are off, its branch's
    // file does, or the folder that file will be in: never a file that isn't
    // there (`packed-refs` in a new repository).
    let path = |name: &str| git(&["rev-parse", "--git-path", name]).map(PathBuf::from);
    let log = ["logs/HEAD", "reftable/tables.list"].into_iter().filter_map(path).find(|log| log.exists());
    let moves = log.or_else(|| {
        let branch = path(&git(&["symbolic-ref", "-q", "HEAD"])?)?;
        branch.ancestors().find(|p| p.exists()).map(Path::to_owned)
    });
    for watched in path("HEAD").into_iter().chain(moves) {
        println!("cargo:rerun-if-changed={}", watched.display());
    }
    commit
}

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok().filter(|out| out.status.success())?;
    String::from_utf8(out.stdout).ok().map(|s| s.trim().to_owned())
}
