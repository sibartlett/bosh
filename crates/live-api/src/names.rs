//! What a feed's name says of it: its quality ("BBC One FHD"), and whether
//! it's a divider row rather than a channel ("##### UK #####"), as Pley
//! reads them.

use crate::Quality;

/// The quality a name ends with or says as a word: `SD`, `HD` (and `720p`),
/// `FHD` (`1080p`), `4K` (`UHD`, `2160p`).
pub fn quality_in(name: &str) -> Option<Quality> {
    let words: Vec<String> =
        name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_ascii_lowercase).collect();
    // The last word that says a quality: "Sky Sports F1 HD" is HD.
    words.iter().rev().find_map(|word| match word.as_str() {
        "sd" | "480p" | "576p" => Some(Quality::Sd),
        "hd" | "720p" | "hq" => Some(Quality::Hd),
        "fhd" | "1080p" | "1080i" => Some(Quality::Fhd),
        "4k" | "uhd" | "2160p" | "8k" => Some(Quality::Uhd),
        _ => None,
    })
}

/// A provider's divider row rather than a channel: a name between runs of
/// marks ("##### UK SPORTS #####", "---- NEWS ----", "★★★ VIP ★★★"), or
/// one with no letter or digit at all.
pub fn is_divider(name: &str) -> bool {
    let name = name.trim();
    name.chars().take_while(|c| "#=*-~_+•●★☆✦━─|".contains(*c)).count() >= 3 || !name.chars().any(char::is_alphanumeric)
}

/// The file on this computer a setting names (a playlist's, a guide's):
/// a path from the top of its drive, never one on another computer
/// (`//host/share/…`, `\\host\share\…`), which Windows would sign in to as the
/// account Bosh runs as, nor a device (`\\.\…`). Taken from Pley.
pub fn local_file(local: &str) -> Option<std::path::PathBuf> {
    use std::path::{Component, PathBuf, Prefix};
    let local = local.trim();
    let local = local.strip_prefix("file://").unwrap_or(local);
    let path = PathBuf::from(local);
    // On Windows, `/…` is on the drive Bosh runs from.
    if !path.has_root() {
        return None;
    }
    // Windows takes any two separators at the start as a share's, `/\host`
    // too, though Rust sees no prefix there.
    let separator = |c: char| c == '/' || c == '\\';
    let mut start = local.chars();
    let share = start.next().is_some_and(separator) && start.next().is_some_and(separator);
    let mut components = path.components();
    let here = !share
        && match components.next() {
            Some(Component::Prefix(prefix)) => matches!(prefix.kind(), Prefix::Disk(_)),
            // `\??\…` is a path Windows passes on as it is, a share's too.
            _ => components.next() != Some(Component::Normal("??".as_ref())),
        };
    here.then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_says_its_quality() {
        assert_eq!(quality_in("BBC One HD"), Some(Quality::Hd));
        assert_eq!(quality_in("BBC One FHD"), Some(Quality::Fhd));
        assert_eq!(quality_in("UK| BBC One 4K"), Some(Quality::Uhd));
        assert_eq!(quality_in("Sky Cinema 1080p"), Some(Quality::Fhd));
        assert_eq!(quality_in("BBC One"), None);
        assert_eq!(quality_in("HDTV Shop"), None, "a word, not part of one");
    }

    #[test]
    fn a_local_file_is_one_on_this_computer() {
        for elsewhere in [
            "//host/share/guide.xml",
            r"\\host\share\guide.xml",
            r"\\?\UNC\host\share\guide.xml",
            r"\??\UNC\host\share\guide.xml",
            r"/\host\share\guide.xml",
            r"/??/UNC/host/share/guide.xml",
            "file://host/share/guide.xml",
            "guide.xml",
            "",
        ] {
            assert_eq!(local_file(elsewhere), None, "{elsewhere}");
        }
        let here = if cfg!(windows) { "C:/guides/guide.xml" } else { "/srv/guides/guide.xml" };
        assert_eq!(local_file(here), Some(std::path::PathBuf::from(here)));
        assert_eq!(local_file("file:///guides/guide.xml"), Some(std::path::PathBuf::from("/guides/guide.xml")));
    }

    #[test]
    fn dividers_are_told_from_channels() {
        assert!(is_divider("##### UK SPORTS #####"));
        assert!(is_divider("---- NEWS ----"));
        assert!(is_divider("★★★ VIP ★★★"));
        assert!(is_divider("•••"));
        assert!(!is_divider("BBC One"));
        assert!(!is_divider("#1 Music"));
    }
}
