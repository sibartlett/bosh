// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/server/src/i18n.rs (https://github.com/pley-media-server/pley,
// commit 63a0e7d90), Copyright (c) 2026 the Pley authors.

//! The words the server writes for people (errors' messages, Home's row
//! titles, why a field failed its check), in the languages it has
//! ([overview.md](../../../specs/overview.md), GEN-4).
//!
//! The catalogs are `locales/<language>.json`, in the format of i18next's,
//! which the web client is to use too: nested keys, `{{name}}` for what goes
//! in (`{{name, possessive}}` for whose something is, in English's), and
//! `_one`/`_other` after a key whose words depend on a count. They are
//! built into the binary. A word missing from one falls back to
//! English. Bosh is in American English until version 1, so English is the
//! only catalog for now.
//!
//! The language a request is answered in is its profile's own (the
//! server's where it chose none), else the one it chose for where Bosh
//! isn't in its own, else the first one the device asks for
//! (`Accept-Language`), each where the server has it; else the server's
//! language (Settings → Server), else English
//! ([api.md](../../../specs/api.md#languages)). The API chooses it once per
//! request; this crate only matches and looks up.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

/// The languages the server has; English first, the fallback.
pub const LANGUAGES: [&str; 1] = ["en"];

/// The language every word falls back to.
pub const ENGLISH: &str = "en";

type Catalog = HashMap<String, String>;

static CATALOGS: LazyLock<HashMap<&'static str, Catalog>> = LazyLock::new(|| {
    let sources = [("en", include_str!("../locales/en.json"))];
    sources
        .into_iter()
        .map(|(language, json)| {
            // A catalog that isn't JSON fails `catalogs_are_json`; here it
            // shows its keys rather than stopping the server.
            let value: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
            let mut catalog = Catalog::new();
            flatten("", &value, &mut catalog);
            (language, catalog)
        })
        .collect()
});

/// `{"a": {"b": "x"}}` → `"a.b" = "x"`.
fn flatten(prefix: &str, value: &serde_json::Value, into: &mut Catalog) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                let key = if prefix.is_empty() { key.clone() } else { format!("{prefix}.{key}") };
                flatten(&key, value, into);
            }
        }
        serde_json::Value::String(text) => {
            into.insert(prefix.to_owned(), text.clone());
        }
        _ => {}
    }
}

/// The language the server has for `code` ("en-US" → "en"), if any.
pub fn supported(code: &str) -> Option<&'static str> {
    let code = code.trim().to_ascii_lowercase();
    let base = code.split(['-', '_']).next()?;
    LANGUAGES.into_iter().find(|language| *language == base)
}

/// The first language of an `Accept-Language` header, by weight, that the
/// server has.
pub fn from_accept_language(value: &str) -> Option<&'static str> {
    let mut asked: Vec<(f32, usize, &str)> = value
        .split(',')
        .take(32)
        .enumerate()
        .filter_map(|(i, part)| {
            let mut pieces = part.split(';');
            let tag = pieces.next()?.trim();
            // `q` in any case (RFC 9110's parameter names are).
            let weight = pieces
                .find_map(|p| p.split_once('=').filter(|(name, _)| name.trim().eq_ignore_ascii_case("q")))
                .map_or(Some(1.0), |(_, q)| q.trim().parse::<f32>().ok())?;
            (weight > 0.0).then_some((weight, i, tag))
        })
        .collect();
    // Heaviest first; the order given among equals.
    asked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    asked.into_iter().find_map(|(_, _, tag)| supported(tag))
}

/// The language a request asks for itself, of those the server has
/// (web.md#languages): its profile's own (`own`: its language, else the
/// server's); else the one the profile chose for when Bosh isn't in its
/// own (`interface`); else its device's (`accept_language`, the header's
/// value). `None` leaves it to the server's language ([`ServerLanguage`]).
pub fn asked(own: Option<&str>, interface: Option<&str>, accept_language: Option<&str>) -> Option<&'static str> {
    own.and_then(supported)
        .or_else(|| interface.and_then(supported))
        .or_else(|| accept_language.and_then(from_accept_language))
}

