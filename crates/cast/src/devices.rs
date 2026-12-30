// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/server/src/nearby/mod.rs
// (https://github.com/pley-media-server/pley, commit 63a0e7d90), Copyright (c)
// 2026 the Pley authors: its devices found and kept, on the clock Bosh's
// parts are given, with devices an administrator adds by address beside them.
//! The devices found on the server's network, and those an administrator
//! added by address (casting.md#finding-devices). A look is made when
//! someone opens the cast menu and the last one is over 30 seconds old; a
//! device that stops answering is kept for 5 minutes. A TV with both Google
//! Cast and AirPlay is listed once, as a Cast device, and the computer the
//! server runs on isn't listed.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

/// How long a look is good for, and how long a device that stops answering
/// stays listed.
pub const LOOK_AGAIN: Duration = Duration::from_secs(30);
pub const KEEP_FOR: Duration = Duration::from_secs(5 * 60);
/// Devices kept at most, found and added together.
pub const KEPT_AT_MOST: usize = 256;

/// What a device speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Protocol {
    Cast,
    AirPlay,
}

impl Protocol {
    pub const ALL: [Protocol; 2] = [Protocol::Cast, Protocol::AirPlay];

    /// The prefix of its devices' ids.
    pub fn prefix(self) -> &'static str {
        match self {
            Protocol::Cast => "cast:",
            Protocol::AirPlay => "airplay:",
        }
    }

    /// Its name in an answer.
    pub fn word(self) -> &'static str {
        match self {
            Protocol::Cast => "cast",
            Protocol::AirPlay => "airplay",
        }
    }

    /// The protocol of a device id, prefix and all.
    pub fn of(id: &str) -> Option<Protocol> {
        Protocol::ALL.into_iter().find(|p| id.starts_with(p.prefix()))
    }
}

/// A device that answered a look, or that an administrator added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Its own id, the same at every look (see [`Found::key`]).
    pub id: String,
    /// The name its owner gave it ("Living room TV").
    pub name: String,
    /// "Chromecast", "Google TV Streamer", "AppleTV14,1", a TV's.
    pub model: Option<String>,
    pub address: SocketAddr,
    /// It shows video: a speaker or a group of them doesn't.
    pub video: bool,
    pub protocol: Protocol,
}

impl Found {
    pub(crate) fn group_tv(&self) -> bool {
        self.video && self.protocol == Protocol::AirPlay && crate::profiles::apple_tv(self.model.as_deref())
    }

    /// Its id in the API, its protocol's prefix first: two protocols'
    /// devices never share one.
    pub fn key(&self) -> String {
        format!("{}{}", self.protocol.prefix(), self.id)
    }
}

/// The devices found and added, as the clock of [`Duration`]s since the
/// server started sees them.
#[derive(Debug, Default)]
pub struct Kept {
    /// By [`Found::key`], with when a look last saw each.
    found: HashMap<String, (Found, Duration)>,
    /// Added by address, by key: listed whatever the looks see.
    added: HashMap<String, Found>,
    looked: Option<Duration>,
}

impl Kept {
    /// Whether a look is due at `now`.
    pub fn due(&self, now: Duration) -> bool {
        self.looked.is_none_or(|at| now.saturating_sub(at) >= LOOK_AGAIN)
    }

    /// Takes what a look saw at `now`, leaving out devices at one of `own`
    /// addresses (this computer's: a Mac takes AirPlay, but a cast to it
    /// would play on the server itself). Gives the devices added by address
    /// that it saw at a new one, by key, with the address they were at and
    /// the new one.
    pub fn saw(&mut self, seen: Vec<Found>, own: &[IpAddr], now: Duration) -> Vec<(String, SocketAddr, SocketAddr)> {
        let mut moved = Vec::new();
        for device in seen.into_iter().filter(|d| !own.contains(&d.address.ip())) {
            // A device added by address that moved is followed there.
            if let Some(added) = self.added.get_mut(&device.key())
                && added.address != device.address
            {
                moved.push((device.key(), added.address, device.address));
                added.address = device.address;
            }
            if self.found.len() < KEPT_AT_MOST || self.found.contains_key(&device.key()) {
                self.found.insert(device.key(), (device, now));
            }
        }
        self.looked = Some(now);
        moved
    }

