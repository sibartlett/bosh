//! The commit the server is built from, for `GET /api/v1/server`
//! ([api.md](../../specs/api.md#versions)), so a timing or a bug report
//! names its build. Read here, in the small crate everything links into,
//! so a new commit doesn't build the API again.

use std::env;
use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=BOSH_COMMIT");
    // Not `BOSH_COMMIT` itself, which rustc sees as it was given.
    if let Some(commit) = commit() {
        println!("cargo:rustc-env=BOSH_BUILT_FROM={commit}");
    }
}

/// `BOSH_COMMIT` when set (builds without the repository, such as
/// Docker's, which say `unknown` when they weren't told), else what git
/// says; nine characters of it, as the transcoder's build says it. `None`
/// without either: the build goes on.
fn commit() -> Option<String> {
    let given = env::var("BOSH_COMMIT").ok().map(|c| c.trim().to_owned());
    let commit = given.filter(|c| !matches!(c.as_str(), "" | "unknown")).or_else(from_git)?;
    Some(commit.chars().take(9).collect())
}

fn from_git() -> Option<String> {
    // Only this repository's: git looks in the folders above too, and a
    // source archive can be unpacked inside another.
    if !Path::new("../../.git").exists() {
        return None;
    }
    // Built again when HEAD moves, which its log notes each time; where logs
    // are off, its branch's file does, once it has one. A file that isn't
    // there would count as changed at every build.
    let branch = git(&["symbolic-ref", "-q", "HEAD"]);
    for watched in ["HEAD", "logs/HEAD"].into_iter().chain(branch.as_deref()) {
        if let Some(path) = git(&["rev-parse", "--git-path", watched]).filter(|p| Path::new(p).exists()) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    git(&["rev-parse", "HEAD"])
}

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok().filter(|out| out.status.success())?;
    String::from_utf8(out.stdout).ok().map(|s| s.trim().to_owned())
}
