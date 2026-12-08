//! For the tests that check each copy of a piece of SQL every query must
//! have alike ([`crate::RULES_SQL`], [`crate::WATCH_SQL`]): this crate's
//! sources, and SQL with its white space evened out.

use std::path::Path;

/// Every source file in this crate's `src`, its folders' too, by file
/// name: read from the folder rather than listed, so a new file's queries
/// are checked too.
pub(crate) fn sources() -> Vec<(String, String)> {
    let mut sources = Vec::new();
    read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut sources);
    sources.sort();
    sources
}

fn read(folder: &Path, sources: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(folder).expect("the crate's sources") {
        let path = entry.expect("a source file").path();
        if path.is_dir() {
            read(&path, sources);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            sources.push((name, std::fs::read_to_string(&path).expect("a source file's text")));
        }
    }
}

/// `sql` with each run of white space as one space.
pub(crate) fn squashed(sql: &str) -> String {
    let mut out = String::new();
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            while chars.peek().is_some_and(|c| c.is_whitespace()) {
                chars.next();
            }
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}
