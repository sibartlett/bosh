//! Lines as text for a support request, with what's personal swapped for
//! stable placeholders (`title-17`, `path-4`), as a support bundle has
//! them ([ops.md](../../../specs/ops.md#support-bundles)): a pattern stays
//! readable without the contents. It errs towards hiding: a word that
//! might be a path is one.

use std::collections::HashMap;
use std::fmt::Write;
use std::net::{IpAddr, SocketAddr};

use serde_json::Value;

use crate::read::Shown;

/// Fields whose values are titles.
const TITLE_KEYS: &[&str] = &["title", "show", "series", "album", "artist", "work", "episode", "film", "channel"];
/// Fields whose values are names.
const NAME_KEYS: &[&str] = &["name", "library", "profile_name", "account_name", "user", "username", "device", "email"];
/// Fields whose values are paths.
const PATH_KEYS: &[&str] = &["path", "file", "folder", "location", "dir", "directory", "source", "to", "from"];
/// Fields whose values are addresses.
const ADDRESS_KEYS: &[&str] = &["ip", "addr", "address", "remote", "client", "host", "peer", "url"];

/// Placeholders given so far, so the same value gets the same one.
#[derive(Default)]
pub struct Placeholders {
    given: HashMap<(&'static str, String), usize>,
    counts: HashMap<&'static str, usize>,
}

impl Placeholders {
    fn of(&mut self, kind: &'static str, value: &str) -> String {
        let n = match self.given.get(&(kind, value.to_owned())) {
            Some(&n) => n,
            None => {
                let count = self.counts.entry(kind).or_insert(0);
                *count += 1;
                self.given.insert((kind, value.to_owned()), *count);
                *count
            }
        };
        format!("{kind}-{n}")
    }

    /// `text` with paths, addresses, emails and ids swapped; with
    /// `quotes`, quoted words (most often titles) too.
    pub fn text(&mut self, text: &str, quotes: bool) -> String {
        let text = self.paths(text);
        let text = if quotes { self.quoted(&text) } else { text };
        self.tokens(&text)
    }

    fn paths(&mut self, text: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while i < chars.len() {
            let boundary = i == 0 || matches!(chars[i - 1], ' ' | '"' | '\'' | '(' | '=' | '“' | '‘' | '[' | '\t');
            let unix = chars[i] == '/' && chars.get(i + 1).is_some_and(|c| !c.is_whitespace() && *c != '/');
            let windows =
                chars.get(i + 1) == Some(&':') && chars.get(i + 2) == Some(&'\\') && chars[i].is_ascii_alphabetic();
            let share = chars[i] == '\\' && chars.get(i + 1) == Some(&'\\');
            if boundary && (unix || windows || share) {
                let start = i;
                while i < chars.len() {
                    let c = chars[i];
                    let next = chars.get(i + 1).copied();
                    let ends = matches!(c, '"' | '\'' | '<' | '>' | '|' | '”' | '’' | '\n' | ']')
                        || (matches!(c, ':' | ',' | ';') && next.is_none_or(char::is_whitespace))
                        || (c == ' ' && next.is_some_and(|n| n == ' ' || n == '-'))
                        || (c == '.' && next.is_none_or(char::is_whitespace));
                    if ends {
                        break;
                    }
                    i += 1;
                }
                let path: String = chars[start..i].iter().collect();
                let path = path.trim_end();
                // One segment (`/s`, `w/o`) isn't a path worth hiding.
                if path.chars().filter(|&c| c == '/' || c == '\\').count() >= 2 || windows {
                    out.push_str(&self.of("path", path));
                    out.extend(chars[start + path.chars().count()..i].iter());
                } else {
                    out.push_str(&chars[start..i].iter().collect::<String>());
                }
                continue;
            }
            out.push(chars[i]);
            i += 1;
        }
        out
    }

    fn quoted(&mut self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        loop {
            let open = rest.char_indices().find(|(_, c)| matches!(c, '"' | '“'));
            let Some((at, open)) = open else { break };
            let close = if open == '“' { '”' } else { '"' };
            let after = &rest[at + open.len_utf8()..];
            let Some(end) = after.find(close) else { break };
            out.push_str(&rest[..at + open.len_utf8()]);
            let inner = &after[..end];
            if inner.is_empty() || inner.starts_with("path-") {
                out.push_str(inner);
            } else {
                out.push_str(&self.of("title", inner));
            }
            out.push(close);
            rest = &after[end + close.len_utf8()..];
        }
        out.push_str(rest);
        out
    }

