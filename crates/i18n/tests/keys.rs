//! The catalogs and the code agree (GEN-4): every key the server's crates
//! use is in the English catalog, every key in it is used, and the errors
//! people read are made from keys, never words written into the code.
//!
//! Keys are found as string literals that start with one of the catalog's
//! top-level names (`"errors.notFound"`); words are found where they're
//! passed straight to the constructors below. A key built at run time, or
//! words passed through a variable, isn't seen: the types close most of
//! that (an error's message is an [`i18n::Text`], which only a key makes).

#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use regex::Regex;

/// Where words go that people read: each pattern's first group is a
/// literal that must be a key.
const CONSTRUCTORS: &[&str] = &[
    // The server's API: `ApiError::new(ErrorCode::X, "…")`.
    r#"ApiError::new\(\s*ErrorCode::\w+,\s*"([^"]*)""#,
    // `ApiError::invalid("field", "…")`, and the helpers named `invalid`
    // in the API and the catalog.
    r#"\binvalid\(\s*"[^"]*",\s*"([^"]*)""#,
    r#"Invalid \{\s*field:\s*"[^"]*",\s*why:\s*"([^"]*)""#,
    r#"\bText::new\(\s*"([^"]*)""#,
    r#"\bText::from\(\s*"([^"]*)""#,
    // The Jellyfin-compatible API's plain-text errors.
    r#"JfError::\w+\(\s*"([^"]*)""#,
    // Looking words up by hand.
    r#"\.t\(\s*"([^"]*)""#,
    r#"\bt_with\(\s*"([^"]*)""#,
];

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// Every Rust file of the server's crates but this one, whose own tests
/// look words up.
fn sources() -> Vec<(PathBuf, String)> {
    fn walk(dir: &Path, into: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, into);
            } else if path.extension().is_some_and(|e| e == "rs") {
                into.push(path);
            }
        }
    }
    let mut files = Vec::new();
    let crates = workspace().join("crates");
    for entry in std::fs::read_dir(&crates).unwrap().flatten() {
        if entry.file_name() != "i18n" {
            walk(&entry.path(), &mut files);
        }
    }
    files.sort();
    assert!(files.len() > 50, "the crates' sources weren't found under {}", crates.display());
    files.into_iter().map(|path| (path.clone(), std::fs::read_to_string(&path).unwrap())).collect()
}

fn english() -> BTreeSet<&'static str> {
    i18n::english_keys().collect()
}

/// A key, or the base of a key whose words depend on a count.
fn known(keys: &BTreeSet<&str>, key: &str) -> bool {
    keys.contains(key) || keys.contains(format!("{key}_one").as_str())
}

/// The literals in `sources` that look like keys: they start with one of
/// the catalog's top-level names.
fn keys_used(sources: &[(PathBuf, String)], keys: &BTreeSet<&str>) -> BTreeSet<(String, PathBuf)> {
    let tops: BTreeSet<&str> = keys.iter().filter_map(|key| key.split('.').next()).collect();
    let alternatives: Vec<String> = tops.iter().map(|top| regex::escape(top)).collect();
    let literal = Regex::new(&format!(r#""((?:{})\.[A-Za-z0-9_.]+)""#, alternatives.join("|"))).unwrap();
    let mut used = BTreeSet::new();
    for (path, text) in sources {
        for found in literal.captures_iter(text) {
            used.insert((found[1].to_owned(), path.clone()));
        }
    }
    used
}

fn short(path: &Path) -> String {
    path.strip_prefix(workspace()).unwrap_or(path).display().to_string()
}

#[test]
fn every_key_used_is_in_english() {
    let keys = english();
    let missing: Vec<String> = keys_used(&sources(), &keys)
        .into_iter()
        .filter(|(key, _)| !known(&keys, key))
        .map(|(key, path)| format!("{key} ({})", short(&path)))
        .collect();
    assert!(missing.is_empty(), "keys used but not in crates/i18n/locales/en.json: {missing:#?}");
}

#[test]
fn every_english_key_is_used() {
    let keys = english();
    let used: BTreeSet<String> = keys_used(&sources(), &keys).into_iter().map(|(key, _)| key).collect();
    let unused: Vec<&str> = keys
        .iter()
        .copied()
        .filter(|key| {
            let base = key.strip_suffix("_one").or_else(|| key.strip_suffix("_other")).unwrap_or(key);
            !used.contains(base)
        })
        .collect();
    assert!(unused.is_empty(), "keys in crates/i18n/locales/en.json that no code uses: {unused:#?}");
}

#[test]
fn errors_are_made_from_keys_not_words() {
    let keys = english();
    let constructors: Vec<Regex> = CONSTRUCTORS.iter().map(|pattern| Regex::new(pattern).unwrap()).collect();
    let mut words = Vec::new();
    for (path, text) in sources() {
        for constructor in &constructors {
            for found in constructor.captures_iter(&text) {
                if !known(&keys, &found[1]) {
                    words.push(format!("{:?} ({})", &found[1], short(&path)));
                }
            }
        }
    }
    assert!(
        words.is_empty(),
        "words written into the code where a key of crates/i18n/locales/en.json goes: {words:#?}"
    );
}

#[test]
fn the_checks_see_words_and_keys() {
    let keys = english();
    let sample = (
        PathBuf::from("sample.rs"),
        r#"ApiError::new(ErrorCode::NotFound, "There's nothing here.");
           ApiError::new(ErrorCode::NotFound, "errors.notFound");
           invalid("name", "it's empty");"#
            .to_owned(),
    );
    let used: Vec<String> = keys_used(std::slice::from_ref(&sample), &keys).into_iter().map(|(k, _)| k).collect();
    assert_eq!(used, ["errors.notFound"]);
    let constructors: Vec<Regex> = CONSTRUCTORS.iter().map(|pattern| Regex::new(pattern).unwrap()).collect();
    let literals: Vec<&str> =
        constructors.iter().flat_map(|c| c.captures_iter(&sample.1).map(|m| m.get(1).unwrap().as_str())).collect();
    assert!(literals.contains(&"There's nothing here.") && literals.contains(&"it's empty"), "{literals:?}");
}
