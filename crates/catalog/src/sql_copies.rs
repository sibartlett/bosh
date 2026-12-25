//! For the tests that check each copy of a piece of SQL every query must
//! have alike ([`crate::RULES_SQL`], [`crate::WATCH_SQL`], a language's
//! lookup): this crate's sources, and SQL with its white space evened out.

use std::path::Path;

/// Every source file in this crate's `src`, its folders' too, by its path
/// there (`access.rs`): read from the folder rather than listed, so a new
/// file's queries are checked too.
pub(crate) fn sources() -> Vec<(String, String)> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sources = Vec::new();
    read(&src, &src, &mut sources);
    sources.sort();
    sources
}

fn read(src: &Path, folder: &Path, sources: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(folder).expect("the crate's sources") {
        let entry = entry.expect("a source file");
        let path = entry.path();
        // A link isn't followed, so one back up the tree can't loop.
        if entry.file_type().expect("a source file's type").is_dir() {
            read(src, &path, sources);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let name = path.strip_prefix(src).unwrap_or(&path).to_string_lossy().replace('\\', "/");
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

/// `sql` with each run of white space as one space, and each numbered
/// parameter as `?R`.
pub(crate) fn unnumbered(sql: &str) -> String {
    let sql = squashed(sql);
    let mut out = String::new();
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '?' && chars.peek().is_some_and(char::is_ascii_digit) {
            while chars.next_if(char::is_ascii_digit).is_some() {}
            out.push('R');
        }
    }
    out
}

mod tests {
    use super::{sources, squashed};

    /// A show's newest episode is the first that counts, read by date from
    /// the newest back. The statistics Bosh gathers read only an index's
    /// first thousand entries, which may all be movies, each its own root:
    /// SQLite then takes a show to have one episode, and reads and compares
    /// them all.
    #[test]
    fn a_shows_newest_episode_is_read_by_date() {
        let newest = "SELECT MAX(e.date) FROM works e ";
        let mut seen = 0;
        for (file, source) in sources().into_iter().filter(|(file, _)| file != "sql_copies.rs") {
            let source = squashed(&source);
            for rest in source.split(newest).skip(1).filter(|rest| !rest.starts_with("JOIN ")) {
                seen += 1;
                assert!(rest.starts_with("INDEXED BY works_by_root_date WHERE"), "{file}: {newest}names no index");
            }
        }
        assert!(seen > 2, "{seen} found");
    }
}
