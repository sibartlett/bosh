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
    // Why a cast failed or was refused, as keys.
    r#"CastError::(?:Failed|Invalid)\(\s*"([^"]*)""#,
    // The remote control socket's refusals.
    r#"RemoteOut::error\(\s*[\w.]+,\s*\w+,\s*ErrorCode::\w+,\s*"([^"]*)""#,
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

/// An integration's settings schema (`fn config_schema`) gives each
/// `title` and `description` as a key, which the API words as it serves
/// the schema: a word written there would reach people as it is.
#[test]
fn settings_schemas_are_made_from_keys_not_words() {
    let keys = english();
    let labelled = Regex::new(r#""(?:title|description)"\s*:\s*"([^"]*)""#).unwrap();
    let mut words = Vec::new();
    let mut schemas = Vec::new();
    for (path, text) in sources() {
        if !text.contains("fn config_schema") {
            continue;
        }
        for (i, found) in labelled.captures_iter(&text).enumerate() {
            if i == 0 {
                schemas.push(short(&path));
            }
            if !known(&keys, &found[1]) {
                words.push(format!("{:?} ({})", &found[1], short(&path)));
            }
        }
    }
    // TMDB's schema has a title: one the check can't see is a check that
    // no longer works.
    assert!(
        schemas.iter().any(|path| path.contains("metadata-tmdb")),
        "TMDB's settings schema wasn't found among {schemas:?}"
    );
    assert!(
        words.is_empty(),
        "words written into a settings schema where a key of crates/i18n/locales/en.json goes: {words:#?}"
    );
}

/// What follows a key in the code up to the end of what it's part of: the
/// call chain it starts (`Text::new("…").with("a", …)`), the list it's in
/// (`t_with(…, "…", &[("a", …)])`), the struct it's a field of (`why:
/// "…", most: …`) or the match arm it ends (`… => "…",`). It ends at a `,`
/// or `;` once the brackets the key is in are closed (at a `,` beside it
/// too, for an arm), or at a `}`. String literals and comments are passed
/// over whole.
fn statement<'a>(before: &str, after: &'a str) -> &'a str {
    let arm = before.trim_end().ends_with("=>");
    let bytes = after.as_bytes();
    let mut depth = 0i32;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                at += 1;
                while at < bytes.len() && bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                while at < bytes.len() && bytes[at] != b'\n' {
                    at += 1;
                }
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at = after[at..].find("*/").map_or(bytes.len(), |end| at + end + 1);
            }
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b',' | b';' if depth < 0 || (arm && depth == 0) => return &after[..at],
            b'}' | b'{' | b';' if depth <= 0 => return &after[..at],
            _ => {}
        }
        at += 1;
    }
    after
}