/// The server's language as the catalogs have it, once read: shared by the
/// API and the Jellyfin-compatible API, and forgotten when Settings →
/// Server changes it. Cheap to clone.
///
/// There's one per server, made by [`ServerLanguage::new`] and handed out
/// by clones: a second would keep a language the first forgot. It has no
/// `Default`, so none is made in passing (by a derived `Default` of what
/// holds one):
///
/// ```compile_fail
/// let _ = i18n::ServerLanguage::default();
/// ```
#[derive(Clone)]
pub struct ServerLanguage(Arc<Mutex<Cached>>);

#[derive(Default)]
struct Cached {
    /// Once read: the server's language, where the server has it.
    language: Option<Option<&'static str>>,
    /// One more at each [`ServerLanguage::forget`]: a read that began
    /// before it isn't kept.
    generation: u64,
}

/// A read of the server's language under way: see [`ServerLanguage::get`].
#[must_use]
pub struct Reading {
    generation: u64,
}

impl ServerLanguage {
    /// The server's one: the API makes it (`api::Api::new`) and hands it
    /// out (`Api::server_language`). Anything else that needs it is given
    /// that one, never one of its own.
    #[allow(clippy::new_without_default, reason = "no Default, so none is made in passing")]
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Cached::default())))
    }

    /// The language, if it's been read since it last changed: none where
    /// the server hasn't its words (English stands in); else what to give
    /// [`ServerLanguage::read`] once the setting is read.
    pub fn get(&self) -> Result<Option<&'static str>, Reading> {
        let cached = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        cached.language.ok_or(Reading { generation: cached.generation })
    }

    /// The language for `setting`, the server's language as saved, where
    /// the server has its words: kept, unless it changed while it was read.
    pub fn read(&self, reading: Reading, setting: &str) -> Option<&'static str> {
        let language = supported(setting);
        let mut cached = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if cached.generation == reading.generation {
            cached.language = Some(language);
        }
        language
    }

    /// The language, as [`ServerLanguage::get`], read from `setting` (the
    /// server's language as saved) when it isn't known; `setting`'s error
    /// when it can't be.
    pub async fn get_or_read<E>(
        &self,
        setting: impl std::future::Future<Output = Result<String, E>>,
    ) -> Result<Option<&'static str>, E> {
        match self.get() {
            Ok(language) => Ok(language),
            Err(reading) => Ok(self.read(reading, &setting.await?)),
        }
    }

    /// Reads it again next time: the setting changed.
    pub fn forget(&self) {
        let mut cached = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        cached.language = None;
        cached.generation += 1;
    }
}

/// The words for `key` in `language`, English's where it has none, or the
/// key itself where neither has it.
pub fn t(language: &str, key: &str) -> String {
    lookup(language, key).unwrap_or(key).to_owned()
}

/// [`t`], with each `{{name}}` replaced by its value.
pub fn t_with(language: &str, key: &str, values: &[(&str, &str)]) -> String {
    fill(t(language, key), values)
}

/// [`t_with`] for words that depend on `count` (`{{count}}` in them):
/// `key_one` or `key_other`, as the language counts.
pub fn t_count(language: &str, key: &str, count: u64, values: &[(&str, &str)]) -> String {
    // Each language's rule joins as its catalog does; English's is
    // "one" for 1 alone.
    let one = count == 1;
    let key = format!("{key}_{}", if one { "one" } else { "other" });
    let count = count.to_string();
    let mut all = vec![("count", count.as_str())];
    all.extend_from_slice(values);
    t_with(language, &key, &all)
}