    /// Puts the device added as `key` back at `from`, where it's still at
    /// `to`: its move wasn't kept.
    pub fn put_back(&mut self, key: &str, to: SocketAddr, from: SocketAddr) {
        if let Some(added) = self.added.get_mut(key)
            && added.address == to
        {
            added.address = from;
        }
    }

    /// Keeps `device`, added by address, from now on.
    pub fn add(&mut self, device: Found) {
        if self.added.len() < KEPT_AT_MOST || self.added.contains_key(&device.key()) {
            self.added.insert(device.key(), device);
        }
    }

    /// Forgets the device added as `key`: whether it was.
    pub fn remove_added(&mut self, key: &str) -> bool {
        self.added.remove(key).is_some()
    }

    /// Forgets what looks found, as casting is turned off: the server keeps
    /// none it may not look for. Devices added by address stay.
    pub fn forget_found(&mut self) {
        self.found.clear();
        self.looked = None;
    }

    /// The devices that show video at `now`: those added, and those seen in
    /// the last [`KEEP_FOR`], one per address, by name.
    pub fn listed(&mut self, now: Duration) -> Vec<Found> {
        self.found.retain(|_, (_, at)| now.saturating_sub(*at) < KEEP_FOR);
        let mut all: Vec<Found> = self.added.values().cloned().collect();
        // A device added by address is listed as added, even when a look
        // finds it under another id.
        let at: HashSet<(Protocol, IpAddr)> = self.added.values().map(|d| (d.protocol, d.address.ip())).collect();
        all.extend(
            self.found
                .values()
                .map(|(d, _)| d.clone())
                .filter(|d| !self.added.contains_key(&d.key()) && !at.contains(&(d.protocol, d.address.ip()))),
        );
        all.retain(|d| d.video);
        let mut listed = one_per_address(all);
        listed.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.key().cmp(&b.key())));
        listed
    }

    /// The device of `key` listed at `now`, if any.
    pub fn get(&mut self, key: &str, now: Duration) -> Option<Found> {
        self.listed(now).into_iter().find(|d| d.key() == key)
    }

    /// The devices added by address.
    pub fn added(&self) -> Vec<Found> {
        let mut added: Vec<Found> = self.added.values().cloned().collect();
        added.sort_by_key(|d| d.name.to_lowercase());
        added
    }
}

