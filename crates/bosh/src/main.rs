//! The `bosh` program: the server, and its commands
//! ([ops.md](../../../specs/ops.md#the-command-line)).
//!
//! Phase 0 starts here: only `--version` works so far.

use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    // `args_os`, as `args` panics on an argument that isn't valid Unicode.
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let Some(args) = args.iter().map(|a| a.to_str()).collect::<Option<Vec<_>>>() else {
        eprintln!("bosh: an argument isn't valid Unicode; try `bosh --help`");
        return ExitCode::from(2);
    };
    match args.as_slice() {
        ["--version" | "-V"] => {
            println!("bosh {VERSION}");
            ExitCode::SUCCESS
        }
        ["--help" | "-h"] => {
            println!("bosh {VERSION}\n\nUsage: bosh [run]\n       bosh --version");
            ExitCode::SUCCESS
        }
        [] | ["run"] => {
            eprintln!("bosh {VERSION}: the server isn't built yet");
            ExitCode::FAILURE
        }
        [other, ..] => {
            eprintln!("bosh: unknown command `{other}`; try `bosh --help`");
            ExitCode::from(2)
        }
    }
}