/// Puts each value where its `{{name}}` is, in one pass, as i18next does:
/// a value is never read again for names of its own. A name not given is
/// left as it is, as is one asked for in a way there isn't.
fn fill(text: String, values: &[(&str, &str)]) -> String {
    if values.is_empty() {
        return text;
    }
    let mut filled = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(start) = rest.find("{{") {
        filled.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            rest = &rest[start..];
            break;
        };
        let (name, format) = match after[..end].split_once(',') {
            Some((name, format)) => (name.trim(), Some(format.trim())),
            None => (after[..end].trim(), None),
        };
        match (values.iter().find(|(given, _)| *given == name), format) {
            (Some((_, value)), None) => filled.push_str(value),
            (Some((_, value)), Some("possessive")) => {
                filled.push_str(value);
                filled.push_str(possessive_ending(value));
            }
            _ => filled.push_str(&rest[start..start + 2 + end + 2]),
        }
        rest = &after[end + 2..];
    }
    filled.push_str(rest);
    filled
}

/// What makes `name` whose something is, by the web client's rule
/// (`possessive`, web/src/i18n.ts): "Priya's", and "Kids'" for a name
/// ending in s. Only English's entries ask for it: another language words
/// it its own way.
fn possessive_ending(name: &str) -> &'static str {
    if name.ends_with(['s', 'S']) { "'" } else { "'s" }
}

fn lookup(language: &str, key: &str) -> Option<&'static str> {
    let catalogs = &*CATALOGS;
    catalogs
        .get(language)
        .and_then(|catalog| catalog.get(key))
        .or_else(|| catalogs.get(ENGLISH)?.get(key))
        .map(String::as_str)
}

/// Every key of the English catalog, for the checks that each one is used
/// and each one used is there.
pub fn english_keys() -> impl Iterator<Item = &'static str> {
    CATALOGS.get(ENGLISH).into_iter().flat_map(|catalog| catalog.keys().map(String::as_str))
}

/// Words to write later, in a language not known yet: a key and what goes
/// in it. Errors are made deep in a request and written once its language
/// is known; [`fmt::Display`] writes them in English, for logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    key: &'static str,
    values: Vec<(&'static str, Value)>,
    count: Option<u64>,
}

/// What goes in a [`Text`]: as it is, or words written in the same
/// language.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    Plain(String),
    Words(Text),
}

impl Text {
    /// The words for `key`, a key of the catalogs.
    pub fn new(key: &'static str) -> Self {
        Self { key, values: Vec::new(), count: None }
    }

    /// Puts `value` where `{{name}}` is.
    pub fn with(mut self, name: &'static str, value: impl fmt::Display) -> Self {
        self.values.push((name, Value::Plain(value.to_string())));
        self
    }

    /// Puts `words`, written in the same language, where `{{name}}` is.
    pub fn with_words(mut self, name: &'static str, words: Text) -> Self {
        self.values.push((name, Value::Words(words)));
        self
    }

    /// Words that depend on `count`: see [`t_count`].
    pub fn count(mut self, count: u64) -> Self {
        self.count = Some(count);
        self
    }

    pub fn key(&self) -> &'static str {
        self.key
    }

    /// The words in `language`.
    pub fn render(&self, language: &str) -> String {
        let written: Vec<(&str, String)> = self
            .values
            .iter()
            .map(|(name, value)| match value {
                Value::Plain(text) => (*name, text.clone()),
                Value::Words(words) => (*name, words.render(language)),
            })
            .collect();
        let values: Vec<(&str, &str)> = written.iter().map(|(name, text)| (*name, text.as_str())).collect();
        match self.count {
            Some(count) => t_count(language, self.key, count, &values),
            None => t_with(language, self.key, &values),
        }
    }
}