/// One device of those at one address: a TV with both Google Cast and
/// AirPlay built in is listed once, as a Cast device, which shows
/// subtitles from beside the stream and takes its volume.
fn one_per_address(devices: Vec<Found>) -> Vec<Found> {
    let cast: HashSet<IpAddr> =
        devices.iter().filter(|d| d.protocol == Protocol::Cast).map(|d| d.address.ip()).collect();
    devices.into_iter().filter(|d| d.protocol == Protocol::Cast || !cast.contains(&d.address.ip())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(protocol: Protocol, ip: &str, port: u16) -> Found {
        Found {
            id: format!("{ip}-{port}"),
            name: format!("TV {ip}"),
            model: None,
            address: format!("{ip}:{port}").parse().unwrap(),
            video: true,
            protocol,
        }
    }

    #[test]
    fn a_look_is_due_every_30_seconds_and_devices_kept_5_minutes() {
        let mut kept = Kept::default();
        assert!(kept.due(Duration::ZERO));
        kept.saw(vec![device(Protocol::Cast, "192.168.1.20", 8009)], &[], Duration::from_secs(10));
        assert!(!kept.due(Duration::from_secs(39)));
        assert!(kept.due(Duration::from_secs(40)));
        assert_eq!(kept.listed(Duration::from_secs(10) + KEEP_FOR - Duration::from_secs(1)).len(), 1);
        assert!(kept.listed(Duration::from_secs(10) + KEEP_FOR).is_empty(), "gone after 5 minutes");
    }

    #[test]
    fn a_tv_with_cast_and_airplay_is_listed_once_as_a_cast_device() {
        let mut kept = Kept::default();
        // Its AirPlay seen in an earlier look, its Cast in this one.
        kept.saw(vec![device(Protocol::AirPlay, "192.168.1.20", 7000)], &[], Duration::ZERO);
        kept.saw(
            vec![device(Protocol::Cast, "192.168.1.20", 8009), device(Protocol::AirPlay, "192.168.1.21", 7000)],
            &[],
            Duration::from_secs(60),
        );
        let listed: Vec<(String, Protocol)> =
            kept.listed(Duration::from_secs(60)).into_iter().map(|d| (d.address.to_string(), d.protocol)).collect();
        assert_eq!(
            listed,
            vec![("192.168.1.20:8009".into(), Protocol::Cast), ("192.168.1.21:7000".into(), Protocol::AirPlay)]
        );
    }

    #[test]
    fn the_server_s_own_computer_and_speakers_arent_listed() {
        let mut kept = Kept::default();
        let speaker = Found { video: false, ..device(Protocol::Cast, "192.168.1.30", 8009) };
        kept.saw(
            vec![
                device(Protocol::AirPlay, "192.168.1.10", 7000),
                device(Protocol::AirPlay, "192.168.1.20", 7000),
                speaker,
            ],
            &["192.168.1.10".parse().unwrap()],
            Duration::ZERO,
        );
        let listed = kept.listed(Duration::ZERO);
        assert_eq!(listed.iter().map(|d| d.address.ip().to_string()).collect::<Vec<_>>(), ["192.168.1.20"]);
    }

    #[test]
    fn devices_added_by_address_stay_when_looks_are_forgotten() {
        let mut kept = Kept::default();
        let added = device(Protocol::Cast, "10.0.5.20", 8009);
        kept.add(added.clone());
        kept.saw(vec![device(Protocol::Cast, "192.168.1.20", 8009)], &[], Duration::ZERO);
        assert_eq!(kept.listed(Duration::ZERO).len(), 2);
        kept.forget_found();
        assert_eq!(kept.listed(Duration::ZERO), vec![added.clone()]);
        assert_eq!(kept.get(&added.key(), Duration::from_secs(3600)), Some(added.clone()), "never too old");
        assert!(kept.remove_added(&added.key()));
        assert!(!kept.remove_added(&added.key()));
        assert!(kept.listed(Duration::ZERO).is_empty());
    }

    #[test]
    fn a_device_added_by_address_that_a_look_finds_too_is_listed_once() {
        let mut kept = Kept::default();
        // Added while its setup API was slow: named by its address.
        let added = Found { id: "10-0-5-20-8009".into(), ..device(Protocol::Cast, "10.0.5.20", 8009) };
        kept.add(added.clone());
        let found = Found { id: "9f8e".into(), ..device(Protocol::Cast, "10.0.5.20", 8009) };
        kept.saw(vec![found], &[], Duration::ZERO);
        assert_eq!(kept.listed(Duration::ZERO), vec![added]);
        // And one a look finds at a new address is listed once, there.
        let mut kept = Kept::default();
        let added = device(Protocol::Cast, "10.0.5.20", 8009);
        kept.add(added.clone());
        let moved = Found { address: "10.0.5.21:8009".parse().unwrap(), ..added.clone() };
        kept.saw(vec![moved.clone()], &[], Duration::ZERO);
        assert_eq!(kept.listed(Duration::ZERO), vec![moved]);
    }

    #[test]
    fn a_device_id_names_its_protocol() {
        assert_eq!(Protocol::of("cast:9f8e"), Some(Protocol::Cast));
        assert_eq!(Protocol::of("airplay:a1b2c3d4e5f6"), Some(Protocol::AirPlay));
        assert_eq!(Protocol::of("app-3"), None);
    }
}
