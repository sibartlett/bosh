//! The `bosh` program: the server, and its commands
//! ([ops.md](../../../specs/ops.md#the-command-line)).
//!
//! Phase 0 starts here: only `--version` works so far.

use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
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
