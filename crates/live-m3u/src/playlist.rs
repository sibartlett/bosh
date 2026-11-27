//! Extended M3U playlists of channels, as IPTV providers hand them out, read
//! as Pley reads them:
//!
//! ```text
//! #EXTM3U url-tvg="https://example.com/guide.xml.gz"
//! #EXTINF:-1 tvg-id="bbc1.uk" tvg-chno="101" tvg-logo="https://…/bbc1.png" group-title="UK",BBC One
//! #EXTVLCOPT:http-user-agent=VLC/3.0
//! http://example.com/live/user/pass/1234.ts
//! ```
//!
//! Films and series that Xtream-style playlists list with their channels
//! (`/movie/…`, `/series/…`) are left out: they are no channels. Only web
//! addresses are kept, for streams, logos and the guide: never a file or a
//! share a provider chose.

use std::collections::HashSet;

use live_api::{FEEDS_AT_MOST, FeedId, NAME_AT_MOST, bounded};
use sha2::{Digest, Sha256};
use url::Url;

/// A channel the playlist lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// A hash of its `tvg-id` and its address (several entries may share a
    /// guide id, and the address holds credentials), told apart from
    /// another of the same with a count.
    pub id: FeedId,
    pub name: String,
    pub number: Option<String>,
    pub group: Option<String>,
    pub logo: Option<Url>,
    pub guide_id: Option<String>,
    pub url: Url,
    /// `#EXTVLCOPT:http-user-agent`, which some providers require.
    pub user_agent: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Playlist {
    /// The guide the playlist names (`url-tvg`, `x-tvg-url`), the first
    /// web address when it names several.
    pub guide: Option<Url>,
    pub entries: Vec<Entry>,
}

/// What an `#EXTINF` line says, before its address.
#[derive(Default)]
struct Pending {
    name: String,
    number: Option<String>,
    group: Option<String>,
    logo: Option<String>,
    guide_id: Option<String>,
    user_agent: Option<String>,
}

/// The playlist in `text`: at most [`FEEDS_AT_MOST`] channels.
pub fn parse(text: &str) -> Playlist {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut playlist = Playlist::default();
    let mut pending: Option<Pending> = None;
    let mut keys = HashSet::new();
    for line in text.lines().map(str::trim) {
        if playlist.entries.len() >= FEEDS_AT_MOST {
            break;
        }
        if line.is_empty() {
            continue;
        }
        if let Some(header) = line.strip_prefix("#EXTM3U") {
            let attrs = attributes(header);
            playlist.guide = ["url-tvg", "x-tvg-url", "tvg-url"]
                .iter()
                .filter_map(|k| attr(&attrs, k))
                .find_map(|urls| urls.split(',').find_map(web_address));
        } else if let Some(info) = line.strip_prefix("#EXTINF:") {
            pending = Some(extinf(info));
        } else if let Some(group) = line.strip_prefix("#EXTGRP:") {
            if let Some(entry) = pending.as_mut().filter(|e| e.group.is_none()) {
                entry.group = bounded(group, NAME_AT_MOST);
            }
        } else if let Some(opt) = line.strip_prefix("#EXTVLCOPT:") {
            if let (Some(entry), Some(agent)) = (pending.as_mut(), opt.trim().strip_prefix("http-user-agent=")) {
                entry.user_agent = user_agent(agent);
            }
        } else if line.starts_with('#') {
            continue;
        } else if let Some(mut entry) = pending.take() {
            // `url|User-Agent=…`: Kodi's way of giving headers.
            let (address, headers) = line.split_once('|').unwrap_or((line, ""));
            for header in headers.split('&') {
                if let Some((name, value)) = header.split_once('=')
                    && name.eq_ignore_ascii_case("user-agent")
                {
                    entry.user_agent = user_agent(value);
                }
            }
            let Some(url) = channel_address(address.trim()) else { continue };
            let name = if entry.name.is_empty() {
                url.path_segments().and_then(|mut s| s.next_back()).unwrap_or_default().to_owned()
            } else {
                entry.name
            };
            let Some(name) = bounded(&name, NAME_AT_MOST) else { continue };
            let base = match &entry.guide_id {
                Some(guide) => format!("{guide}|{url}"),
                None => url.to_string(),
            };
            let mut key = base.clone();
            let mut n = 2;
            while !keys.insert(key.clone()) {
                key = format!("{base}#{n}");
                n += 1;
            }
            playlist.entries.push(Entry {
                id: hashed(&key),
                name,
                number: entry.number,
                group: entry.group,
                logo: entry.logo.as_deref().and_then(web_address),
                guide_id: entry.guide_id,
                url,
                user_agent: entry.user_agent,
            });
        }
    }
    playlist
}

/// A feed's id from what it's known by: never the address itself.
fn hashed(key: &str) -> FeedId {
    let digest = Sha256::digest(key.as_bytes());
    FeedId(digest[..12].iter().map(|b| format!("{b:02x}")).collect())
}

/// A user agent a provider asks for, if it can go in a header.
fn user_agent(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty() && text.len() <= 200 && text.bytes().all(|b| (0x20..0x7f).contains(&b))).then(|| text.to_owned())
}

/// A web address: http or https, with a host. Never a file, nor a share.
fn web_address(text: &str) -> Option<Url> {
    let url = Url::parse(text.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some() && url.as_str().len() <= 4096).then_some(url)
}