/// Each `{{name}}` in a key's English words is given where the key is
/// used: its name is a literal soon after the key (`.with("name", …)`,
/// `&[("name", …)]`) or a field beside it that the API puts in
/// (`why: "…", most: …`), or `{{count}}`'s a count. A name renamed in the
/// catalog or the code would otherwise show people `{{name}}`.
#[test]
fn every_name_in_the_words_is_given_where_the_key_is_used() {
    let keys = english();
    // With how it's written, if it says (`{{name, possessive}}`).
    let names = Regex::new(r"\{\{\s*(\w+)\s*(?:,[^}]*)?\}\}").unwrap();
    let sources = sources();
    let mut missing = Vec::new();
    for key in &keys {
        let base = key.strip_suffix("_one").or_else(|| key.strip_suffix("_other")).unwrap_or(key);
        let wanted: BTreeSet<String> =
            names.captures_iter(&i18n::t("en", key)).map(|found| found[1].to_owned()).collect();
        if wanted.is_empty() {
            continue;
        }
        // A name is given as a literal (`.with("a", …)`, `("a", …)`), or
        // as a field beside a key that's a field itself (`why: "…", a: …`).
        let given: Vec<(String, Regex, Regex)> = wanted
            .iter()
            .map(|name| {
                let literal = Regex::new(&format!(r#""{name}""#)).unwrap();
                let field = Regex::new(&format!(r"^\s*,(?:[^,]*,)*?\s*{name}\s*:([^:]|$)")).unwrap();
                (name.clone(), literal, field)
            })
            .collect();
        let literal = format!("\"{base}\"");
        for (path, text) in &sources {
            for (at, _) in text.match_indices(&literal) {
                let before = &text[..at];
                let window = statement(before, &text[at + literal.len()..]);
                let a_field = before.trim_end().ends_with(':');
                for (name, literal, field) in &given {
                    let found = if name == "count" {
                        // `.count(n)` after the key, or `t_count(…, "…", n, …)`
                        // around it.
                        let call = &before[before.floor_char_boundary(before.len().saturating_sub(80))..];
                        window.contains(".count(") || call.contains("t_count(")
                    } else {
                        literal.is_match(window) || (a_field && field.is_match(window))
                    };
                    if !found {
                        missing.push(format!("{key}: {{{{{name}}}}} ({})", short(path)));
                    }
                }
            }
        }
    }
    assert!(missing.is_empty(), "names in the words that aren't given where the key is used: {missing:#?}");
}

/// Whose something is goes through `possessive`, never a name and an 's of
/// its own ("Kids's"), and nothing else is asked of a name: `fill` leaves
/// what it doesn't know as it is, for people to read.
#[test]
fn whose_something_is_goes_through_possessive() {
    let own = Regex::new(r"\}\}['’]").unwrap();
    let formatted = Regex::new(r"\{\{[^},]*,([^}]*)\}\}").unwrap();
    let wrong: Vec<&str> = english()
        .into_iter()
        .filter(|key| {
            let words = i18n::t("en", key);
            own.is_match(&words) || formatted.captures_iter(&words).any(|found| found[1].trim() != "possessive")
        })
        .collect();
    assert!(wrong.is_empty(), "entries that write whose something is themselves, or a format there isn't: {wrong:#?}");
}

#[test]
fn a_keys_statement_ends_where_it_does() {
    let call = "Text::new(";
    assert_eq!(
        statement(
            call,
            r#").with("name", name),
        SettingsError::Missing(name) => Text::new("x").with("name", name),"#
        ),
        r#").with("name", name)"#
    );
    assert_eq!(statement("t_with(l, ", r#", &[("library", &library.name)]);"#), r#", &[("library", &library.name)])"#);
    assert_eq!(statement("why: ", ", most: STREAMS_AT_MOST });"), ", most: STREAMS_AT_MOST ");
    assert_eq!(statement("A => ", r#", B => Text::new("x").with("name", n) }"#), "", "an arm ends at its comma");
    assert_eq!(
        statement(call, r#").with("a", "x(").with("b", format!("{b}")); later("name")"#),
        r#").with("a", "x(").with("b", format!("{b}"))"#,
        "brackets in literals don't count"
    );
    assert_eq!(statement(call, ") // (see\n.with(\"a\", a);"), ") // (see\n.with(\"a\", a)");
}

#[test]
fn the_checks_see_words_and_keys() {
    let keys = english();
    let sample = (
        PathBuf::from("sample.rs"),
        r#"ApiError::new(ErrorCode::NotFound, "There's nothing here.");
           ApiError::new(ErrorCode::NotFound, "errors.notFound");
           invalid("name", "it's empty");
           RemoteOut::error(self.language, None, ErrorCode::Conflict, "Close one first.");"#
            .to_owned(),
    );
    let used: Vec<String> = keys_used(std::slice::from_ref(&sample), &keys).into_iter().map(|(k, _)| k).collect();
    assert_eq!(used, ["errors.notFound"]);
    let constructors: Vec<Regex> = CONSTRUCTORS.iter().map(|pattern| Regex::new(pattern).unwrap()).collect();
    let literals: Vec<&str> =
        constructors.iter().flat_map(|c| c.captures_iter(&sample.1).map(|m| m.get(1).unwrap().as_str())).collect();
    for words in ["There's nothing here.", "it's empty", "Close one first."] {
        assert!(literals.contains(&words), "{words:?} isn't seen in {literals:?}");
    }
}
