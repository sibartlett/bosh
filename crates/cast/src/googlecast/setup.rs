// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/server/src/cast/profile.rs
// (https://github.com/pley-media-server/pley, commit 63a0e7d90), Copyright (c)
// 2026 the Pley authors: its reading of the setup API, asked with Bosh's own
// bounded HTTP, and the device's name and id read too, for a device added by
// address.
//! A Cast device's local setup API (port 8008), which tells the hardware
//! apart and whether it runs Google TV or Android TV. That API is Google's
//! own and undocumented: it is a hint, asked briefly once per device, and a
//! device that doesn't answer is known by its mDNS model alone. What it says
//! is bounded; the rest of its answer (its keys, its addresses) is neither
//! kept nor logged.

use std::net::SocketAddr;
use std::time::Duration;

use serde_json::Value;

use crate::http;

/// The setup API's port, and how long a cast waits for it.
pub const SETUP_PORT: u16 = 8008;
pub const ASK_WITHIN: Duration = Duration::from_secs(1);
/// The most of its answer read.
const MAX_ANSWER: usize = 64 * 1024;
/// The longest name or model kept, in characters.
const MAX_TEXT: usize = 100;

/// What the device's setup API says of it, when it answers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hardware {
    /// "Chromecast", "Google TV Streamer", a TV's.
    pub model: Option<String>,
    /// The hardware's own name: "sabrina" for Chromecast with Google TV
    /// (4K), "boreal" for its HD one, "kirkwood" for Google TV Streamer.
    pub product: Option<String>,
    /// Its owner turned 4K off.
    pub no_4k: bool,
    /// It runs Google TV or Android TV (it takes Cast Connect, which only
    /// they do).
    pub android_tv: bool,
    /// The name its owner gave it.
    pub name: Option<String>,
    /// Its id, as its mDNS announcement gives it (its UPnP UDN without the
    /// dashes).
    pub id: Option<String>,
}

/// The answer of the setup API at `address` (the device's, on
/// [`SETUP_PORT`]), read within bounds, or `None` when it doesn't answer in
/// time or says something else.
pub async fn ask(address: SocketAddr, within: Duration) -> Option<Hardware> {
    let body = http::get(address, "/setup/eureka_info?params=name,device_info", MAX_ANSWER, within).await?;
    read(&serde_json::from_slice(&body).ok()?)
}

fn text(value: &Value) -> Option<String> {
    let s: String = value.as_str()?.chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect();
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

/// The parts of an answer used.
fn read(answer: &Value) -> Option<Hardware> {
    let info = answer.get("device_info").filter(|i| i.is_object())?;
    let id = answer["ssdp_udn"]
        .as_str()
        .map(|udn| udn.chars().filter(|c| *c != '-').collect::<String>().to_ascii_lowercase())
        .filter(|id| !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric()));
    Some(Hardware {
        model: text(&info["model_name"]),
        product: text(&info["product_name"]),
        no_4k: info["4k_blocked"].as_i64().is_some_and(|b| b != 0),
        android_tv: info["capabilities"]["cast_connect_supported"].as_bool() == Some(true),
        name: text(&answer["name"]),
        id,
    })
}

/// How the device is known for remembering a refusal: its hardware's
/// name, else its model.
pub fn identity(model: Option<&str>, hardware: Option<&Hardware>) -> Option<String> {
    let hardware = hardware.and_then(|h| h.product.as_deref().or(h.model.as_deref()));
    hardware.or(model).map(str::to_lowercase)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_the_setup_api_says_is_read_within_bounds() {
        let answer = json!({
            "name": "Living room\u{7}",
            "ssdp_udn": "9F8E0000-1111-2222-3333-444455556666",
            "device_info": {
                "4k_blocked": 0,
                "capabilities": {"cast_connect_supported": true, "display_supported": true},
                "model_name": "Chromecast\u{7}",
                "product_name": "sabrina",
                "mac_address": "00:00:00:00:00:00",
            },
        });
        let read = read(&answer).unwrap();
        assert_eq!(
            read,
            Hardware {
                model: Some("Chromecast".into()),
                product: Some("sabrina".into()),
                no_4k: false,
                android_tv: true,
                name: Some("Living room".into()),
                id: Some("9f8e0000111122223333444455556666".into()),
            }
        );
        let long = json!({"device_info": {"model_name": "x".repeat(500), "4k_blocked": 1}, "ssdp_udn": "a/b"});
        let read_long = super::read(&long).unwrap();
        assert_eq!((read_long.model.unwrap().len(), read_long.no_4k, read_long.id), (MAX_TEXT, true, None));
        assert_eq!(super::read(&json!({"device_info": "?"})), None);
        assert_eq!(super::read(&json!([1, 2])), None);
        let hardware = Hardware { product: Some("Sabrina".into()), ..Hardware::default() };
        assert_eq!(identity(Some("Chromecast"), Some(&hardware)), Some("sabrina".into()));
        assert_eq!(identity(Some("Chromecast"), None), Some("chromecast".into()));
    }
}