/// A channel's stream: a web address, and not one of the films or series
/// Xtream playlists list too.
fn channel_address(text: &str) -> Option<Url> {
    let url = web_address(text)?;
    let path = url.path().to_ascii_lowercase();
    let film = path.contains("/movie/")
        || path.contains("/series/")
        || [".mkv", ".mp4", ".avi", ".m4v", ".mov"].iter().any(|ext| path.ends_with(ext));
    (!film).then_some(url)
}

/// `-1 tvg-id="…" …,Name`.
fn extinf(info: &str) -> Pending {
    // The name follows the first comma outside quotes.
    let mut in_quotes = false;
    let mut split = None;
    for (i, c) in info.char_indices() {
        match c {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => {
                split = Some(i);
                break;
            }
            _ => {}
        }
    }
    let (head, name) = match split {
        Some(i) => (&info[..i], info[i + 1..].trim()),
        None => (info, ""),
    };
    let attrs = attributes(head);
    let get = |k: &str| attr(&attrs, k).and_then(|v| bounded(&v, NAME_AT_MOST));
    let name = if name.is_empty() { get("tvg-name").unwrap_or_default() } else { name.to_owned() };
    Pending {
        name,
        number: get("tvg-chno").or_else(|| get("channel-number")),
        group: get("group-title"),
        logo: attr(&attrs, "tvg-logo").or_else(|| attr(&attrs, "logo")),
        guide_id: get("tvg-id"),
        user_agent: None,
    }
}

fn attr(attrs: &[(String, String)], key: &str) -> Option<String> {
    attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// `key="value"` pairs (or `key=value`).
fn attributes(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].rsplit(|c: char| c.is_whitespace()).next().unwrap_or_default().to_owned();
        let after = &rest[eq + 1..];
        let (value, next) = if let Some(quoted) = after.strip_prefix('"') {
            match quoted.find('"') {
                Some(end) => (&quoted[..end], &quoted[end + 1..]),
                None => (quoted, ""),
            }
        } else {
            let end = after.find(char::is_whitespace).unwrap_or(after.len());
            (&after[..end], &after[end..])
        };
        if !key.is_empty() && out.len() < 64 {
            out.push((key, value.to_owned()));
        }
        rest = next;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_channels_and_their_attributes() {
        let text = "\u{feff}#EXTM3U url-tvg=\"https://e.com/a.xml.gz,https://e.com/b.xml\"\n\
            #EXTINF:-1 tvg-id=\"bbc1.uk\" tvg-chno=\"101\" tvg-logo=\"https://l/bbc1.png\" group-title=\"UK, Main\",BBC One HD\n\
            #EXTVLCOPT:http-user-agent=VLC/3.0\n\
            http://e.com/live/u/p/1.ts\n\
            #EXTINF:-1,Plain\n\
            #EXTGRP:News\n\
            https://e.com/plain.m3u8|User-Agent=Kodi\n\
            #EXTINF:-1 tvg-id=\"x\",A film\n\
            http://e.com/movie/u/p/9.mkv\n\
            #EXTINF:-1 tvg-name=\"Nameless\" tvg-logo=\"file:///etc/passwd\"\n\
            http://e.com/live/u/p/2.ts\n\
            #EXTINF:-1,A file\n\
            /etc/passwd\n";
        let p = parse(text);
        assert_eq!(p.guide.as_ref().map(Url::as_str), Some("https://e.com/a.xml.gz"));
        assert_eq!(p.entries.len(), 3);
        let bbc = &p.entries[0];
        assert_eq!(
            (bbc.name.as_str(), bbc.number.as_deref(), bbc.group.as_deref(), bbc.guide_id.as_deref()),
            ("BBC One HD", Some("101"), Some("UK, Main"), Some("bbc1.uk"))
        );
        assert_eq!(bbc.logo.as_ref().map(Url::as_str), Some("https://l/bbc1.png"));
        assert_eq!(bbc.user_agent.as_deref(), Some("VLC/3.0"));
        assert!(!bbc.id.0.contains("live"), "a feed's id isn't its address");
        let plain = &p.entries[1];
        assert_eq!((plain.group.as_deref(), plain.url.as_str()), (Some("News"), "https://e.com/plain.m3u8"));
        assert_eq!(plain.user_agent.as_deref(), Some("Kodi"));
        assert_eq!(p.entries[2].name, "Nameless");
        assert_eq!(p.entries[2].logo, None, "never a file");
    }

    #[test]
    fn the_guide_a_playlist_names_is_a_web_address() {
        for named in [r"/etc/passwd", r"file:///etc/passwd", r"//evil.example/s/g.xml", r"\\evil.example\s\g.xml"] {
            assert_eq!(parse(&format!("#EXTM3U url-tvg=\"{named}\"\n")).guide, None, "{named}");
        }
        let p = parse("#EXTM3U x-tvg-url=\"file:///etc/passwd, https://e.com/g.xml\"\n");
        assert_eq!(p.guide.as_ref().map(Url::as_str), Some("https://e.com/g.xml"));
    }

    #[test]
    fn the_same_entry_twice_gets_two_ids_that_stay() {
        let text = "#EXTM3U\n#EXTINF:-1,A\nhttp://e.com/1.ts\n#EXTINF:-1,A again\nhttp://e.com/1.ts\n";
        let ids: Vec<FeedId> = parse(text).entries.into_iter().map(|e| e.id).collect();
        assert_ne!(ids[0], ids[1]);
        let again: Vec<FeedId> = parse(text).entries.into_iter().map(|e| e.id).collect();
        assert_eq!(ids, again);
    }
}
