//! Where a playlist or a guide is read from: a web address or a file on
//! this computer, as a connection's settings give it.

use std::path::PathBuf;

use integrations::{Config, Secrets};
use serde::Deserialize;
use url::Url;

use crate::{ADDRESS_AT_MOST, local_file};

/// The secret that holds a playlist's or a guide's address.
pub const ADDRESS: &str = "address";
/// The setting that names a playlist's or a guide's file, as [`origin`]
/// reads it.
pub const FILE: &str = "file";

/// Where a playlist or a guide is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// A web address, fetched.
    Address(Url),
    /// A file on this computer.
    File(PathBuf),
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Settings {
    file: Option<String>,
}

/// A web address: http or https, with a host. Never a file, nor a share.
/// A connection's own, as the owner gave it; one a provider lists is a
/// [`listed_address`].
pub fn web_address(text: &str) -> Option<Url> {
    let url = Url::parse(text.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some()).then_some(url)
}

/// A web address a provider lists (a channel's, a logo's, a guide's a
/// playlist names): of at most
/// [`ADDRESS_AT_MOST`] bytes, as many are kept.
pub fn listed_address(text: &str) -> Option<Url> {
    // Too long already, it isn't parsed; parsed, it's measured as written.
    if text.trim().len() > ADDRESS_AT_MOST {
        return None;
    }
    web_address(text).filter(|url| url.as_str().len() <= ADDRESS_AT_MOST)
}

/// Where a connection's playlist or guide is read from, from its settings:
/// its address (the [`ADDRESS`] secret) or its file, not both; and why
/// not, as a reason's key.
pub fn origin(config: &Config, secrets: &Secrets) -> Result<Origin, &'static str> {
    let settings: Settings = config.parse().map_err(|_| "settings_invalid")?;
    let address = secrets.get(ADDRESS).map(|a| a.expose().trim().to_owned()).filter(|a| !a.is_empty());
    let file = settings.file.map(|f| f.trim().to_owned()).filter(|f| !f.is_empty());
    match (address, file) {
        (Some(address), None) => web_address(&address).map(Origin::Address).ok_or("live.address_not_web"),
        (None, Some(file)) => local_file(&file).map(Origin::File).ok_or("live.file_elsewhere"),
        _ => Err("live.address_or_file"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_setting_is_read_by_its_name() {
        let config = Config::new([(FILE.to_owned(), serde_json::json!(" /guides/tv.xml "))].into_iter().collect());
        let settings: Settings = config.parse().expect("settings");
        assert_eq!(settings.file.as_deref(), Some(" /guides/tv.xml "));
    }

    #[test]
    fn a_web_address_is_http_with_a_host_and_a_listed_one_not_too_long() {
        assert!(web_address(" https://tv.example/list.m3u ").is_some());
        assert!(web_address("file:///etc/passwd").is_none());
        assert!(web_address("smb://nas/tv.m3u").is_none());
        assert!(listed_address("smb://nas/tv.m3u").is_none());
        let long = |n: usize| format!("https://tv.example/{}", "a".repeat(n - "https://tv.example/".len()));
        assert!(listed_address(&long(ADDRESS_AT_MOST)).is_some());
        assert!(listed_address(&long(ADDRESS_AT_MOST + 1)).is_none());
        assert!(web_address(&long(ADDRESS_AT_MOST + 1)).is_some(), "the owner's own isn't capped");
    }
}