impl From<&'static str> for Text {
    fn from(key: &'static str) -> Self {
        Self::new(key)
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render(ENGLISH))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn catalogs_are_json() {
        for language in LANGUAGES {
            assert!(CATALOGS.get(language).is_some_and(|c| !c.is_empty()), "{language}'s catalog is empty or not JSON");
        }
    }

    #[test]
    fn languages_match_by_their_base() {
        assert_eq!(supported("en"), Some("en"));
        assert_eq!(supported("en-US"), Some("en"));
        assert_eq!(supported("EN_gb"), Some("en"));
        assert_eq!(supported("fr-CA"), None);
        assert_eq!(supported(""), None);
    }

    #[test]
    fn accept_language_goes_by_weight_then_order() {
        assert_eq!(from_accept_language("de-DE,de;q=0.9,en;q=0.7"), Some("en"));
        assert_eq!(from_accept_language("de, en-US;q=0.5"), Some("en"));
        assert_eq!(from_accept_language("en;q=0, de"), None);
        assert_eq!(from_accept_language("en;q=x"), None, "a weight that can't be read drops its language");
        assert_eq!(from_accept_language("en;Q=0, de"), None, "`q` in any case");
        assert_eq!(from_accept_language("*"), None);
        assert_eq!(from_accept_language(""), None);
    }

    #[test]
    fn the_profile_comes_before_the_device_and_both_before_the_server() {
        assert_eq!(asked(Some("en-GB"), Some("de"), Some("de")), Some("en"));
        assert_eq!(
            asked(Some("nl"), Some("en"), Some("de")),
            Some("en"),
            "its own the server hasn't: its choice for that"
        );
        assert_eq!(asked(Some("nl"), Some("de"), Some("en")), Some("en"), "nor that: the device's");
        assert_eq!(asked(Some("nl"), None, Some("de")), None);
        assert_eq!(asked(None, None, None), None);
    }

    #[test]
    fn words_fill_in_and_count() {
        assert_eq!(t_with("en", "rows.recentlyAddedIn", &[("library", "Films")]), "Recently Added in Films");
        assert_eq!(Text::new("rows.recentlyAddedIn").with("library", "Films").render("de"), "Recently Added in Films");
        assert_eq!(Text::new("rows.continueWatching").to_string(), "Continue Watching");
        assert_eq!(t("en", "no.such.key"), "no.such.key");
    }

    #[test]
    fn values_go_in_once_and_are_never_read_again() {
        assert_eq!(fill("{{a}} and {{b}}".into(), &[("a", "{{b}}"), ("b", "x")]), "{{b}} and x");
        assert_eq!(fill("{{ a }}, {{missing}}, {{".into(), &[("a", "1")]), "1, {{missing}}, {{");
        assert_eq!(fill("no names".into(), &[("a", "1")]), "no names");
    }

    /// The names are the client's test's too (web/src/i18n.test.tsx), so
    /// the two keep one rule.
    #[test]
    fn whose_something_is_ends_as_the_client_ends_it() {
        let names: HashMap<String, String> = serde_json::from_str(include_str!("../tests/possessives.json")).unwrap();
        assert!(!names.is_empty());
        for (name, whose) in names {
            assert_eq!(fill("{{name, possessive}} limits".into(), &[("name", &name)]), format!("{whose} limits"));
        }
        assert_eq!(fill("{{ a , possessive }}".into(), &[("a", "{{b}}"), ("b", "x")]), "{{b}}'s");
        assert_eq!(
            fill("{{b, possessive}}, {{a, unknown}}".into(), &[("a", "1")]),
            "{{b, possessive}}, {{a, unknown}}"
        );
    }

    #[test]
    fn a_language_read_as_it_changed_is_not_kept() {
        let cache = ServerLanguage::new();
        let Err(reading) = cache.get() else { panic!("nothing is read yet") };
        assert_eq!(cache.read(reading, "en-US"), Some("en"));
        assert_eq!(cache.get().ok(), Some(Some("en")));
        cache.forget();
        let Err(reading) = cache.get() else { panic!("forgotten") };
        assert_eq!(cache.read(reading, "nl"), None, "a language the server hasn't the words of");
        assert_eq!(cache.get().ok(), Some(None), "is kept as such");

        cache.forget();
        let Err(stale) = cache.get() else { panic!("forgotten") };
        cache.forget();
        assert_eq!(cache.read(stale, "en"), Some("en"), "the reader still gets what it read");
        assert!(cache.get().is_err(), "but it isn't kept: the setting changed meanwhile");
    }
}
