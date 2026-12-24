//! What each check found, as it's kept and shown
//! ([remote.md](../../../specs/remote.md#the-check)).

use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// How the check from away ended.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AwayOutcome {
    /// Reached from away, with a valid certificate, this server, fast
    /// enough for 1080p, and outside counts as away.
    Passed,
    /// As passed, but too slow for 1080p: a caution, as playback converts to fit.
    Slow,
    /// The name isn't found.
    NotFound,
    /// The name leads to an address other than the home's: a caution, as
    /// a service in front of the server may stand there.
    Elsewhere,
    /// Nothing answered at the name.
    Unreachable,
    /// The phone warned about the certificate.
    Certificate,
    /// Another server answered.
    OtherServer,
    /// The phone was taken for a device at home.
    TakenForHome,
    /// The phone came through a proxy Bosh doesn't trust, so it looks the
    /// same at home as away: neither passed nor failed.
    UntrustedProxy,
    /// The phone came through a trusted proxy that gave no address for it,
    /// so it can't be told either: neither passed nor failed.
    ProxySilent,
}

impl AwayOutcome {
    /// Whether the check passed, a caution or not.
    pub fn passed(self) -> bool {
        matches!(self, Self::Passed | Self::Slow)
    }
}

/// Who found it.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FoundBy {
    /// A phone away from home, at the check's page.
    Phone,
    /// The owner, saying what the phone showed when none got through.
    Told,
    /// The server, looking the name up.
    Lookup,
}

/// The last check from away.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
pub struct AwayReport {
    pub outcome: AwayOutcome,
    pub by: FoundBy,
    /// When, in milliseconds since 1970.
    pub at: i64,
    /// The address checked: `bosh.example.com`.
    pub name: String,
    /// The signed answer's round trip from the phone, in milliseconds.
    pub round_trip_ms: Option<u32>,
    /// The phone's download speed, in megabits a second.
    pub mbps: Option<f64>,
    /// The phone checked the answer's signature against this server's key:
    /// none when it couldn't (a typed code carries no key), and a report
    /// that reaches this server then shows the right server answered.
    pub signed: Option<bool>,
    /// The address the phone was seen at, when it was taken for home.
    pub seen: Option<String>,
    /// The addresses the name leads to, when they aren't the home's.
    #[serde(default)]
    pub leads_to: Vec<String>,
    /// The proxy the phone came through, when that's what stopped the check.
    #[serde(default)]
    pub proxy: Option<String>,
    /// Whether Bosh could tell where the phone was: a pass kept from before
    /// it asked (false) may be of a phone at home, behind a proxy.
    #[serde(default)]
    pub placed: bool,
    /// On a pass from before, that a trusted proxy has since been seen at
    /// Bosh's address giving no address for who it passes on: the phone
    /// may have come through it.
    #[serde(default)]
    pub doubted: bool,
    /// On a pass from before, the proxies Bosh didn't trust that have put
    /// it in doubt since: trusting any of them drops it.
    #[serde(default)]
    pub doubts: Vec<String>,
}

impl AwayReport {
    /// A result found now, with nothing measured.
    pub(crate) fn new(outcome: AwayOutcome, by: FoundBy, at: i64, name: String) -> Self {
        Self {
            outcome,
            by,
            at,
            name,
            round_trip_ms: None,
            mbps: None,
            signed: None,
            seen: None,
            leads_to: Vec::new(),
            proxy: None,
            placed: true,
            doubted: false,
            doubts: Vec::new(),
        }
    }

    /// The proxy it names.
    pub fn through(&self) -> Option<IpAddr> {
        self.proxy.as_deref()?.parse().ok()
    }

    /// Whether it's a pass from before Bosh asked where its phone was.
    pub fn unplaced_pass(&self) -> bool {
        self.outcome.passed() && !self.placed
    }
}

/// How the check from home ended.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HomeOutcome {
    /// This browser reached the server directly.
    Passed,
    /// Tailscale could not confirm a direct path at home.
    Tailscale,
    /// It came the long way: out to the internet and back.
    LongWay,
    /// It came through a proxy Bosh doesn't trust.
    Proxy,
    /// It came through a trusted proxy that gave no address for it: Bosh
    /// can't tell whether it was at home. Neither passed nor failed.
    ProxySilent,
    /// It couldn't open the name.
    Unreachable,
    /// It came from a private network that isn't the home's, which counts as away.
    OtherNetwork,
}

impl HomeOutcome {
    pub fn passed(self) -> bool {
        matches!(self, Self::Passed | Self::Tailscale)
    }
}

impl HomeReport {
    /// The proxy it names.
    pub fn through(&self) -> Option<IpAddr> {
        self.proxy.as_deref()?.parse().ok()
    }
}

/// A device that reached Bosh's address the long way this week.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct LongWayDevice {
    /// Its name: a Jellyfin app's device, or the browser as History names it.
    pub device: String,
    /// When, in milliseconds since 1970.
    pub at: i64,
}

/// The last check from home.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
pub struct HomeReport {
    pub outcome: HomeOutcome,
    /// When, in milliseconds since 1970.
    pub at: i64,
    /// The address checked.
    pub name: String,
    /// The browser's address as the server saw it at the name.
    pub from: Option<String>,
    /// The named proxy it came through.
    pub via: Option<String>,
    /// The proxy that hid it: one Bosh doesn't trust, or a trusted one that
    /// gave no address.
    pub proxy: Option<String>,
    /// Devices that came the long way this week, the latest first.
    #[serde(default)]
    pub long_way: Vec<LongWayDevice>,
}

/// What a speed is enough for, from away: the quality ladder's rates
/// (playback.md), as playback takes three quarters of what's measured.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum EnoughFor {
    /// Less than 480p's 2 Mbps.
    Less,
    #[serde(rename = "480p")]
    P480,
    #[serde(rename = "720p")]
    P720,
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "4k")]
    K4,
}

/// What `mbps` measured is enough for: each rung's rate over three quarters.
pub fn enough_for(mbps: f64) -> EnoughFor {
    let delivered = mbps * 0.75;
    if delivered >= 15.0 {
        EnoughFor::K4
    } else if delivered >= 8.0 {
        EnoughFor::P1080
    } else if delivered >= 4.0 {
        EnoughFor::P720
    } else if delivered >= 2.0 {
        EnoughFor::P480
    } else {
        EnoughFor::Less
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds_are_named_by_the_ladder() {
        assert_eq!(enough_for(41.0), EnoughFor::K4);
        assert_eq!(enough_for(12.0), EnoughFor::P1080);
        assert_eq!(enough_for(10.0), EnoughFor::P720);
        assert_eq!(enough_for(3.1), EnoughFor::P480);
        assert_eq!(enough_for(1.0), EnoughFor::Less);
    }
}
