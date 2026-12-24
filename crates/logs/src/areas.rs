//! The logs' areas: what Settings → Logs filters by, the config's levels
//! name (`scan=debug`), and an hour's more detail raises. Each is the
//! code's targets it covers; a target in none is the log's last area.

use serde::{Deserialize, Serialize};

/// Which log.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Log {
    Server,
    Transcoder,
}

impl Log {
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "server" => Some(Self::Server),
            "transcoder" => Some(Self::Transcoder),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Transcoder => "transcoder",
        }
    }

    /// Its file, as the page names it.
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Server => "logs/bosh.log",
            Self::Transcoder => "logs/transcoder.log",
        }
    }

    pub fn areas(self) -> &'static [Area] {
        match self {
            Self::Server => SERVER,
            Self::Transcoder => TRANSCODER,
        }
    }
}

/// An area: its id, and the targets it covers (a target covers its own
/// modules: `scan` covers `scan::walk`).
#[derive(Debug)]
pub struct Area {
    pub id: &'static str,
    pub targets: &'static [&'static str],
}

/// The server's areas, in the page's order; the last takes the rest. Every
/// crate of the server's is named, as a level reaches only what's named:
/// libraries in no area stay at the level for everything.
pub const SERVER: &[Area] = &[
    Area { id: "requests", targets: &["api", "jellyfin", "tower_http", "hyper", "axum"] },
    Area {
        id: "signin",
        targets: &["accounts", "audit", "api::auth", "api::gate", "api::invitations", "api::quick_connect"],
    },
    Area { id: "scan", targets: &["scan", "sources_api", "sources_local", "catalog", "disks"] },
    Area { id: "metadata", targets: &["metadata", "metadata_api", "metadata_tmdb", "targets"] },
    Area { id: "playback", targets: &["playback", "cast", "limits", "transcoder_api"] },
    Area {
        id: "live",
        targets: &["live", "live_api", "live_hdhomerun", "live_m3u", "live_xmltv", "live_xtream", "schedulesdirect"],
    },
    Area { id: "jobs", targets: &["jobs"] },
    Area { id: "backups", targets: &["backups"] },
    Area { id: "connections", targets: &["integrations", "moving_in", "reqwest", "hyper_util"] },
    Area { id: "database", targets: &["db", "sqlx"] },
    Area { id: "settings", targets: &["settings", "proxies"] },
    Area {
        id: "server",
        targets: &[
            "bosh",
            "addresses",
            "automation",
            "automation_api",
            "away",
            "context",
            "i18n",
            "logs",
            "notifications",
            "oidc",
            "places",
            "radarr",
            "seal",
            "servarr",
            "smtp",
            "sonarr",
            "tailscale",
        ],
    },
];

/// The transcoder's areas; the first takes the rest.
pub const TRANSCODER: &[Area] = &[
    Area { id: "streams", targets: &["bosh_transcoder"] },
    Area {
        id: "probing",
        targets: &["bosh_transcoder::probe", "bosh_transcoder::fingerprint", "bosh_transcoder::keyframes"],
    },
    Area { id: "previews", targets: &["bosh_transcoder::trickplay"] },
    Area {
        id: "hardware",
        targets: &["bosh_transcoder::devices", "bosh_transcoder::cpuload", "bosh_transcoder::memory"],
    },
    Area { id: "ffmpeg", targets: &["bosh_transcoder::ffmpeg", "ffmpeg"] },
];

fn covers(target: &str, prefix: &str) -> bool {
    target == prefix || target.strip_prefix(prefix).is_some_and(|rest| rest.starts_with("::"))
}

/// The area of an event written at `target`: the area with the longest
/// target covering it, else the log's catch-all.
pub fn area_of(log: Log, target: &str) -> &'static str {
    let mut best: Option<(&'static str, usize)> = None;
    for area in log.areas() {
        for prefix in area.targets {
            if covers(target, prefix) && best.is_none_or(|(_, len)| prefix.len() > len) {
                best = Some((area.id, prefix.len()));
            }
        }
    }
    best.map_or_else(|| fallback(log), |(id, _)| id)
}

fn fallback(log: Log) -> &'static str {
    match log {
        Log::Server => "server",
        Log::Transcoder => "streams",
    }
}

pub fn is_area(log: Log, id: &str) -> bool {
    log.areas().iter().any(|area| area.id == id)
}

/// The targets of the area `id`, if it is one.
pub fn targets(log: Log, id: &str) -> Option<&'static [&'static str]> {
    log.areas().iter().find(|area| area.id == id).map(|area| area.targets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_find_their_areas() {
        assert_eq!(area_of(Log::Server, "scan::walk"), "scan");
        assert_eq!(area_of(Log::Server, "api::auth"), "signin");
        assert_eq!(area_of(Log::Server, "api::libraries"), "requests");
        assert_eq!(area_of(Log::Server, "scanner"), "server", "a prefix of a word isn't its area");
        assert_eq!(area_of(Log::Server, "live_m3u::parse"), "live");
        assert_eq!(area_of(Log::Transcoder, "bosh_transcoder::probe"), "probing");
        assert_eq!(area_of(Log::Transcoder, "bosh_transcoder::hls"), "streams");
        assert_eq!(area_of(Log::Transcoder, "elsewhere"), "streams");
    }

    /// Raising "The server", or its level in the config, reaches the crates
    /// it names: one named nowhere would show as its, and stay as it was.
    #[test]
    fn every_crate_of_the_servers_is_in_an_area() {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let named = |target: &str| SERVER.iter().any(|area| area.targets.contains(&target));
        let mut found = 0;
        for entry in std::fs::read_dir(crates).unwrap() {
            let dir = entry.unwrap().path();
            let name = dir.file_name().unwrap().to_str().unwrap().replace('-', "_");
            // The transcoder writes a log of its own.
            if name == "transcoder" || !dir.join("Cargo.toml").exists() {
                continue;
            }
            found += 1;
            assert!(named(&name), "add `{name}` to an area");
        }
        assert!(found > 30, "{found} crates found");
        // Single sign-on's lines have a target of their own.
        assert_eq!(area_of(Log::Server, "audit"), "signin");
    }
}
