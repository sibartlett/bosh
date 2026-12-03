//! One line of a log file: one event, as a JSON object.

use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// How much an event matters, the most first.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl Level {
    pub fn from_tracing(level: tracing::Level) -> Self {
        match level {
            tracing::Level::ERROR => Self::Error,
            tracing::Level::WARN => Self::Warn,
            tracing::Level::INFO => Self::Info,
            tracing::Level::DEBUG => Self::Debug,
            tracing::Level::TRACE => Self::Trace,
        }
    }

    /// `error`, `WARN`, …: what a level is called in a filter or in
    /// tracing's own JSON.
    pub fn parse(word: &str) -> Option<Self> {
        Some(match word.to_ascii_lowercase().as_str() {
            "error" => Self::Error,
            "warn" | "warning" => Self::Warn,
            "info" => Self::Info,
            "debug" => Self::Debug,
            "trace" => Self::Trace,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }
}

/// One event. `time` comes first, so a line's time can be read without
/// reading the rest ([`time_of`]).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Line {
    /// When, in UTC to the millisecond: `2026-12-02T10:12:03.123Z`, so
    /// times compare as text.
    pub time: String,
    pub level: Level,
    /// Its area's id ([`crate::areas`]): `scan`, `streams`, ….
    pub area: String,
    /// Where in the code it was written (`scan::walk`).
    pub target: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub fields: Map<String, Value>,
    /// The request that caused it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// That request's method and route (`GET /api/v1/libraries/{id}`):
    /// its pattern, never its path, which may carry a key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
}

impl Line {
    /// The line as written to its file, without its newline.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Its words, for Find: the message, and the fields' names and values.
    pub fn has_words(&self, words_lower: &str) -> bool {
        if words_lower.is_empty() || self.message.to_lowercase().contains(words_lower) {
            return true;
        }
        self.fields.iter().any(|(key, value)| {
            let value = match value {
                Value::String(s) => s.to_lowercase(),
                other => other.to_string().to_lowercase(),
            };
            format!("{key}={value}").contains(words_lower)
        })
    }
}

/// `at` as a line's time.
pub fn format_time(at: SystemTime) -> String {
    match jiff::Timestamp::try_from(at) {
        Ok(at) => at.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
        Err(_) => "1970-01-01T00:00:00.000Z".to_owned(),
    }
}

/// A time given as RFC 3339 (any offset), in a line's form, to compare
/// with lines' times.
pub fn normalize_time(time: &str) -> Option<String> {
    let at: jiff::Timestamp = time.parse().ok()?;
    Some(at.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
}

/// The time of a line as written, read from its start without reading the
/// rest: every line begins `{"time":"…"`.
pub fn time_of(raw: &[u8]) -> Option<&str> {
    const START: &[u8] = b"{\"time\":\"";
    let rest = raw.strip_prefix(START)?;
    let end = rest.iter().position(|&b| b == b'"')?;
    std::str::from_utf8(&rest[..end]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_starts_with_its_time() {
        let line = Line {
            time: format_time(SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(1_795_000_000_123)),
            level: Level::Warn,
            area: "scan".into(),
            target: "scan::walk".into(),
            message: "a folder can't be read".into(),
            fields: Map::new(),
            request: None,
            route: None,
        };
        let json = line.to_json();
        assert_eq!(time_of(json.as_bytes()), Some("2026-11-18T11:06:40.123Z"));
        assert!(json.contains("\"level\":\"warn\""), "{json}");
        assert_eq!(serde_json::from_str::<Line>(&json).unwrap(), line);
        assert_eq!(normalize_time("2026-11-18T12:06:40.123+01:00").as_deref(), Some("2026-11-18T11:06:40.123Z"));
    }

    #[test]
    fn levels_order_by_how_much_they_matter() {
        assert!(Level::Error < Level::Warn && Level::Info < Level::Trace);
        assert_eq!(Level::parse("WARN"), Some(Level::Warn));
    }
}