    fn tokens(&mut self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut word = String::new();
        let flush = |word: &mut String, out: &mut String, this: &mut Self| {
            if !word.is_empty() {
                let trimmed = word.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | ',' | ';' | '.'));
                let kind = kind_of_token(trimmed);
                match kind {
                    Some(kind) => {
                        let start = word.find(trimmed).unwrap_or(0);
                        out.push_str(&word[..start]);
                        out.push_str(&this.of(kind, trimmed));
                        out.push_str(&word[start + trimmed.len()..]);
                    }
                    None => out.push_str(word),
                }
                word.clear();
            }
        };
        for c in text.chars() {
            if c.is_whitespace() || matches!(c, '"' | '\'' | '=') {
                flush(&mut word, &mut out, self);
                out.push(c);
            } else {
                word.push(c);
            }
        }
        flush(&mut word, &mut out, self);
        out
    }

    fn value(&mut self, key: &str, value: &Value) -> String {
        let text = match value {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let key = key.to_ascii_lowercase();
        let kind = if TITLE_KEYS.contains(&key.as_str()) {
            Some("title")
        } else if NAME_KEYS.contains(&key.as_str()) {
            Some("name")
        } else if PATH_KEYS.contains(&key.as_str()) {
            Some("path")
        } else if ADDRESS_KEYS.contains(&key.as_str()) {
            Some("address")
        } else {
            None
        };
        match kind {
            Some(kind) if !text.is_empty() && !is_number(&text) => self.of(kind, &text),
            _ => self.text(&text, false),
        }
    }
}

fn is_number(text: &str) -> bool {
    text.parse::<f64>().is_ok()
}

fn is_uuid(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12])
        && groups.iter().all(|g| g.chars().all(|c| c.is_ascii_hexdigit()))
}

fn kind_of_token(token: &str) -> Option<&'static str> {
    if token.is_empty() || token.starts_with("path-") {
        return None;
    }
    if token.parse::<IpAddr>().is_ok() || token.parse::<SocketAddr>().is_ok() {
        return Some("address");
    }
    if let Some(rest) = token.split_once("://").map(|(_, rest)| rest) {
        // A web address names a computer.
        return (!rest.is_empty()).then_some("address");
    }
    if token.contains('@') && token.rsplit('@').next().is_some_and(|domain| domain.contains('.')) {
        return Some("name");
    }
    if is_uuid(token) {
        return Some("id");
    }
    None
}

/// The lines as text, oldest first, one a line: time, level, area (and
/// the log when `with_log`), message and fields, swapped as above.
pub fn text(lines: &[Shown], with_log: bool) -> String {
    let mut places = Placeholders::default();
    let mut out = String::new();
    for shown in lines {
        let line = &shown.line;
        let time = line.time.replacen('T', " ", 1).trim_end_matches('Z').to_owned();
        let _ = write!(out, "{time} {:<5} ", line.level.as_str().to_uppercase());
        if with_log {
            let _ = write!(out, "{} ", shown.log.as_str());
        }
        let _ = write!(out, "{} {}", line.area, places.text(&line.message, true));
        for (key, value) in &line.fields {
            let _ = write!(out, " {key}={}", places.value(key, value));
        }
        if let Some(request) = &line.request {
            let _ = write!(out, " request={}", places.of("id", request));
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::areas::Log;
    use crate::line::{Level, Line};
    use crate::read::Pos;

    fn shown(message: &str, fields: Value, request: Option<&str>) -> Shown {
        let Value::Object(fields) = fields else { panic!("fields are an object") };
        Shown {
            at: Pos { file: 1, offset: 0 },
            log: Log::Server,
            line: Line {
                time: "2026-12-02T10:12:03.123Z".into(),
                level: Level::Warn,
                area: "scan".into(),
                target: "scan".into(),
                message: message.into(),
                fields,
                request: request.map(str::to_owned),
                route: None,
            },
        }
    }

    #[test]
    fn whats_personal_becomes_a_placeholder_the_same_each_time() {
        let lines = [
            shown(
                "can't read /media/Films/Heat (1995)/Heat (1995).mkv: permission denied",
                json!({ "title": "Heat", "attempt": 2 }),
                Some("0193b2d4-0000-7000-8000-000000000001"),
            ),
            shown(
                "matched \"Heat\" from 192.168.1.20:8096 for simon@example.com",
                json!({ "path": "/media/Films/Heat (1995)/Heat (1995).mkv", "folder": "C:\\Films" }),
                Some("0193b2d4-0000-7000-8000-000000000001"),
            ),
        ];
        let text = text(&lines, false);
        for personal in ["Heat", "/media", "192.168", "simon", "example.com", "Films", "0193b2d4"] {
            assert!(!text.contains(personal), "{personal} in:\n{text}");
        }
        assert!(text.starts_with("2026-12-02 10:12:03.123 WARN  scan can't read path-1: permission denied"), "{text}");
        assert!(text.contains("title=title-1"), "{text}");
        assert!(text.contains("path=path-1"), "the same path, the same placeholder:\n{text}");
        assert!(text.contains("matched \"title-1\" from address-1 for name-1"), "{text}");
        assert!(text.contains("attempt=2"), "{text}");
        assert_eq!(text.matches("request=id-1").count(), 2, "{text}");
    }
}
