//! Log levels: the config's (`info,scan=debug`), and an area logging more
//! for an hour from Settings → Logs, which a restart puts back.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

use crate::areas::{Log, is_area, targets};
use crate::line::Level;

/// How long more detail lasts, and what Another hour adds.
pub const RAISED_FOR: Duration = Duration::from_secs(60 * 60);

/// Dependencies that say too much at `info`, kept at `warn` when the
/// levels are given as one bare level.
const QUIET: &str = "hyper=warn,sqlx=warn,tower_http=warn,reqwest=warn";

const LEVELS: [&str; 6] = ["error", "warn", "info", "debug", "trace", "off"];

/// The transcoder's own levels when none are given: it's started at info.
pub const TRANSCODER_LEVELS: &str = "info,hyper=warn";

/// The transcoder's levels for `log`, as it reads them (`BOSH_LOG`).
pub fn transcoder_levels(log: Option<&str>) -> String {
    match log.map(str::trim).filter(|l| !l.is_empty()) {
        None => TRANSCODER_LEVELS.to_owned(),
        Some(log) if log.contains('=') => log.to_owned(),
        Some(log) => format!("{log},hyper=warn"),
    }
}

#[derive(Debug, thiserror::Error)]
#[error(
    "`{0}` isn't a list of log levels: give a level (error, warn, info, debug, trace), and areas' as well if you like (`info,scan=debug`)"
)]
pub struct LevelsError(String);

/// The filter for `levels`: a level for everything, and areas' levels
/// (`info,scan=debug`), an area's id standing for all its targets.
/// Without a level for everything it's `info`; with one, noisy
/// dependencies stay at `warn` unless named.
pub fn filter(levels: &str) -> Result<EnvFilter, LevelsError> {
    EnvFilter::try_new(directives(levels)?).map_err(|_| LevelsError(levels.trim().to_owned()))
}

/// [`filter`]'s directives, as text.
pub fn directives(levels: &str) -> Result<String, LevelsError> {
    let invalid = || LevelsError(levels.trim().to_owned());
    let entries: Vec<&str> = levels.split(',').map(str::trim).collect();
    // `EnvFilter` takes an empty string, and a word it doesn't know as the
    // name of an area; neither is what was meant.
    let known = |level: &str| LEVELS.contains(&level.to_lowercase().as_str());
    if entries.iter().any(|entry| entry.is_empty() || (!entry.contains('=') && !known(entry))) {
        return Err(invalid());
    }
    let overall = entries.iter().rev().find(|entry| !entry.contains('='));
    let mut full: Vec<String> = match overall {
        None => vec!["info".to_owned()],
        Some(level) if level.eq_ignore_ascii_case("off") => vec![],
        Some(_) => QUIET.split(',').map(str::to_owned).collect(),
    };
    // Named areas come after, so they win over the quiet defaults; an
    // area's id is each of its targets.
    for entry in entries {
        match entry.split_once('=') {
            Some((name, level)) if is_area(Log::Server, name.trim()) => {
                for target in targets(Log::Server, name.trim()).unwrap_or_default() {
                    full.push(format!("{target}={}", level.trim()));
                }
            }
            _ => full.push(entry.to_owned()),
        }
    }
    let text = full.join(",");
    EnvFilter::try_new(&text).map_err(|_| invalid())?;
    Ok(text)
}

/// An area logging more for a while.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Raise {
    pub log: Log,
    /// The area's id; none for every area.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area: Option<String>,
    /// `debug`, or `trace` for everything.
    pub level: Level,
    #[serde(skip)]
    pub until: SystemTime,
}

/// Puts a new filter into effect for the server's own events.
pub type Apply = Arc<dyn Fn(EnvFilter) + Send + Sync>;

/// The levels now, and what's raised. Cheap to clone.
#[derive(Clone)]
pub struct Levels {
    inner: Arc<Inner>,
}

struct Inner {
    configured: String,
    /// The transcoder's own, as it was started.
    transcoder_configured: String,
    apply: Apply,
    raised: Mutex<Vec<Raise>>,
    /// The transcoder's filter, as directives, for whoever speaks to it.
    transcoder: watch::Sender<String>,
}

impl Levels {
    /// The config's `configured` levels, put into effect by `apply`; the
    /// transcoder runs at `transcoder` ([`transcoder_levels`]).
    pub fn new(configured: &str, transcoder: &str, apply: Apply) -> Self {
        Self {
            inner: Arc::new(Inner {
                configured: configured.to_owned(),
                transcoder_configured: transcoder.to_owned(),
                apply,
                raised: Mutex::new(Vec::new()),
                transcoder: watch::Sender::new(transcoder.to_owned()),
            }),
        }
    }

    /// The transcoder's levels as it was started: when its filter is
    /// these, nothing's raised.
    pub fn transcoder_configured(&self) -> &str {
        &self.inner.transcoder_configured
    }

    /// The config's levels.
    pub fn configured(&self) -> &str {
        &self.inner.configured
    }

    /// What's raised now.
    pub fn raised(&self) -> Vec<Raise> {
        self.inner.raised.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The transcoder's filter, as it changes.
    pub fn transcoder_filter(&self) -> watch::Receiver<String> {
        self.inner.transcoder.subscribe()
    }

    /// Raises `area` (or every area) of `log` to `level` for an hour from
    /// `now`; raised already, it's an hour more from when it would end.
    /// Its own earlier raise is replaced.
    pub fn raise(&self, log: Log, area: Option<&str>, level: Level, now: SystemTime) -> Raise {
        let mut raised = self.inner.raised.lock().unwrap_or_else(PoisonError::into_inner);
        let until = match raised.iter().find(|r| r.log == log && r.area.as_deref() == area) {
            Some(earlier) if earlier.until > now => earlier.until + RAISED_FOR,
            _ => now + RAISED_FOR,
        };
        raised.retain(|r| !(r.log == log && r.area.as_deref() == area));
        let raise = Raise { log, area: area.map(str::to_owned), level, until };
        raised.push(raise.clone());
        self.put_into_effect(&raised);
        raise
    }

    /// Puts `area` of `log` back (every raise of the log when `area` is
    /// none). Whether anything was raised.
    pub fn lower(&self, log: Log, area: Option<&str>) -> bool {
        let mut raised = self.inner.raised.lock().unwrap_or_else(PoisonError::into_inner);
        let before = raised.len();
        raised.retain(|r| !(r.log == log && (area.is_none() || r.area.as_deref() == area)));
        let changed = raised.len() != before;
        if changed {
            self.put_into_effect(&raised);
        }
        changed
    }

    /// Ends what was raised until `now` or before.
    pub fn expire(&self, now: SystemTime) {
        let mut raised = self.inner.raised.lock().unwrap_or_else(PoisonError::into_inner);
        let before = raised.len();
        raised.retain(|r| r.until > now);
        if raised.len() != before {
            self.put_into_effect(&raised);
        }
    }

    /// Ends raises as their hours end, checking every few seconds, for as
    /// long as the server runs.
    pub async fn keep(self, clock: Arc<dyn context::Clock>) {
        let mut every = tokio::time::interval(Duration::from_secs(5));
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            self.expire(clock.now());
        }
    }

    fn put_into_effect(&self, raised: &[Raise]) {
        let extra = |log: Log| -> Vec<String> {
            let mut out = Vec::new();
            for raise in raised.iter().filter(|r| r.log == log) {
                let level = raise.level.as_str();
                let areas: Vec<&str> = match &raise.area {
                    Some(area) => vec![area.as_str()],
                    None => log.areas().iter().map(|a| a.id).collect(),
                };
                for area in areas {
                    for target in targets(log, area).unwrap_or_default() {
                        out.push(format!("{target}={level}"));
                    }
                }
            }
            out
        };
        let server = extra(Log::Server);
        let mut levels = vec![self.inner.configured.clone()];
        levels.extend(server);
        match filter(&levels.join(",")) {
            Ok(filter) => (self.inner.apply)(filter),
            Err(err) => tracing::warn!("the log's levels can't be changed: {err}"),
        }
        let mut transcoder = vec![self.inner.transcoder_configured.clone()];
        transcoder.extend(extra(Log::Transcoder));
        self.inner.transcoder.send_replace(transcoder.join(","));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels() {
        for good in ["info", "DEBUG", "warn,scan=debug", "scan=trace", " off ", "info, scan=debug"] {
            assert!(filter(good).is_ok(), "{good}");
        }
        for bad in ["", "loud", "info,scan=loudest", "inof,scan=debug", "info,", ",info"] {
            assert!(filter(bad).is_err(), "{bad}");
        }
        let shown = |levels| filter(levels).unwrap().to_string();
        // Without a level for everything, it's info; `off` is off.
        assert!(shown("scan=debug").contains("info"), "{}", shown("scan=debug"));
        assert!(!shown("off").contains("hyper"), "{}", shown("off"));
        assert!(shown("debug").contains("hyper=warn"), "{}", shown("debug"));
    }

    #[test]
    fn an_areas_id_stands_for_its_targets() {
        let text = directives("info,live=debug,sources_local=trace").unwrap();
        assert!(text.contains("live_m3u=debug") && text.contains("live=debug"), "{text}");
        assert!(text.contains("sources_local=trace"), "{text}");
        let text = directives("signin=debug").unwrap();
        assert!(text.contains("accounts=debug") && text.contains("api::auth=debug"), "{text}");
    }

    #[test]
    fn a_raise_lasts_an_hour_and_another_hour_adds_one() {
        let applied = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = applied.clone();
        let levels = Levels::new(
            "info",
            TRANSCODER_LEVELS,
            Arc::new(move |f: EnvFilter| seen.lock().unwrap().push(f.to_string())),
        );
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_795_000_000);
        let raise = levels.raise(Log::Server, Some("scan"), Level::Debug, start);
        assert_eq!(raise.until, start + RAISED_FOR);
        assert!(applied.lock().unwrap().last().unwrap().contains("scan=debug"));
        let again = levels.raise(Log::Server, Some("scan"), Level::Debug, start + Duration::from_secs(600));
        assert_eq!(again.until, start + RAISED_FOR * 2);
        assert_eq!(levels.raised().len(), 1);

        levels.raise(Log::Transcoder, Some("probing"), Level::Trace, start);
        assert!(levels.transcoder_filter().borrow().contains("bosh_transcoder::probe=trace"));
        levels.expire(start + RAISED_FOR + Duration::from_secs(1));
        assert_eq!(levels.raised().len(), 1, "the transcoder's ended, scan's had another hour");
        assert!(!levels.transcoder_filter().borrow().contains("probe"));
        assert!(levels.lower(Log::Server, None));
        assert!(!applied.lock().unwrap().last().unwrap().contains("scan=debug"));
    }
}
